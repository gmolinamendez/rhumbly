use super::{SemanticError, tools::git_common};
use rhumbly_core::RelativePath;
use rhumbly_workspace::{
    PathPresence, WalkLimits, WalkedFile, Workspace, open_regular_file, path_presence,
};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::Path,
};

pub(super) type Snapshot = BTreeMap<RelativePath, Fingerprint>;

#[derive(PartialEq, Eq)]
pub(super) enum Fingerprint {
    Missing,
    Regular(blake3::Hash, u32),
    Directory,
    #[cfg(unix)]
    Symlink(blake3::Hash),
}

pub(super) fn snapshot(
    workspace: &Workspace,
    observed: &[WalkedFile],
    limits: &WalkLimits,
) -> Result<Snapshot, SemanticError> {
    let mut paths = rhumbly_workspace::git::tracked_paths(workspace)?;
    for file in observed
        .iter()
        .filter(|file| !build_output(&workspace.root, &file.path))
    {
        paths.insert(file.path.clone());
        if let Some(lockfile) = sibling_lockfile(&file.path)?
            && !matches!(
                path_presence(&workspace.root, &lockfile)?,
                PathPresence::Missing
            )
        {
            paths.insert(lockfile);
        }
    }
    if paths.len() > limits.max_files {
        return Err(SemanticError::SourceLimit);
    }
    let mut remaining = limits.max_total_bytes;
    let mut snapshot = Snapshot::new();
    for path in paths {
        let hash = fingerprint(&workspace.root, &path, &mut remaining)?;
        snapshot.insert(path, hash);
    }
    let mut budget = SnapshotBudget {
        files: limits.max_files - snapshot.len(),
        bytes: remaining,
    };
    record(
        &mut snapshot,
        &workspace.root,
        ".rhumbly/config.toml",
        ".rhumbly/config.toml",
        false,
        &mut budget,
    )?;
    if let Some(git) = git_common(workspace) {
        record(
            &mut snapshot,
            git,
            "config",
            ".git/config",
            false,
            &mut budget,
        )?;
        hooks(&mut snapshot, git, "hooks", limits.max_depth, &mut budget)?;
        if let Some(worktree) = &workspace.git_dir {
            record(
                &mut snapshot,
                worktree,
                "config.worktree",
                ".git/config.worktree",
                false,
                &mut budget,
            )?;
        }
    }
    Ok(snapshot)
}

const MANIFEST_LOCKFILES: [(&str, &str); 4] = [
    ("Cargo.toml", "Cargo.lock"),
    ("package.json", "package-lock.json"),
    ("composer.json", "composer.lock"),
    ("go.mod", "go.sum"),
];

fn sibling_lockfile(path: &RelativePath) -> Result<Option<RelativePath>, SemanticError> {
    let (directory, name) = split_path(path.as_str());
    MANIFEST_LOCKFILES
        .iter()
        .find(|(manifest, _)| *manifest == name)
        .map(|(_, lockfile)| sibling(directory, lockfile))
        .transpose()
}

fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn sibling(directory: &str, name: &str) -> Result<RelativePath, SemanticError> {
    if directory.is_empty() {
        relative(name)
    } else {
        relative(&format!("{directory}/{name}"))
    }
}

struct SnapshotBudget {
    files: usize,
    bytes: u64,
}

pub(super) fn relative(path: &str) -> Result<RelativePath, SemanticError> {
    RelativePath::new(path).map_err(|_| SemanticError::SourceLimit)
}

fn record(
    snapshot: &mut Snapshot,
    root: &Path,
    path: &str,
    key: &str,
    directory: bool,
    budget: &mut SnapshotBudget,
) -> Result<(), SemanticError> {
    let key = relative(key)?;
    if !snapshot.contains_key(&key) {
        budget.files = budget
            .files
            .checked_sub(1)
            .ok_or(SemanticError::SourceLimit)?;
    }
    let digest = if directory {
        Fingerprint::Directory
    } else {
        fingerprint(root, &relative(path)?, &mut budget.bytes)?
    };
    snapshot.insert(key, digest);
    Ok(())
}

