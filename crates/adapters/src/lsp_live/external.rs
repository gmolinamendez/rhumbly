//! Opt-in, read-only grounding for regular files outside the workspace root.

use super::{
    LspLiveError,
    uri::{decode_file_uri, read_workspace_file, uri_to_relative_path, validate_no_dot_components},
};
use rhumbly_core::{RelativePath, simplified, without_verbatim_prefix};
use rhumbly_workspace::{in_sibling_worktree, open_regular_path_no_follow};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GroundedUri {
    Workspace(RelativePath),
    External(PathBuf),
}

/// Targets that one navigation or edit request accepts.
#[derive(Clone, Copy)]
pub(crate) struct TargetScope {
    allow_external: bool,
    /// Another worktree of the repository holds copies of the queried project.
    reject_copies: bool,
}

impl TargetScope {
    pub(crate) fn new(canonical_root: &Path, queried: &RelativePath, allow_external: bool) -> Self {
        Self {
            allow_external,
            reject_copies: !in_sibling_worktree(canonical_root, queried),
        }
    }

    pub(crate) fn resolve(
        self,
        canonical_root: &Path,
        uri: &str,
    ) -> Result<GroundedUri, LspLiveError> {
        let target = resolve_uri_target(canonical_root, uri, self.allow_external)?;
        match &target {
            GroundedUri::Workspace(path)
                if self.reject_copies && in_sibling_worktree(canonical_root, path) =>
            {
                Err(LspLiveError::OutsideWorkspace(uri.to_owned()))
            }
            _ => Ok(target),
        }
    }
}

pub(crate) fn resolve_uri_target(
    canonical_root: &Path,
    uri: &str,
    allow_external: bool,
) -> Result<GroundedUri, LspLiveError> {
    match uri_to_relative_path(canonical_root, uri) {
        Ok(rel) => Ok(GroundedUri::Workspace(rel)),
        Err(LspLiveError::OutsideWorkspace(_)) if allow_external => {
            resolve_external_uri(canonical_root, uri)
        }
        Err(err) => Err(err),
    }
}

pub(crate) fn read_grounded_file(
    canonical_root: &Path,
    target: &GroundedUri,
    max_bytes: usize,
) -> Result<String, LspLiveError> {
    match target {
        GroundedUri::Workspace(rel) => read_workspace_file(canonical_root, rel, max_bytes),
        GroundedUri::External(path) => read_external_file(path, max_bytes),
    }
}

