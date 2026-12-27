use crate::{FileRecord, FileState, IndexError, IndexLimits, extraction, hashing};
use rhumbly_core::language_for_path;
use std::path::Path;

#[derive(Default)]
pub(super) struct ObservedFiles {
    pub(super) files: Vec<FileRecord>,
    buffer: Vec<u8>,
    pub(super) oversized: usize,
    pub(super) changed: usize,
    pub(super) unreadable: usize,
    total_bytes: u64,
}

impl ObservedFiles {
    pub(super) fn record(
        &mut self,
        root: &Path,
        file: rhumbly_workspace::WalkedFile,
        limits: &IndexLimits,
        extractions: &mut extraction::Pending,
    ) -> Result<(), IndexError> {
        let language = language_for_path(&file.path);
        let retain_buffer = language.is_some() && !too_large(file.size, limits);
        self.buffer.clear();
        let hashing::Recorded {
            record,
            read_failed,
            bytes_read,
        } = hashing::record(
            root,
            file,
            limits.walk.max_file_bytes,
            retain_buffer.then_some(&mut self.buffer),
        );
        self.unreadable += usize::from(read_failed);
        self.total_bytes = self.total_bytes.saturating_add(bytes_read);
        if self.total_bytes > limits.walk.max_total_bytes {
            return Err(IndexError::TotalBytesExceeded(limits.walk.max_total_bytes));
        }
        self.oversized += usize::from(record.file_state == FileState::Oversized);
        self.changed += usize::from(record.file_state == FileState::Unstable);
        if let Some(language) = language {
            if record.file_state != FileState::Unstable && too_large(record.size, limits) {
                extractions.counts.extraction_skipped_large += 1;
            } else if let Some(hash) = record.content_hash {
                extractions.extract(hash, language, &self.buffer);
            }
        }
        self.files.push(record);
        Ok(())
    }
}

fn too_large(size: u64, limits: &IndexLimits) -> bool {
    usize::try_from(size).map_or(true, |size| size > limits.extraction.max_input_bytes)
}
