use crate::process;
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub(super) enum Unavailable {
    #[error("no SCIP indexer configured for this language")]
    Unsupported,
    #[error("{0} not found")]
    Missing(&'static str),
    #[error(
        "{0} must point to an absolute, executable regular file outside the eval cache and worktree, with no group or world write permission"
    )]
    BadOverride(&'static str),
}

pub(super) fn indexer(
    language: &str,
    path: &OsStr,
    forbidden_roots: &[&Path],
    lookup: impl Fn(&str) -> Option<OsString>,
) -> Result<(&'static str, PathBuf), Unavailable> {
    let (name, key) = match language {
        "rust" => ("rust-analyzer", None),
        "csharp" => ("scip-dotnet", None),
        "php" => ("scip-php", None),
        "typescript" | "javascript" => ("scip-typescript", Some("RHUMBLY_EVAL_SCIP_TYPESCRIPT")),
        "python" => ("scip-python", Some("RHUMBLY_EVAL_SCIP_PYTHON")),
        "go" => ("scip-go", Some("RHUMBLY_EVAL_SCIP_GO")),
        _ => return Err(Unavailable::Unsupported),
    };
    let executable =
        if let Some((key, value)) = key.and_then(|key| lookup(key).map(|value| (key, value))) {
            let requested = Path::new(&value);
            let executable =
                process::trusted_executable(requested).ok_or(Unavailable::BadOverride(key))?;
            let parent = requested
                .parent()
                .and_then(|dir| dir.canonicalize().ok())
                .ok_or(Unavailable::BadOverride(key))?;
            for root in forbidden_roots {
                let root = root
                    .canonicalize()
                    .map_err(|_| Unavailable::BadOverride(key))?;
                if executable.starts_with(&root) || parent.starts_with(&root) {
                    return Err(Unavailable::BadOverride(key));
                }
            }
            executable
        } else {
            process::executable(path, name).ok_or(Unavailable::Missing(name))?
        };
    Ok((name, executable))
}

#[cfg(all(test, unix))]
#[path = "resolve_tests.rs"]
mod tests;