fn resolve_external_uri(canonical_root: &Path, uri: &str) -> Result<GroundedUri, LspLiveError> {
    let target_path = decode_file_uri(uri)?;
    validate_no_dot_components(&target_path)?;
    if is_forbidden_external_path(&target_path)
        || target_path.starts_with(without_verbatim_prefix(canonical_root))
    {
        return Err(LspLiveError::OutsideWorkspace(uri.to_owned()));
    }
    let target_meta = fs::symlink_metadata(&target_path)
        .map_err(|_| LspLiveError::OutsideWorkspace(uri.to_owned()))?;
    if target_meta.file_type().is_symlink() || !target_meta.file_type().is_file() {
        return Err(LspLiveError::OutsideWorkspace(uri.to_owned()));
    }
    if parent_inside_workspace(&target_path, canonical_root) {
        return Err(LspLiveError::OutsideWorkspace(uri.to_owned()));
    }
    let canon_path = fs::canonicalize(&target_path)
        .map_err(|_| LspLiveError::OutsideWorkspace(uri.to_owned()))?;
    if is_forbidden_external_path(&canon_path)
        || canon_path.starts_with(canonical_root)
        || canon_path.to_str().is_none()
    {
        return Err(LspLiveError::OutsideWorkspace(uri.to_owned()));
    }
    let meta = fs::symlink_metadata(&canon_path)
        .map_err(|_| LspLiveError::OutsideWorkspace(uri.to_owned()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(LspLiveError::OutsideWorkspace(uri.to_owned()));
    }
    Ok(GroundedUri::External(simplified(&canon_path).to_path_buf()))
}

fn parent_inside_workspace(target_path: &Path, canonical_root: &Path) -> bool {
    let Some(parent) = target_path.parent() else {
        return true;
    };
    let Ok(canon_parent) = fs::canonicalize(parent) else {
        return true;
    };
    if canon_parent.starts_with(canonical_root) {
        return true;
    }
    let mut ancestor = parent.parent();
    while let Some(current) = ancestor {
        if let Ok(canon_dir) = fs::canonicalize(current)
            && canon_dir.starts_with(canonical_root)
        {
            return true;
        }
        ancestor = current.parent();
    }
    false
}

/// Reads an outside-workspace regular file read-only, rejecting special filesystems and TOCTOU swaps.
pub(crate) fn read_external_file(
    canon_path: &Path,
    max_bytes: usize,
) -> Result<String, LspLiveError> {
    let label = canon_path.display().to_string();
    if is_forbidden_external_path(canon_path) {
        return Err(LspLiveError::OutsideWorkspace(label));
    }
    #[cfg_attr(not(unix), allow(unused_variables))]
    let pre_meta = fs::symlink_metadata(canon_path)
        .map_err(|_| LspLiveError::OutsideWorkspace(label.clone()))?;
    if pre_meta.file_type().is_symlink() || !pre_meta.file_type().is_file() {
        return Err(LspLiveError::OutsideWorkspace(label));
    }
    let file = open_regular_path_no_follow(canon_path).map_err(|err| {
        if err.kind() == io::ErrorKind::InvalidInput {
            LspLiveError::OutsideWorkspace(label.clone())
        } else {
            LspLiveError::Io(err)
        }
    })?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(LspLiveError::OutsideWorkspace(label));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (meta.dev(), meta.ino()) != (pre_meta.dev(), pre_meta.ino()) {
            return Err(LspLiveError::OutsideWorkspace(label));
        }
    }
    if meta.len() > max_bytes as u64 {
        return Err(LspLiveError::MessageTooLarge {
            size: usize::try_from(meta.len()).unwrap_or(usize::MAX),
            max: max_bytes,
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(LspLiveError::MessageTooLarge {
            size: bytes.len(),
            max: max_bytes,
        });
    }
    String::from_utf8(bytes)
        .map_err(|_| LspLiveError::Protocol(format!("external file `{label}` is not valid UTF-8")))
}

fn is_forbidden_external_path(path: &Path) -> bool {
    is_forbidden_system_path(path) || is_forbidden_credential_path(path)
}

fn is_forbidden_system_path(path: &Path) -> bool {
    #[cfg(unix)]
    {
        let mut comps = path.components();
        if matches!(comps.next(), Some(Component::RootDir))
            && let Some(Component::Normal(first)) = comps.next()
        {
            let bytes = first.as_encoded_bytes();
            return bytes.eq_ignore_ascii_case(b"dev")
                || bytes.eq_ignore_ascii_case(b"proc")
                || bytes.eq_ignore_ascii_case(b"sys");
        }
        false
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn is_forbidden_credential_path(path: &Path) -> bool {
    let mut prev_dot_config = false;
    for comp in path.components() {
        let Component::Normal(seg) = comp else {
            prev_dot_config = false;
            continue;
        };
        let bytes = seg.as_encoded_bytes();
        if is_forbidden_credential_component(bytes)
            || (prev_dot_config && bytes.eq_ignore_ascii_case(b"gcloud"))
        {
            return true;
        }
        prev_dot_config = bytes.eq_ignore_ascii_case(b".config");
    }
    path.file_name().is_some_and(|name| {
        let bytes = name.as_encoded_bytes();
        bytes.eq_ignore_ascii_case(b".env")
            || bytes
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b".env."))
    })
}

fn is_forbidden_credential_component(bytes: &[u8]) -> bool {
    bytes.eq_ignore_ascii_case(b".ssh")
        || bytes.eq_ignore_ascii_case(b".aws")
        || bytes.eq_ignore_ascii_case(b".gnupg")
        || bytes.eq_ignore_ascii_case(b".kube")
        || bytes.eq_ignore_ascii_case(b".netrc")
        || bytes.eq_ignore_ascii_case(b".npmrc")
        || bytes.eq_ignore_ascii_case(b".pypirc")
        || bytes.eq_ignore_ascii_case(b".gcloud")
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::lsp_live::uri::{canonicalize_workspace_root, path_to_file_uri};
    use tempfile::TempDir;

    #[test]
    fn external_mode_allows_regular_file_and_rejects_special_or_oversized() {
        let outer = TempDir::new().expect("outer");
        let root = outer.path().join("repo");
        fs::create_dir_all(&root).expect("mkdir repo");
        let canon_root = canonicalize_workspace_root(&root).expect("canon root");

        let outside = outer.path().join("outside.rs");
        fs::write(&outside, "pub fn ext() {}\n").expect("write outside");
        let outside_uri = path_to_file_uri(&outside, None).expect("outside uri");

        // Disabled by default -> OutsideWorkspace.
        assert!(matches!(
            resolve_uri_target(&canon_root, &outside_uri, false),
            Err(LspLiveError::OutsideWorkspace(_))
        ));

        // Enabled -> grounded canonical external path, readable within bound.
        let target = resolve_uri_target(&canon_root, &outside_uri, true).expect("resolve external");
        assert!(matches!(target, GroundedUri::External(_)));
        let text = read_grounded_file(&canon_root, &target, 1024).expect("read external");
        assert_eq!(text, "pub fn ext() {}\n");

        // Oversized external file rejected.
        assert!(matches!(
            read_grounded_file(&canon_root, &target, 4),
            Err(LspLiveError::MessageTooLarge { .. })
        ));

        // Directory rejected.
        let dir_uri = path_to_file_uri(outer.path(), None).expect("dir uri");
        assert!(matches!(
            resolve_uri_target(&canon_root, &dir_uri, true),
            Err(LspLiveError::OutsideWorkspace(_))
        ));

        #[cfg(unix)]
        {
            // /dev/null, /proc, /sys rejected (case-insensitively).
            for forbidden in [
                "file:///dev/null",
                "file:///DEV/null",
                "file:///proc/self/cmdline",
                "file:///Proc/self/cmdline",
                "file:///sys/kernel/notes",
                "file:///SYS/kernel/notes",
            ] {
                assert!(
                    matches!(
                        resolve_uri_target(&canon_root, forbidden, true),
                        Err(LspLiveError::OutsideWorkspace(_))
                    ),
                    "expected {forbidden} to be rejected"
                );
            }

            // FIFO rejected at both URI resolution and direct non-blocking open.
            let fifo = outer.path().join("ext.fifo");
            assert!(
                std::process::Command::new("mkfifo")
                    .arg(&fifo)
                    .status()
                    .expect("mkfifo")
                    .success()
            );
            let fifo_uri = path_to_file_uri(&fifo, None).expect("fifo uri");
            assert!(matches!(
                resolve_uri_target(&canon_root, &fifo_uri, true),
                Err(LspLiveError::OutsideWorkspace(_))
            ));
            assert!(matches!(
                read_external_file(&fifo, 1024),
                Err(LspLiveError::OutsideWorkspace(_))
            ));

            // Symlink inside workspace escaping outside stays rejected.
            let escape = canon_root.join("escape.rs");
            std::os::unix::fs::symlink(&outside, &escape).expect("symlink");
            let escape_uri = path_to_file_uri(&escape, None).expect("escape uri");
            assert!(matches!(
                resolve_uri_target(&canon_root, &escape_uri, true),
                Err(LspLiveError::OutsideWorkspace(_))
            ));
            assert!(matches!(
                read_external_file(&escape, 1024),
                Err(LspLiveError::OutsideWorkspace(_))
            ));
        }
    }

    #[test]
    fn copies_are_rejected_unless_the_queried_file_is_one() {
        let outer = TempDir::new().expect("outer");
        let root = canonicalize_workspace_root(outer.path()).expect("canon root");
        fs::create_dir_all(root.join(".git/worktrees/copy")).expect("git dir");
        fs::create_dir_all(root.join("trees/copy")).expect("worktree");
        fs::write(
            root.join("trees/copy/.git"),
            "gitdir: ../../.git/worktrees/copy\n",
        )
        .expect("marker");
        // Files of a copy stay reachable from a request about a file of that copy.
        for (queried, target, accepted) in [
            ("a.ts", "a.ts", true),
            ("a.ts", "trees/copy/a.ts", false),
            ("trees/copy/a.ts", "trees/copy/a.ts", true),
        ] {
            fs::write(root.join(target), "export {}\n").expect("source");
            let uri = path_to_file_uri(&root.join(target), None).expect("uri");
            let queried = RelativePath::new(queried).expect("relative path");
            for external in [false, true] {
                let scope = TargetScope::new(&root, &queried, external);
                assert_eq!(scope.resolve(&root, &uri).is_ok(), accepted, "{target}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn external_mode_rejects_workspace_symlink_via_non_canonical_alias() {
        let outer = TempDir::new().expect("outer");
        let real_root = outer.path().join("real_ws");
        fs::create_dir_all(&real_root).expect("mkdir real_ws");
        let canon_root = canonicalize_workspace_root(&real_root).expect("canon root");

        let outside = outer.path().join("outside.rs");
        fs::write(&outside, "pub fn ext() {}\n").expect("write outside");

        let escape = canon_root.join("escape.rs");
        std::os::unix::fs::symlink(&outside, &escape).expect("symlink escape");

        let alias_root = outer.path().join("alias_ws");
        std::os::unix::fs::symlink(&canon_root, &alias_root).expect("symlink alias");
        let alias_escape = alias_root.join("escape.rs");
        let alias_escape_uri = path_to_file_uri(&alias_escape, None).expect("alias escape uri");

        assert!(matches!(
            resolve_uri_target(&canon_root, &alias_escape_uri, true),
            Err(LspLiveError::OutsideWorkspace(_))
        ));

        // Directory symlink inside workspace accessed via alias also rejected.
        let outside_dir = outer.path().join("outside_dir");
        fs::create_dir_all(&outside_dir).expect("mkdir outside_dir");
        let nested_outside = outside_dir.join("nested.rs");
        fs::write(&nested_outside, "pub fn nested() {}\n").expect("write nested");
        let dir_escape = canon_root.join("linked_dir");
        std::os::unix::fs::symlink(&outside_dir, &dir_escape).expect("symlink dir");
        let alias_nested_uri =
            path_to_file_uri(&alias_root.join("linked_dir/nested.rs"), None).expect("nested uri");
        assert!(matches!(
            resolve_uri_target(&canon_root, &alias_nested_uri, true),
            Err(LspLiveError::OutsideWorkspace(_))
        ));
    }

    #[test]
    fn external_mode_rejects_env_and_credential_paths() {
        let outer = TempDir::new().expect("outer");
        let root = outer.path().join("repo");
        fs::create_dir_all(&root).expect("mkdir repo");
        let canon_root = canonicalize_workspace_root(&root).expect("canon root");

        let env_file = outer.path().join(".env");
        let env_local = outer.path().join(".env.local");
        let ssh_dir = outer.path().join(".ssh");
        let aws_dir = outer.path().join(".aws");
        let gnupg_dir = outer.path().join(".gnupg");
        let kube_dir = outer.path().join(".kube");
        let gcloud_dir = outer.path().join(".gcloud");
        let config_gcloud_dir = outer.path().join(".config/gcloud");
        for dir in [
            &ssh_dir,
            &aws_dir,
            &gnupg_dir,
            &kube_dir,
            &gcloud_dir,
            &config_gcloud_dir,
        ] {
            fs::create_dir_all(dir).expect("mkdir credential dir");
        }

        let ssh_key = ssh_dir.join("id_ed25519");
        let aws_creds = aws_dir.join("credentials");
        let gnupg_key = gnupg_dir.join("secring.gpg");
        let kube_config = kube_dir.join("config");
        let netrc_file = outer.path().join(".netrc");
        let npmrc_file = outer.path().join(".npmrc");
        let pypirc_file = outer.path().join(".pypirc");
        let dot_gcloud_creds = gcloud_dir.join("credentials.db");
        let config_gcloud_creds = config_gcloud_dir.join("credentials.db");

        for file in [
            &env_file,
            &env_local,
            &ssh_key,
            &aws_creds,
            &gnupg_key,
            &kube_config,
            &netrc_file,
            &npmrc_file,
            &pypirc_file,
            &dot_gcloud_creds,
            &config_gcloud_creds,
        ] {
            fs::write(file, "SECRET=1\n").expect("write secret");
            let uri = path_to_file_uri(file, None).expect("uri");
            assert!(
                matches!(
                    resolve_uri_target(&canon_root, &uri, true),
                    Err(LspLiveError::OutsideWorkspace(_))
                ),
                "expected {} to be rejected",
                file.display()
            );
        }
    }
}
