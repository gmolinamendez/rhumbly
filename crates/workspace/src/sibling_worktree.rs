//! Recognition of other worktrees of the same repository below the workspace root.

use rhumbly_core::RelativePath;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_MARKER_BYTES: u64 = 4096;

/// Whether `path` lies in another worktree of the repository at `root`.
///
/// Such a folder holds a copy of the project. Submodules, clones and worktrees of other
/// repositories hold different code and do not match.
pub fn in_sibling_worktree(root: &Path, path: &RelativePath) -> bool {
    let file = root.join(path.as_str());
    file.ancestors()
        .skip(1)
        .take_while(|folder| *folder != root)
        .any(|folder| is_sibling_worktree(root, folder))
}

/// Whether `folder` is itself the top of another worktree of the repository at `root`.
pub fn is_sibling_worktree(root: &Path, folder: &Path) -> bool {
    linked_repository(folder).is_some_and(|repository| {
        let marker = root.join(".git");
        let own = match fs::symlink_metadata(&marker) {
            Ok(metadata) if metadata.is_dir() => marker.canonicalize().ok(),
            Ok(_) => linked_repository(root),
            Err(_) => None,
        };
        own == Some(repository)
    })
}

/// The shared Git folder that a linked worktree's `.git` file points into.
fn linked_repository(folder: &Path) -> Option<PathBuf> {
    let marker = folder.join(".git");
    if !fs::symlink_metadata(&marker).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    fs::File::open(&marker)
        .ok()?
        .take(MAX_MARKER_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let git_dir = folder.join(text.strip_prefix("gitdir:")?.trim());
    let worktrees = git_dir.parent()?;
    (worktrees.file_name()? == "worktrees")
        .then(|| worktrees.parent()?.canonicalize().ok())
        .flatten()
}
