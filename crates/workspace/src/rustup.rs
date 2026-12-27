//! rustup proxies: `rust-analyzer` installed as a link to the `rustup` binary.

use std::{
    ffi::OsStr,
    fs,
    path::{Component, Path, PathBuf},
};

/// Tools that rustup installs as proxies.
const PROXIES: [&str; 1] = ["rust-analyzer"];
/// Toolchain files rustup reads from the working directory and its ancestors.
const TOOLCHAIN_FILES: [&str; 2] = ["rust-toolchain", "rust-toolchain.toml"];
/// Bound on a toolchain file read; real files are a few lines.
const MAX_TOOLCHAIN_FILE_BYTES: u64 = 64 * 1024;

/// Whether the resolved binary is the rust-analyzer rustup proxy.
pub fn is_proxy(name: &str, canonical: &Path) -> bool {
    PROXIES.contains(&name) && canonical.file_name() == Some(OsStr::new("rustup"))
}

/// Rebuilds a proxy path from its canonical parent directory, rejecting `.`/`..`
/// components, so the path Rhumbly runs is the one whose directory was checked.
pub fn normalized_proxy(path: &Path, name: &str) -> Result<PathBuf, String> {
    if path
        .components()
        .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
    {
        return Err("proxy path must not contain `.` or `..` components".to_owned());
    }
    let parent = path
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
        .ok_or("proxy directory must exist")?;
    Ok(parent.join(name))
}

/// rustup honors `path = "..."` toolchains from the working directory and every
/// ancestor without installing anything, which would let the repository (or a
/// file above it) choose the binary that runs as `rust-analyzer`. Channel names
/// stay allowed. Returns the channel rustup would select from these files (the
/// closest directory wins; `rust-toolchain` before `rust-toolchain.toml`), so the
/// caller can pin it with `RUSTUP_TOOLCHAIN` and stop later re-reads.
pub fn repository_toolchain(root: &Path) -> Result<Option<String>, String> {
    // rustup uses the closest directory holding a toolchain file; every file is
    // still checked for a path selection.
    let mut selected: Option<Option<String>> = None;
    for directory in root.ancestors() {
        for file in TOOLCHAIN_FILES {
            let Some(text) = read_toolchain_file(&directory.join(file))? else {
                continue;
            };
            let channel = parse_channel(file, &text)
                .map_err(|reason| format!("{} {reason}", directory.join(file).display()))?;
            if selected.is_none() {
                selected = Some(channel);
            }
        }
    }
    Ok(selected.flatten())
}

/// The user's default toolchain from rustup's own (trusted) settings file.
pub fn default_toolchain(rustup_home: &Path) -> Option<String> {
    let text = read_toolchain_file(&rustup_home.join("settings.toml")).ok()??;
    let table = text.parse::<toml::Table>().ok()?;
    let name = table.get("default_toolchain")?.as_str()?;
    (!looks_like_path(name)).then(|| name.to_owned())
}

fn read_toolchain_file(path: &Path) -> Result<Option<String>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if !metadata.is_file() || metadata.len() > MAX_TOOLCHAIN_FILE_BYTES {
        return Err(format!("{} must be a small regular file", path.display()));
    }
    fs::read_to_string(path)
        .map(Some)
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn parse_channel(file: &str, text: &str) -> Result<Option<String>, &'static str> {
    const PATH_SELECTION: &str =
        "selects a toolchain by path; the rustup proxy would run a repository-chosen binary";
    let trimmed = text.trim();
    if file == "rust-toolchain" && !trimmed.contains('\n') {
        if looks_like_path(trimmed) {
            return Err(PATH_SELECTION);
        }
        if !trimmed.is_empty()
            && trimmed
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Ok(Some(trimmed.to_owned()));
        }
    }
    if trimmed.lines().count() > 1
        && file == "rust-toolchain"
        && trimmed.lines().any(|line| looks_like_path(line.trim()))
    {
        return Err(PATH_SELECTION);
    }
    let table = text
        .parse::<toml::Table>()
        .map_err(|_| "is not a valid toolchain file")?;
    let toolchain = table
        .get("toolchain")
        .and_then(toml::Value::as_table)
        .ok_or("does not have a valid [toolchain] table")?;
    if toolchain.contains_key("path") {
        return Err(PATH_SELECTION);
    }
    match toolchain.get("channel") {
        None => Ok(None),
        Some(channel) => match channel.as_str() {
            Some(name) if looks_like_path(name) => Err(PATH_SELECTION),
            Some(name) if !name.trim().is_empty() => Ok(Some(name.to_owned())),
            _ => Err("has an invalid toolchain channel"),
        },
    }
}

/// Channel names (`stable`, `1.86.0`, `nightly-2025-01-01`) never contain path
/// separators or start with `.`; anything that does could be read as a path.
fn looks_like_path(channel: &str) -> bool {
    channel.contains(['/', '\\', ':']) || channel.trim_start().starts_with('.')
}
