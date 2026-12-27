//! Bounded read-only build and run target discovery (FR-01, FR-11).
mod cargo;
mod declarations;
mod lines;

use crate::{WorkspaceError, discover_worktree, topology::scan};
use rhumbly_core::{Certainty, RelativePath, Revision};
use serde::Serialize;
use std::{collections::BTreeSet, ops::Range, path::Path};

const MAX_TARGETS: usize = 1024;
const MAX_OUTPUT_BYTES: usize = 512 * 1024;
const MAX_VALUE_BYTES: usize = 4096;

#[derive(Debug, Serialize)]
pub struct TargetReport {
    pub revision: Option<Revision>,
    pub targets: Vec<Target>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct Target {
    pub name: String,
    pub kind: &'static str,
    pub command: String,
    pub working_directory: String,
    pub path: RelativePath,
    pub byte_range: Range<usize>,
    pub file_hash: String,
    pub extractor: &'static str,
    pub certainty: Certainty,
    pub revision: Option<Revision>,
}

#[derive(Clone, Copy)]
enum Format {
    Cargo,
    Npm,
    Composer,
    Dotnet,
    Solution,
    Python,
    Go,
    Make,
    Workflow,
}

impl Format {
    fn of(path: &str) -> Option<Self> {
        let name = path.rsplit('/').next()?;
        Some(match name {
            "Cargo.toml" => Self::Cargo,
            "package.json" => Self::Npm,
            "composer.json" => Self::Composer,
            "pyproject.toml" => Self::Python,
            "Makefile" | "makefile" | "GNUmakefile" => Self::Make,
            _ if name.ends_with(".go") => Self::Go,
            _ if name.ends_with(".csproj") => Self::Dotnet,
            _ if name.ends_with(".sln") || name.ends_with(".slnx") => Self::Solution,
            _ if path.strip_prefix(".github/workflows/").is_some_and(|tail| {
                !tail.contains('/') && (tail.ends_with(".yaml") || tail.ends_with(".yml"))
            }) =>
            {
                Self::Workflow
            }
            _ => return None,
        })
    }

    const fn extractor(self) -> &'static str {
        match self {
            Self::Cargo => "rhumbly.targets.cargo/1",
            Self::Npm => "rhumbly.targets.npm/1",
            Self::Composer => "rhumbly.targets.composer/1",
            Self::Dotnet | Self::Solution => "rhumbly.targets.dotnet/1",
            Self::Python => "rhumbly.targets.python/1",
            Self::Go => "rhumbly.targets.go/1",
            Self::Make => "rhumbly.targets.make/1",
            Self::Workflow => "rhumbly.targets.actions/1",
        }
    }
}

/// Reports targets from visible local files. Commands are descriptive strings.
pub fn discover_targets(start: &Path) -> Result<TargetReport, WorkspaceError> {
    let workspace = discover_worktree(start, true)?;
    let mut report = TargetReport {
        revision: workspace.revision,
        targets: Vec::new(),
        truncated: false,
    };
    let (files, mut read_budget) = scan::list_files(&workspace.root, |path| {
        Format::of(path).is_some()
            || path.ends_with(".rs")
            || matches!(
                path.rsplit('/').next(),
                Some("pnpm-lock.yaml" | "yarn.lock" | "package-lock.json")
            )
    })?;
    let visible: BTreeSet<_> = files.iter().map(RelativePath::as_str).collect();
    let mut output_bytes = 0;
    let mut go_packages = BTreeSet::new();
    for path in &files {
        let Some(format) = Format::of(path.as_str()) else {
            continue;
        };
        if report.targets.len() == MAX_TARGETS || output_bytes >= MAX_OUTPUT_BYTES {
            report.truncated = true;
            break;
        }
        let Some(bytes) = read_budget.read(&workspace.root, path) else {
            report.truncated = true;
            continue;
        };
        let Ok(source) = std::str::from_utf8(&bytes) else {
            report.truncated = true;
            continue;
        };
        let mut sink = Sink {
            hash: blake3::hash(&bytes).to_hex().to_string(),
            working_directory: if matches!(format, Format::Workflow) {
                "."
            } else {
                parent(path.as_str())
            },
            report: &mut report,
            output_bytes: &mut output_bytes,
            format,
            path,
        };
        sink.report.truncated |= match format {
            Format::Cargo => !cargo::extract(source, &visible, &mut sink),
            Format::Npm | Format::Composer => !declarations::scripts(source, &visible, &mut sink),
            Format::Dotnet | Format::Solution => !declarations::dotnet(source, &mut sink),
            Format::Python => !declarations::python(source, &mut sink),
            Format::Go => {
                lines::go(source, &mut go_packages, &mut sink);
                false
            }
            Format::Make => {
                lines::make(source, &mut sink);
                false
            }
            Format::Workflow => !lines::workflow(source, &mut sink),
        };
    }
    report.truncated |= read_budget.truncated;
    Ok(report)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or(".", |(parent, _)| parent)
}

fn package_path(directory: &str, name: &str) -> String {
    if directory == "." {
        name.to_owned()
    } else {
        format!("{directory}/{name}")
    }
}

fn shell_word(value: &str) -> String {
    if value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_./:@".contains(&byte))
    {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

struct Sink<'a> {
    report: &'a mut TargetReport,
    path: &'a RelativePath,
    format: Format,
    working_directory: &'a str,
    hash: String,
    output_bytes: &'a mut usize,
}

impl Sink<'_> {
    fn push(
        &mut self,
        name: &str,
        kind: &'static str,
        command: String,
        range: Range<usize>,
        certainty: Certainty,
    ) {
        let cost = 256
            + 6 * (name.len()
                + command.len()
                + self.path.as_str().len()
                + self.working_directory.len());
        if self.report.targets.len() >= MAX_TARGETS
            || *self.output_bytes + cost > MAX_OUTPUT_BYTES
            || name.len() > MAX_VALUE_BYTES
            || command.len() > MAX_VALUE_BYTES
        {
            self.report.truncated = true;
            return;
        }
        if name.is_empty() || range.is_empty() {
            return;
        }
        *self.output_bytes += cost;
        self.report.targets.push(Target {
            name: name.to_owned(),
            kind,
            command,
            working_directory: self.working_directory.to_owned(),
            path: self.path.clone(),
            byte_range: range,
            file_hash: self.hash.clone(),
            extractor: self.format.extractor(),
            certainty,
            revision: self.report.revision.clone(),
        });
    }
}

fn lines_with_offsets(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    source.split_inclusive('\n').map(move |line| {
        let start = offset;
        offset += line.len();
        (start, line.trim_end_matches(['\r', '\n']))
    })
}