fn hooks(
    snapshot: &mut Snapshot,
    git: &Path,
    path: &str,
    depth: usize,
    budget: &mut SnapshotBudget,
) -> Result<(), SemanticError> {
    let full = git.join(path);
    let directory = match fs::symlink_metadata(&full) {
        Ok(meta) => meta.is_dir(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    record(
        snapshot,
        git,
        path,
        &format!(".git/{path}"),
        directory,
        budget,
    )?;
    if directory {
        let depth = depth.checked_sub(1).ok_or(SemanticError::SourceLimit)?;
        for entry in fs::read_dir(full)? {
            let name = entry?.file_name();
            let name = name.to_str().ok_or(SemanticError::SourceLimit)?;
            hooks(snapshot, git, &format!("{path}/{name}"), depth, budget)?;
        }
    }
    Ok(())
}

fn fingerprint(
    root: &Path,
    path: &RelativePath,
    remaining: &mut u64,
) -> Result<Fingerprint, SemanticError> {
    let Some(file) = open_regular_file(root, path)? else {
        #[cfg(unix)]
        if let Some(target) = rhumbly_workspace::read_workspace_symlink(root, path)? {
            *remaining = remaining
                .checked_sub(target.len() as u64)
                .ok_or(SemanticError::SourceLimit)?;
            return Ok(Fingerprint::Symlink(blake3::hash(&target)));
        }
        return match path_presence(root, path)? {
            PathPresence::Missing => Ok(Fingerprint::Missing),
            _ => Err(SemanticError::UnsupportedSource(path.clone())),
        };
    };
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::MetadataExt;
        file.metadata()?.mode()
    };
    #[cfg(not(unix))]
    let mode = 0;
    let mut hash = blake3::Hasher::new();
    let read = io::copy(&mut file.take(remaining.saturating_add(1)), &mut hash)?;
    *remaining = remaining
        .checked_sub(read)
        .ok_or(SemanticError::SourceLimit)?;
    Ok(Fingerprint::Regular(hash.finalize(), mode))
}

pub(super) fn observed_files(
    workspace: &Workspace,
    limits: &WalkLimits,
) -> Result<Vec<WalkedFile>, SemanticError> {
    let root = workspace.root.clone();
    Ok(
        rhumbly_workspace::walk_pruned(workspace, limits, move |path| {
            let (parent, directory) = split_path(path.as_str());
            build_directory(&root, parent, directory)
        })?
        .files,
    )
}

fn build_output(root: &Path, path: &RelativePath) -> bool {
    let mut path = path.as_str();
    while let Some((parent, _)) = path.rsplit_once('/') {
        let (base, directory) = split_path(parent);
        if build_directory(root, base, directory) {
            return true;
        }
        path = parent;
    }
    false
}

fn build_directory(root: &Path, parent: &str, directory: &str) -> bool {
    let regular_manifest = |name: &str| {
        sibling(parent, name)
            .ok()
            .is_some_and(|path| matches!(open_regular_file(root, &path), Ok(Some(_))))
    };
    match directory {
        "__pycache__" => true,
        "target" => regular_manifest("Cargo.toml"),
        ".gradle" => [
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ]
        .into_iter()
        .any(regular_manifest),
        "obj" | "bin" => fs::read_dir(root.join(parent)).is_ok_and(|entries| {
            entries.filter_map(Result::ok).any(|entry| {
                entry.file_name().to_str().is_some_and(|name| {
                    (name.ends_with(".csproj") || name.ends_with(".fsproj"))
                        && regular_manifest(name)
                })
            })
        }),
        _ => false,
    }
}

fn new_lockfile(path: &RelativePath, before: &Snapshot, after: &Fingerprint) -> bool {
    if !matches!(before.get(path), None | Some(Fingerprint::Missing))
        || !matches!(after, Fingerprint::Regular(_, mode) if mode & 0o111 == 0)
    {
        return false;
    }
    let (directory, name) = split_path(path.as_str());
    MANIFEST_LOCKFILES.iter().any(|(manifest, lockfile)| {
        *lockfile == name
            && sibling(directory, manifest).ok().is_some_and(|manifest| {
                matches!(before.get(&manifest), Some(Fingerprint::Regular(..)))
            })
    })
}

pub(super) fn changed(before: &Snapshot, after: &Snapshot) -> Option<RelativePath> {
    before
        .iter()
        .find(|(path, hash)| {
            after.get(*path) != Some(*hash)
                && !after
                    .get(*path)
                    .is_some_and(|after| new_lockfile(path, before, after))
        })
        .map(|(path, _)| path.clone())
        .or_else(|| {
            after
                .iter()
                .find(|(path, hash)| {
                    !before.contains_key(*path) && !new_lockfile(path, before, hash)
                })
                .map(|(path, _)| path.clone())
        })
}
