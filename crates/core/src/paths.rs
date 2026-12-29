//! Path forms used at the edges of the process.
//!
//! On Windows `std::fs::canonicalize` returns verbatim paths (`\\?\C:\...`). Rhumbly keeps
//! them internally and converts them only for output, URIs and child processes. Other
//! platforms return every path unchanged.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(not(windows))]
mod unchanged;
#[cfg(not(windows))]
use unchanged as platform;

#[cfg(test)]
mod tests;

use serde::{Serialize, Serializer};
use std::path::Path;

/// The familiar form of a verbatim drive path, only where Windows reads both forms as the
/// same file. Network, device, long and unusual paths are returned unchanged.
#[must_use]
pub fn simplified(path: &Path) -> &Path {
    platform::simplified(path)
}

/// Drops the verbatim prefix of a drive path, whatever its length.
///
/// For URIs and for comparing with paths parsed from URIs, never for file access.
#[must_use]
pub fn without_verbatim_prefix(path: &Path) -> &Path {
    platform::without_verbatim_prefix(path)
}

/// Serializes a path in its [`simplified`] form. For output-only fields.
///
/// # Errors
/// Returns the serializer's error, including for a path that is not UTF-8.
pub fn serialize_simplified<S: Serializer>(
    path: &impl AsRef<Path>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    simplified(path.as_ref()).serialize(serializer)
}

/// [`serialize_simplified`] for an optional path.
///
/// # Errors
/// Returns the serializer's error, including for a path that is not UTF-8.
pub fn serialize_simplified_option<S: Serializer, P: AsRef<Path>>(
    path: &Option<P>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    path.as_ref()
        .map(|path| simplified(path.as_ref()))
        .serialize(serializer)
}
