//! Strict `file://` URI conversion and repository-scope containment validation.

use crate::lsp_live::LspLiveError;
use rhumbly_core::{RelativePath, without_verbatim_prefix};
use std::{
    borrow::Cow,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

/// Canonicalizes `workspace_root` and verifies it is an existing directory.
pub fn canonicalize_workspace_root(workspace_root: &Path) -> Result<PathBuf, LspLiveError> {
    let canon = fs::canonicalize(workspace_root)
        .map_err(|_| LspLiveError::InvalidWorkspaceRoot(workspace_root.display().to_string()))?;
    let meta = fs::symlink_metadata(&canon)
        .map_err(|_| LspLiveError::InvalidWorkspaceRoot(workspace_root.display().to_string()))?;
    if !meta.file_type().is_dir() || meta.file_type().is_symlink() {
        return Err(LspLiveError::InvalidWorkspaceRoot(
            workspace_root.display().to_string(),
        ));
    }
    Ok(canon)
}

/// Converts a canonical workspace root and optional relative path into a `file://` URI.
pub fn path_to_file_uri(
    canonical_root: &Path,
    relative: Option<&RelativePath>,
) -> Result<String, LspLiveError> {
    let full = match relative {
        Some(rel) => canonical_root.join(rel.as_str()),
        None => canonical_root.to_path_buf(),
    };
    let raw = without_verbatim_prefix(&full)
        .to_str()
        .ok_or_else(|| LspLiveError::InvalidUri("non-UTF-8 path".to_owned()))?;
    let raw = platform_uri_path(raw)?;
    let mut uri = String::from("file://");
    if !raw.starts_with('/') {
        uri.push('/');
    }
    percent_encode_path(&raw, &mut uri);
    Ok(uri)
}

/// The `/`-separated form of a path. Windows paths without a drive letter, such as network
/// shares, have no local URI.
#[cfg(windows)]
fn platform_uri_path(path: &str) -> Result<Cow<'_, str>, LspLiveError> {
    if !has_drive(path, '\\') && !has_drive(path, '/') {
        return Err(LspLiveError::InvalidUri(path.to_owned()));
    }
    Ok(Cow::Owned(path.replace('\\', "/")))
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)]
fn platform_uri_path(path: &str) -> Result<Cow<'_, str>, LspLiveError> {
    Ok(Cow::Borrowed(path))
}

#[cfg(windows)]
fn has_drive(path: &str, separator: char) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && char::from(bytes[2]) == separator
}

/// Validates that `uri` is a local `file://` URI strictly inside `workspace_root`
/// with no `..` components and no symlink components, returning its [`RelativePath`].
pub fn uri_to_relative_path(
    workspace_root: &Path,
    uri: &str,
) -> Result<RelativePath, LspLiveError> {
    let canon_root = canonicalize_workspace_root(workspace_root)?;
    let target_path = decode_file_uri(uri)?;
    validate_no_dot_components(&target_path)?;
    let rel = strip_workspace_prefix(workspace_root, &canon_root, &target_path, uri)?;
    let _ = verify_no_symlinks_and_regular(&canon_root, rel, uri)?;
    to_relative_path(rel, uri)
}

/// Reads a regular workspace file bounded by `max_bytes`, rejecting symlinks.
pub fn read_workspace_file(
    canonical_root: &Path,
    relative: &RelativePath,
    max_bytes: usize,
) -> Result<String, LspLiveError> {
    #[cfg_attr(not(unix), allow(unused_variables))]
    let pre_meta = verify_no_symlinks_and_regular(
        canonical_root,
        Path::new(relative.as_str()),
        relative.as_str(),
    )?;
    let full = canonical_root.join(relative.as_str());
    let file = fs::File::open(&full)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(LspLiveError::OutsideWorkspace(relative.as_str().to_owned()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (meta.dev(), meta.ino()) != (pre_meta.dev(), pre_meta.ino()) {
            return Err(LspLiveError::OutsideWorkspace(relative.as_str().to_owned()));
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
        .map_err(|_| LspLiveError::Protocol(format!("file `{relative}` is not valid UTF-8")))
}

pub(super) fn decode_file_uri(uri: &str) -> Result<PathBuf, LspLiveError> {
    let rest = strip_file_scheme(uri)?;
    if rest.contains(['?', '#', '\0']) {
        return Err(LspLiveError::InvalidUri(uri.to_owned()));
    }
    let path_part = strip_local_authority(rest, uri)?;
    let decoded = percent_decode(path_part, uri)?;
    let normalized = normalize_platform_uri_path(decoded, uri)?;
    if normalized.contains('\0') {
        return Err(LspLiveError::InvalidUri(uri.to_owned()));
    }
    Ok(PathBuf::from(normalized))
}

fn strip_file_scheme(uri: &str) -> Result<&str, LspLiveError> {
    let prefix = uri
        .get(..7)
        .ok_or_else(|| LspLiveError::InvalidUri(uri.to_owned()))?;
    if !prefix.eq_ignore_ascii_case("file://") {
        return Err(LspLiveError::InvalidUri(uri.to_owned()));
    }
    Ok(&uri[7..])
}

fn strip_local_authority<'a>(rest: &'a str, uri: &str) -> Result<&'a str, LspLiveError> {
    if rest.starts_with('/') {
        return Ok(rest);
    }
    if let Some((authority, _)) = rest.split_once('/')
        && authority.eq_ignore_ascii_case("localhost")
    {
        return rest
            .get(authority.len()..)
            .ok_or_else(|| LspLiveError::InvalidUri(uri.to_owned()));
    }
    Err(LspLiveError::InvalidUri(uri.to_owned()))
}

fn percent_decode(input: &str, uri: &str) -> Result<String, LspLiveError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            let hi = bytes
                .get(idx + 1)
                .and_then(|&b| hex_val(b))
                .ok_or_else(|| LspLiveError::InvalidUri(uri.to_owned()))?;
            let lo = bytes
                .get(idx + 2)
                .and_then(|&b| hex_val(b))
                .ok_or_else(|| LspLiveError::InvalidUri(uri.to_owned()))?;
            let decoded_byte = (hi << 4) | lo;
            if matches!(decoded_byte, 0 | b'/' | b'\\') {
                return Err(LspLiveError::InvalidUri(uri.to_owned()));
            }
            out.push(decoded_byte);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|_| LspLiveError::InvalidUri(uri.to_owned()))
}

