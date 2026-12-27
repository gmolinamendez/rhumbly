//! Opaque expansion handles.
//!
//! A handle is `ah1.` followed by the unpadded base64url of a fixed binary header and the
//! path: generation (i64), start (u64), end (u64), file hash (32 bytes), UTF-8 path, all
//! big-endian. It is not a security token and carries no signature. Integrity comes from
//! checking the named generation, file hash and bytes against the index when it is expanded.

use crate::{ContextError, base64};
use rhumbly_core::{ByteRange, ContentHash, RelativePath};
use rhumbly_index::GenerationId;

/// Version prefix of the handle format.
const PREFIX: &str = "ah1.";
/// Longest accepted handle text.
pub const MAX_HANDLE_BYTES: usize = 2048;
const HEADER_BYTES: usize = 8 + 8 + 8 + 32;

/// The bytes an expansion handle names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handle {
    /// Published generation the handle was issued for.
    pub generation: GenerationId,
    /// Repository-relative path.
    pub path: RelativePath,
    /// Byte range of the unit in the file.
    pub range: ByteRange,
    /// Digest of the file the range was cut from.
    pub file_hash: ContentHash,
}

impl Handle {
    /// Renders the handle text.
    pub fn encode(&self) -> String {
        let mut bytes = Vec::with_capacity(HEADER_BYTES + self.path.as_str().len());
        bytes.extend_from_slice(&self.generation.to_be_bytes());
        bytes.extend_from_slice(&self.range.start().to_be_bytes());
        bytes.extend_from_slice(&self.range.end().to_be_bytes());
        bytes.extend_from_slice(self.file_hash.as_bytes());
        bytes.extend_from_slice(self.path.as_str().as_bytes());
        format!("{PREFIX}{}", base64::encode(&bytes))
    }

    /// The handle text, or `None` when it would exceed [`MAX_HANDLE_BYTES`], which `decode`
    /// would reject. A context item then carries no handle rather than an unusable one.
    pub fn encode_bounded(&self) -> Option<String> {
        Some(self.encode()).filter(|text| text.len() <= MAX_HANDLE_BYTES)
    }

    /// Parses and validates a handle. Rejects oversized, mis-versioned, non-canonical or
    /// structurally invalid text, and any path that is not a canonical relative path.
    pub fn decode(text: &str) -> Result<Self, ContextError> {
        if text.len() > MAX_HANDLE_BYTES {
            return Err(ContextError::MalformedHandle("handle is too long"));
        }
        let body = text
            .strip_prefix(PREFIX)
            .ok_or(ContextError::MalformedHandle("unknown handle version"))?;
        let bytes = base64::decode(body)
            .filter(|bytes| bytes.len() > HEADER_BYTES)
            .ok_or(ContextError::MalformedHandle(
                "handle is not valid base64url",
            ))?;
        let (header, path) = bytes.split_at(HEADER_BYTES);
        let word =
            |offset: usize| -> Option<[u8; 8]> { header.get(offset..offset + 8)?.try_into().ok() };
        let malformed = || ContextError::MalformedHandle("handle header is truncated");
        let generation = i64::from_be_bytes(word(0).ok_or_else(malformed)?);
        let start = u64::from_be_bytes(word(8).ok_or_else(malformed)?);
        let end = u64::from_be_bytes(word(16).ok_or_else(malformed)?);
        let hash: [u8; 32] = header
            .get(24..HEADER_BYTES)
            .and_then(|slice| slice.try_into().ok())
            .ok_or_else(malformed)?;
        let path = std::str::from_utf8(path)
            .ok()
            .and_then(|path| RelativePath::new(path).ok())
            .ok_or(ContextError::MalformedHandle("handle path is invalid"))?;
        let range = ByteRange::new(start, end)
            .ok()
            .filter(|range| !range.is_empty())
            .ok_or(ContextError::MalformedHandle("handle range is invalid"))?;
        Ok(Self {
            generation,
            path,
            range,
            file_hash: ContentHash::new(hash),
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn sample() -> Handle {
        Handle {
            generation: 7,
            path: RelativePath::new("src/lib.rs").expect("path"),
            range: ByteRange::new(3, 99).expect("range"),
            file_hash: ContentHash::new([9; 32]),
        }
    }

    fn raw(path: &str, start: u64, end: u64) -> String {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&7_i64.to_be_bytes());
        bytes.extend_from_slice(&start.to_be_bytes());
        bytes.extend_from_slice(&end.to_be_bytes());
        bytes.extend_from_slice(&[9; 32]);
        bytes.extend_from_slice(path.as_bytes());
        format!("{PREFIX}{}", base64::encode(&bytes))
    }

    #[test]
    fn round_trips() {
        let handle = sample();
        assert_eq!(Handle::decode(&handle.encode()).expect("decode"), handle);
        assert!(handle.encode().starts_with("ah1."));
    }

    #[test]
    fn rejects_traversal_absolute_and_empty_paths_and_bad_ranges() {
        assert!(Handle::decode(&raw("src/lib.rs", 3, 99)).is_ok());
        for path in ["../etc/passwd", "a/../b", "/abs", "a//b", "./a", "a\0b", ""] {
            assert!(
                matches!(
                    Handle::decode(&raw(path, 3, 99)),
                    Err(ContextError::MalformedHandle(_))
                ),
                "{path:?}"
            );
        }
        assert!(Handle::decode(&raw("a.rs", 9, 3)).is_err());
        assert!(Handle::decode(&raw("a.rs", 5, 5)).is_err());
    }

    #[test]
    fn a_handle_the_decoder_would_reject_is_never_emitted() {
        let mut handle = sample();
        assert!(handle.encode_bounded().is_some());
        handle.path = RelativePath::new(format!("{}/x.rs", "d".repeat(1_600))).expect("path");
        assert!(handle.encode().len() > MAX_HANDLE_BYTES);
        assert_eq!(handle.encode_bounded(), None);
    }

    #[test]
    fn rejects_oversized_and_truncated_handles() {
        let long = format!("{PREFIX}{}", "A".repeat(MAX_HANDLE_BYTES));
        assert!(Handle::decode(&long).is_err());
        let short = format!("{PREFIX}{}", base64::encode(&[0; HEADER_BYTES]));
        assert!(Handle::decode(&short).is_err());
    }

    /// A deterministic stand-in for a fuzzer: arbitrary bytes behind a valid prefix never panic,
    /// and whatever is accepted re-encodes to the same text.
    #[test]
    fn arbitrary_bytes_never_panic_and_accepted_handles_round_trip() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for round in 0..3_000_usize {
            let length = round % 120;
            let bytes: Vec<u8> = (0..length)
                .map(|_| {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    state.to_be_bytes()[0]
                })
                .collect();
            let text = format!("{PREFIX}{}", base64::encode(&bytes));
            if let Ok(handle) = Handle::decode(&text) {
                assert_eq!(handle.encode(), text);
            }
        }
    }
}
