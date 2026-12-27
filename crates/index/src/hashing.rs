use rhumbly_core::{ContentHash, RelativePath};
use rhumbly_store::{FileRecord, FileState};
use rhumbly_workspace::{WalkedFile, open_regular_file, stamps, stat_regular_file};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

/// A file record with how it was read.
pub(super) struct Recorded {
    pub(super) record: FileRecord,
    /// Whether reading failed with an I/O error.
    pub(super) read_failed: bool,
    /// Bytes actually read, including for files that ended up unstable.
    pub(super) bytes_read: u64,
}

pub(super) fn record(
    root: &Path,
    walked: WalkedFile,
    max_bytes: u64,
    buffer: Option<&mut Vec<u8>>,
) -> Recorded {
    let mut record = FileRecord {
        path: walked.path,
        size: walked.size,
        mtime_ns: walked.mtime_ns,
        content_hash: None,
        file_state: FileState::Unstable,
    };
    let after = match observe_with_buffer(root, &record.path, max_bytes, buffer) {
        Ok(Some(after)) => after,
        Ok(None) => return Recorded::new(record, false, 0),
        Err(_) => return Recorded::new(record, true, 0),
    };
    let bytes_read = after.bytes_read;
    let changed = after.changed || (record.size, record.mtime_ns) != (after.size, after.mtime_ns);
    record.size = after.size;
    record.mtime_ns = after.mtime_ns;
    if !changed {
        record.content_hash = after.hash;
        record.file_state = if after.hash.is_some() {
            FileState::Hashed
        } else {
            FileState::Oversized
        };
    }
    Recorded::new(record, false, bytes_read)
}

impl Recorded {
    fn new(record: FileRecord, read_failed: bool, bytes_read: u64) -> Self {
        Self {
            record,
            read_failed,
            bytes_read,
        }
    }
}

pub(super) struct Observation {
    pub(super) size: u64,
    mtime_ns: i64,
    pub(super) hash: Option<ContentHash>,
    pub(super) changed: bool,
    /// Bytes read from the file; zero when it was not read.
    pub(super) bytes_read: u64,
}

pub(super) fn observe(
    root: &Path,
    path: &RelativePath,
    max_bytes: u64,
) -> io::Result<Option<Observation>> {
    observe_with_buffer(root, path, max_bytes, None)
}

pub(super) fn observe_with_buffer(
    root: &Path,
    path: &RelativePath,
    max_bytes: u64,
    buffer: Option<&mut Vec<u8>>,
) -> io::Result<Option<Observation>> {
    let Some(file) = open_regular_file(root, path)? else {
        return Ok(None);
    };
    let mut observed = read(file, max_bytes, buffer)?;
    let Some(metadata) = stat_regular_file(root, path)? else {
        observed.changed = true;
        return Ok(Some(observed));
    };
    observed.changed |= stamps(&metadata)? != (observed.size, observed.mtime_ns);
    Ok(Some(observed))
}

fn read(mut file: File, max_bytes: u64, buffer: Option<&mut Vec<u8>>) -> io::Result<Observation> {
    let before = stamps(&file.metadata()?)?;
    if before.0 > max_bytes {
        return Ok(Observation {
            size: before.0,
            mtime_ns: before.1,
            hash: None,
            changed: false,
            bytes_read: 0,
        });
    }

    // Allow one extra byte to detect growth while keeping reads bounded.
    let limit = max_bytes.saturating_add(1);
    let mut reader = (&mut file).take(limit);
    let hash = if let Some(buffer) = buffer {
        buffer.clear();
        reader.read_to_end(buffer)?;
        blake3::hash(buffer)
    } else {
        let mut hasher = blake3::Hasher::new();
        hasher.update_reader(&mut reader)?;
        hasher.finalize()
    };
    let bytes_read = limit - reader.limit();
    let (size, mtime_ns) = stamps(&file.metadata()?)?;
    let changed = before != (size, mtime_ns) || bytes_read != size;
    Ok(Observation {
        size,
        mtime_ns,
        hash: (!changed).then(|| ContentHash::new(*hash.as_bytes())),
        changed,
        bytes_read,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use rhumbly_workspace::{WalkLimits, discover, walk};
    use std::fs;

    #[test]
    fn retains_unstable_records_when_a_walked_file_changes_or_stops_being_regular() {
        let directory = tempfile::tempdir().expect("create workspace");
        let workspace = discover(directory.path()).expect("discover workspace");
        let changed = workspace.root.join("changed");
        let replaced = workspace.root.join("replaced");
        fs::write(&changed, b"before").expect("write source");
        fs::write(&replaced, b"before").expect("write source");
        let limits = WalkLimits::default();
        let walked = walk(&workspace, &limits).expect("walk source").files;
        assert_eq!(walked.len(), 2);

        fs::write(changed, b"changed size").expect("edit source");
        fs::remove_file(&replaced).expect("remove source");
        fs::create_dir(replaced).expect("replace source with a directory");

        for file in walked {
            let recorded = record(&workspace.root, file, limits.max_file_bytes, None);
            assert!(!recorded.read_failed);
            assert_eq!(
                (recorded.record.file_state, recorded.record.content_hash),
                (FileState::Unstable, None)
            );
        }
    }
}
