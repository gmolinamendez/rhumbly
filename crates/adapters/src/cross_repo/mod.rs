//! Bounded, source-spanned dependency evidence (FR-06, FR-11).
mod cargo;
mod dotnet;
mod go;
mod json;
mod manifests;
mod python;
mod redaction;
mod text_locks;
mod xml;

use redaction::redact;
use rhumbly_core::{ByteRange, Certainty};
use serde::{Serialize, Serializer};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

/// Hard maximum input size for a single manifest or lockfile.
pub const MAX_INPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_FIELD_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Ecosystem {
    Cargo,
    Composer,
    Dotnet,
    Npm,
    Go,
    Python,
    Contract,
}

impl Ecosystem {
    pub const fn extractor(self) -> &'static str {
        match self {
            Self::Cargo => "rhumbly.deps.cargo/1",
            Self::Composer => "rhumbly.deps.composer/1",
            Self::Dotnet => "rhumbly.deps.dotnet/1",
            Self::Go => "rhumbly.deps.go/1",
            Self::Npm => "rhumbly.deps.npm/1",
            Self::Python => "rhumbly.deps.python/1",
            Self::Contract => "rhumbly.deps.contracts/1",
        }
    }
}

/// Recognizes supported manifest names without opening files.
pub fn ecosystem(path: &str) -> Option<Ecosystem> {
    let name = path.rsplit('/').next()?;
    Some(match name {
        "go.mod" | "go.sum" => Ecosystem::Go,
        "Cargo.toml" | "Cargo.lock" => Ecosystem::Cargo,
        "composer.json" | "composer.lock" => Ecosystem::Composer,
        "packages.lock.json" | "project.assets.json" => Ecosystem::Dotnet,
        "package.json" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" => Ecosystem::Npm,
        "pyproject.toml" | "requirements.txt" | "poetry.lock" | "uv.lock" => Ecosystem::Python,
        "rhumbly-services.json" => Ecosystem::Contract,
        _ if name.ends_with(".csproj") => Ecosystem::Dotnet,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    Identity,
    Dependency,
    Locked,
    WorkspaceMember,
    Repository,
    Service,
    Binding,
    Contract,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyGroup {
    Runtime,
    Dev,
    Build,
    Peer,
    Optional,
    Require,
    Indirect,
}

impl DependencyGroup {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::Dev => "dev",
            Self::Build => "build",
            Self::Peer => "peer",
            Self::Require => "require",
            Self::Indirect => "indirect",
            Self::Optional => "optional",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Fact {
    pub name: String,
    pub kind: FactKind,
    pub ecosystem: Ecosystem,
    pub extractor: &'static str,
    pub certainty: Certainty,
    #[serde(serialize_with = "serialize_range")]
    pub byte_range: ByteRange,
    pub version: Option<String>,
    pub scope: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency_group: Option<DependencyGroup>,
    pub local_path: Option<String>,
    pub source: Option<String>,
    pub package: Option<String>,
    pub binding_ecosystem: Option<Ecosystem>,
    pub contract_kind: Option<String>,
    pub contract_id: Option<String>,
    pub source_present: Option<bool>,
    pub checksum_present: Option<bool>,
    #[serde(skip)]
    pub lock_selector: Option<String>,
    #[serde(skip)]
    pub lock_context: Option<String>,
    #[serde(skip)]
    pub lock_edges: Vec<String>,
}

fn serialize_range<S: Serializer>(range: &ByteRange, serializer: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Offsets {
        start: u64,
        end: u64,
    }
    Offsets {
        start: range.start(),
        end: range.end(),
    }
    .serialize(serializer)
}

#[derive(Clone, Debug)]
pub struct CrossRepoLimits {
    pub max_input_bytes: usize,
    pub max_packages: usize,
    pub max_dependencies: usize,
    pub timeout: Duration,
}

impl Default for CrossRepoLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_packages: 10_000,
            max_dependencies: 20_000,
            timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Default)]
pub struct Extraction {
    pub facts: Vec<Fact>,
    pub truncated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("unsupported dependency manifest")]
    Unsupported,
    #[error("dependency manifest exceeds the input limit")]
    TooLarge,
    #[error("invalid dependency manifest")]
    Invalid,
}

/// Extracts evidence from a caller-supplied snapshot buffer. Errors never contain source text.
pub fn extract(
    path: &str,
    bytes: &[u8],
    limits: &CrossRepoLimits,
) -> Result<Extraction, ExtractError> {
    let ecosystem = ecosystem(path).ok_or(ExtractError::Unsupported)?;
    if bytes.len() > limits.max_input_bytes.min(MAX_INPUT_BYTES) {
        return Err(ExtractError::TooLarge);
    }
    let mut sink = Sink::new(ecosystem, limits);
    if sink.expired() {
        return Ok(sink.result);
    }
    let source = std::str::from_utf8(bytes).map_err(|_| ExtractError::Invalid)?;
    match path.rsplit('/').next() {
        Some("go.sum") => text_locks::go(source, &mut sink),
        Some("pnpm-lock.yaml") => text_locks::pnpm(source, &mut sink),
        Some("yarn.lock") => text_locks::yarn(source, &mut sink),
        _ => match ecosystem {
            Ecosystem::Go => go::extract(source, &mut sink)?,
            Ecosystem::Cargo => cargo::extract(path, source, &mut sink)?,
            Ecosystem::Python => python::extract(path, source, &mut sink)?,
            Ecosystem::Dotnet if path.ends_with(".csproj") => {
                dotnet::extract(path, source, &mut sink)?
            }
            _ => manifests::extract(path, source, &mut sink)?,
        },
    }
    sink.expired();
    Ok(sink.result)
}

struct Sink<'a> {
    ecosystem: Ecosystem,
    result: Extraction,
    limits: &'a CrossRepoLimits,
    started: Instant,
    packages: usize,
    dependencies: usize,
}

