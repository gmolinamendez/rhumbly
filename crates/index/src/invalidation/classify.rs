mod surface;

pub use surface::{
    BeforeAfterExtraction, ExtractionSnapshot, SymbolSurface, symbol_surfaces_from_extraction,
};

use super::InvalidationError;
use rhumbly_core::{ExtractionStatus, RelativePath, language_for_path};
use serde::Serialize;
use std::collections::BTreeMap;

const EXACT_BUILD_INPUTS: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "composer.json",
    "composer.lock",
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "jsconfig.json",
    "tsconfig.json",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "requirements.txt",
    "go.mod",
    "go.sum",
    "go.work",
    "pom.xml",
];

const MSBUILD_BUILD_INPUTS: &[&str] = &[
    "Directory.Build.props",
    "Directory.Packages.props",
    "packages.lock.json",
    "project.assets.json",
];

/// Returns true when `path` is a build, toolchain, project, or dependency manifest.
pub fn is_build_input(path: &RelativePath) -> bool {
    let file_name = path.as_str().rsplit('/').next().unwrap_or(path.as_str());
    if EXACT_BUILD_INPUTS
        .iter()
        .chain(MSBUILD_BUILD_INPUTS.iter())
        .any(|name| file_name.eq_ignore_ascii_case(name))
        || starts_with_ignore_ascii_case(file_name, "build.gradle")
    {
        return true;
    }
    matches!(
        file_name.rsplit_once('.'),
        Some((stem, ext))
            if !stem.is_empty()
                && (ext.eq_ignore_ascii_case("csproj") || ext.eq_ignore_ascii_case("sln"))
    )
}

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Workspace change kind relative to the pinned generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    /// New file added to the workspace.
    Added,
    /// Existing file modified in place.
    Modified,
    /// File removed from the workspace.
    Deleted,
    /// File moved from `previous_path` to `path`.
    Renamed,
}

/// A path change observed between the pinned generation and current workspace state.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChangedFile {
    /// Current path (or deleted path when `kind == FileChangeKind::Deleted`).
    pub path: RelativePath,
    /// Kind of path change.
    pub kind: FileChangeKind,
    /// Previous path when `kind == FileChangeKind::Renamed`.
    pub previous_path: Option<RelativePath>,
}

impl ChangedFile {
    /// Constructs an added-file change.
    pub fn added(path: RelativePath) -> Self {
        Self {
            path,
            kind: FileChangeKind::Added,
            previous_path: None,
        }
    }

    /// Constructs a modified-file change.
    pub fn modified(path: RelativePath) -> Self {
        Self {
            path,
            kind: FileChangeKind::Modified,
            previous_path: None,
        }
    }

    /// Constructs a deleted-file change.
    pub fn deleted(path: RelativePath) -> Self {
        Self {
            path,
            kind: FileChangeKind::Deleted,
            previous_path: None,
        }
    }

    /// Constructs a renamed-file change.
    pub fn renamed(from: RelativePath, to: RelativePath) -> Self {
        Self {
            path: to,
            kind: FileChangeKind::Renamed,
            previous_path: Some(from),
        }
    }
}

/// Semantic scope of a changed file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeScope {
    /// Build, toolchain, or dependency manifest change requiring project-level refresh.
    BuildInput,
    /// Declared symbol surface changed (names, kinds, containers, bases, or arity).
    SignatureChange,
    /// Structural symbol surface unchanged; safe for file-local re-extraction.
    BodyOnly,
    /// File removed from the workspace; reverse dependents must be invalidated.
    Deleted,
    /// File renamed from `from`; reverse dependents of `from` must be invalidated.
    Renamed {
        /// Previous repository-relative path.
        from: RelativePath,
    },
}

/// A changed file paired with its classified invalidation scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassifiedChange {
    /// Current path (or deleted path when `scope == ChangeScope::Deleted`).
    pub path: RelativePath,
    /// Original change kind.
    pub kind: FileChangeKind,
    /// Classified invalidation scope.
    pub scope: ChangeScope,
}

/// Classifies one [`ChangedFile`] using optional before/after structural snapshots.
pub fn classify_change(
    change: &ChangedFile,
    before_after: Option<&BeforeAfterExtraction>,
) -> Result<ClassifiedChange, InvalidationError> {
    let scope = match change.kind {
        FileChangeKind::Renamed => classify_renamed(change)?,
        FileChangeKind::Deleted => classify_deleted(&change.path),
        FileChangeKind::Added => classify_added(&change.path, before_after),
        FileChangeKind::Modified => classify_modified(&change.path, before_after),
    };
    Ok(ClassifiedChange {
        path: change.path.clone(),
        kind: change.kind,
        scope,
    })
}

/// Classifies a slice of [`ChangedFile`] entries deterministically.
pub fn classify_changes(
    changes: &[ChangedFile],
    before_after: &BTreeMap<RelativePath, BeforeAfterExtraction>,
) -> Result<Vec<ClassifiedChange>, InvalidationError> {
    changes
        .iter()
        .map(|change| classify_change(change, before_after.get(&change.path)))
        .collect()
}

fn classify_renamed(change: &ChangedFile) -> Result<ChangeScope, InvalidationError> {
    let from = change
        .previous_path
        .clone()
        .ok_or_else(|| InvalidationError::MissingPreviousPath(change.path.clone()))?;
    if is_build_input(&change.path) || is_build_input(&from) {
        return Ok(ChangeScope::BuildInput);
    }
    Ok(ChangeScope::Renamed { from })
}

fn classify_deleted(path: &RelativePath) -> ChangeScope {
    if is_build_input(path) {
        ChangeScope::BuildInput
    } else {
        ChangeScope::Deleted
    }
}

fn classify_added(
    path: &RelativePath,
    before_after: Option<&BeforeAfterExtraction>,
) -> ChangeScope {
    if is_build_input(path) {
        return ChangeScope::BuildInput;
    }
    if language_for_path(path).is_none() {
        return ChangeScope::BodyOnly;
    }
    match before_after.and_then(|pair| pair.after.as_ref()) {
        Some(after) if after.status == ExtractionStatus::Ok && after.symbols.is_empty() => {
            ChangeScope::BodyOnly
        }
        _ => ChangeScope::SignatureChange,
    }
}

fn classify_modified(
    path: &RelativePath,
    before_after: Option<&BeforeAfterExtraction>,
) -> ChangeScope {
    if is_build_input(path) {
        return ChangeScope::BuildInput;
    }
    if language_for_path(path).is_none() {
        return ChangeScope::BodyOnly;
    }
    let Some(pair) = before_after else {
        return ChangeScope::SignatureChange;
    };
    let (Some(before), Some(after)) = (&pair.before, &pair.after) else {
        return ChangeScope::SignatureChange;
    };
    if before.status != ExtractionStatus::Ok || after.status != ExtractionStatus::Ok {
        return ChangeScope::SignatureChange;
    }
    let mut left = before.symbols.clone();
    let mut right = after.symbols.clone();
    left.sort();
    right.sort();
    if left == right {
        ChangeScope::BodyOnly
    } else {
        ChangeScope::SignatureChange
    }
}
