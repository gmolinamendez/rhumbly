use rhumbly_core::ContentHash;
use rhumbly_store::FileRecord;
use rhumbly_workspace::{WalkLimits, open_regular_file};
use std::{io::Read, path::Path};

/// Reads the file into `buffer` and confirms it still has the indexed content.
/// Missing, unreadable, resized or rehashed files are stale.
pub fn read_verified(
    root: &Path,
    record: &FileRecord,
    expected: &ContentHash,
    buffer: &mut Vec<u8>,
) -> bool {
    buffer.clear();
    let limit = record.size.min(WalkLimits::default().max_file_bytes);
    let Ok(Some(file)) = open_regular_file(root, &record.path) else {
        return false;
    };
    // One extra byte detects growth while keeping the read bounded.
    if file
        .take(limit.saturating_add(1))
        .read_to_end(buffer)
        .is_err()
    {
        return false;
    }
    u64::try_from(buffer.len()) == Ok(record.size)
        && blake3::hash(buffer).as_bytes() == expected.as_bytes()
}