#[cfg(windows)]
fn normalize_platform_uri_path(decoded: String, uri: &str) -> Result<String, LspLiveError> {
    let trimmed = decoded.strip_prefix('/').unwrap_or(&decoded);
    // A second ':' names an alternate data stream, which would alias a checked file.
    if has_drive(trimmed, '/') && !trimmed[2..].contains(':') {
        return Ok(trimmed.replace('/', "\\"));
    }
    Err(LspLiveError::InvalidUri(uri.to_owned()))
}

#[cfg(not(windows))]
fn normalize_platform_uri_path(decoded: String, uri: &str) -> Result<String, LspLiveError> {
    if !decoded.starts_with('/') || decoded.contains('\\') {
        return Err(LspLiveError::InvalidUri(uri.to_owned()));
    }
    Ok(decoded)
}

pub(super) fn validate_no_dot_components(path: &Path) -> Result<(), LspLiveError> {
    for component in path.components() {
        if matches!(component, Component::ParentDir | Component::CurDir) {
            return Err(LspLiveError::OutsideWorkspace(path.display().to_string()));
        }
    }
    Ok(())
}

fn strip_workspace_prefix<'a>(
    raw_root: &Path,
    canon_root: &Path,
    target: &'a Path,
    uri: &str,
) -> Result<&'a Path, LspLiveError> {
    // Parsed URIs have no verbatim prefix. File access below still uses `canon_root`.
    if let Ok(rel) = target.strip_prefix(without_verbatim_prefix(canon_root)) {
        return Ok(rel);
    }
    if raw_root != canon_root
        && !raw_root
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        && let Ok(rel) = target.strip_prefix(without_verbatim_prefix(raw_root))
    {
        return Ok(rel);
    }
    Err(LspLiveError::OutsideWorkspace(uri.to_owned()))
}

fn verify_no_symlinks_and_regular(
    canon_root: &Path,
    rel: &Path,
    label: &str,
) -> Result<fs::Metadata, LspLiveError> {
    let mut parts = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(seg) => Some(seg),
            _ => None,
        })
        .peekable();

    let mut current = canon_root.to_path_buf();
    if parts.peek().is_none() {
        return Err(LspLiveError::OutsideWorkspace(label.to_owned()));
    }
    let mut leaf_meta = None;
    while let Some(part) = parts.next() {
        current.push(part);
        let meta = fs::symlink_metadata(&current)
            .map_err(|_| LspLiveError::OutsideWorkspace(label.to_owned()))?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            return Err(LspLiveError::OutsideWorkspace(label.to_owned()));
        }
        let is_last = parts.peek().is_none();
        if is_last {
            if !ft.is_file() {
                return Err(LspLiveError::OutsideWorkspace(label.to_owned()));
            }
            leaf_meta = Some(meta);
        } else if !ft.is_dir() {
            return Err(LspLiveError::OutsideWorkspace(label.to_owned()));
        }
    }

    let resolved =
        fs::canonicalize(&current).map_err(|_| LspLiveError::OutsideWorkspace(label.to_owned()))?;
    if !resolved.starts_with(canon_root) {
        return Err(LspLiveError::OutsideWorkspace(label.to_owned()));
    }
    leaf_meta.ok_or_else(|| LspLiveError::OutsideWorkspace(label.to_owned()))
}

fn to_relative_path(rel: &Path, uri: &str) -> Result<RelativePath, LspLiveError> {
    let mut segments = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(seg) => {
                let text = seg
                    .to_str()
                    .ok_or_else(|| LspLiveError::InvalidUri(uri.to_owned()))?;
                segments.push(text);
            }
            _ => return Err(LspLiveError::OutsideWorkspace(uri.to_owned())),
        }
    }
    RelativePath::new(segments.join("/"))
        .map_err(|_| LspLiveError::OutsideWorkspace(uri.to_owned()))
}

fn percent_encode_path(input: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in input.bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~' | b':');
        if keep {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
