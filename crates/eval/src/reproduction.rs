//! Portable replay commands and home-path redaction.
use crate::{EvalError, SIGNAL};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

pub(crate) struct Reproduction {
    pub(crate) cwd: String,
    pub(crate) commands: String,
}

impl Reproduction {
    pub(crate) fn new(
        root: &Path,
        cwd: &Path,
        arguments: &[OsString],
        home: Option<&Path>,
    ) -> Result<Self, EvalError> {
        let relative = relative_path(root, &cwd.canonicalize()?);
        let directory = shell_argument(root.as_os_str(), home)?;
        let cwd = utf8(relative.as_os_str())?.to_owned();
        let replay_cwd = if cwd.starts_with('-') {
            format!("./{cwd}")
        } else {
            cwd.clone()
        };
        let command = arguments
            .iter()
            .map(|argument| shell_argument(argument, home))
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        Ok(Self {
            commands: format!(
                "# signal: {SIGNAL}\ncd {directory} && cd {} && {command}\n",
                quote(&replay_cwd)
            ),
            cwd,
        })
    }
}

fn relative_path(root: &Path, cwd: &Path) -> PathBuf {
    for (levels, ancestor) in root.ancestors().enumerate() {
        if let Ok(suffix) = cwd.strip_prefix(ancestor) {
            let mut relative: PathBuf = std::iter::repeat_n("..", levels).collect();
            relative.push(suffix);
            if relative.as_os_str().is_empty() {
                relative.push(".");
            }
            return relative;
        }
    }
    cwd.to_owned()
}

fn shell_argument(argument: &OsStr, home: Option<&Path>) -> Result<String, EvalError> {
    let text = utf8(argument)?;
    if let Some(tail) = home.and_then(|home| Path::new(text).strip_prefix(home).ok()) {
        return home_argument(tail);
    }
    if let Some((option, value)) = text.split_once('=')
        && matches!(option, "--out" | "--repo" | "--rg-path" | "--cache")
        && let Some(tail) = home.and_then(|home| Path::new(value).strip_prefix(home).ok())
    {
        return Ok(format!("{} {}", quote(option), home_argument(tail)?));
    }
    Ok(quote(text))
}

fn home_argument(tail: &Path) -> Result<String, EvalError> {
    if tail.as_os_str().is_empty() {
        return Ok("~".into());
    }
    Ok(format!("~/{}", quote(utf8(tail.as_os_str())?)))
}

fn utf8(argument: &OsStr) -> Result<&str, EvalError> {
    argument.to_str().ok_or_else(|| {
        EvalError::Invalid(
            "reproduction command requires UTF-8 arguments and working directory".into(),
        )
    })
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(crate) fn redact(value: String, home: Option<&Path>) -> String {
    match home.and_then(Path::to_str) {
        Some(home) if value == home => "~".into(),
        Some(home) if home != "/" && !home.is_empty() => value.replace(&format!("{home}/"), "~/"),
        _ => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_redacts_only_home_paths_and_preserves_argument_boundaries() -> Result<(), EvalError> {
        let home = Some(Path::new("/home/developer"));
        assert_eq!(
            shell_argument(OsStr::new("/home/developer/bin/rhumbly"), home)?,
            "~/'bin/rhumbly'"
        );
        assert_eq!(
            shell_argument(OsStr::new("--out=/home/developer/a'b"), home)?,
            "'--out' ~/'a'\\''b'"
        );
        assert_eq!(
            shell_argument(OsStr::new("/home/developer-other/rhumbly"), home)?,
            "'/home/developer-other/rhumbly'"
        );
        assert_eq!(
            relative_path(Path::new("/repo"), Path::new("/repo/src")),
            Path::new("src")
        );
        assert_eq!(
            relative_path(Path::new("/repo"), Path::new("/other")),
            Path::new("../other")
        );
        Ok(())
    }
}