impl<'a> Sink<'a> {
    fn new(ecosystem: Ecosystem, limits: &'a CrossRepoLimits) -> Self {
        Self {
            ecosystem,
            result: Extraction::default(),
            limits,
            started: Instant::now(),
            packages: 0,
            dependencies: 0,
        }
    }

    fn expired(&mut self) -> bool {
        let expired = self.started.elapsed() >= self.limits.timeout;
        self.result.truncated |= expired;
        expired
    }

    fn add(&mut self, kind: FactKind, name: &str, range: Range<usize>) -> Option<&mut Fact> {
        if self.expired() || name.is_empty() || range.is_empty() {
            return None;
        }
        if name.len() > MAX_FIELD_BYTES {
            self.result.truncated = true;
            return None;
        }
        let (count, max) = match kind {
            FactKind::Identity | FactKind::Locked | FactKind::Service => {
                (&mut self.packages, self.limits.max_packages)
            }
            _ => (&mut self.dependencies, self.limits.max_dependencies),
        };
        if *count >= max {
            self.result.truncated = true;
            return None;
        }
        *count += 1;
        self.result.facts.push(Fact {
            name: redact(name),
            kind,
            ecosystem: self.ecosystem,
            extractor: self.ecosystem.extractor(),
            certainty: Certainty::Explicit,
            byte_range: ByteRange::new(range.start as u64, range.end as u64).ok()?,
            version: None,
            scope: None,
            dependency_group: None,
            local_path: None,
            source: None,
            package: None,
            binding_ecosystem: None,
            contract_kind: None,
            contract_id: None,
            source_present: None,
            checksum_present: None,
            lock_selector: None,
            lock_context: None,
            lock_edges: Vec::new(),
        });
        self.result.facts.last_mut()
    }
}

fn local_reference(fact: &mut Fact, path: &str) {
    fact.local_path = Some(redact(path));
    if !matches!(fact.kind, FactKind::WorkspaceMember | FactKind::Repository)
        || !path.contains(['*', '?', '[', ']'])
    {
        fact.certainty = Certainty::Unresolved;
    }
}
