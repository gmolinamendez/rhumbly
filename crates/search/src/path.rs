use crate::{
    HitKind, PATH_EXTRACTOR, Provenance, SearchError, SearchHit, SearchRequest, Skipped,
    budget::Collector, deadline::Deadline,
};
use rhumbly_core::{Certainty, Revision};
use rhumbly_store::FileRecord;
use rhumbly_workspace::{PathFilter, stamps, stat_regular_file};
use std::{cmp::Reverse, path::Path};

/// Offers path substring hits: exact basename first, then shorter paths, then path bytes.
/// Each offered path is checked against the file's current size and mtime; a missing,
/// non-regular or changed file is stale and excluded.
pub(crate) fn collect(
    root: &Path,
    revision: Option<&Revision>,
    files: &[FileRecord],
    request: &SearchRequest,
    collector: &mut Collector,
    skipped: &mut Skipped,
    deadline: Deadline,
) {
    let fold = |text: &str| {
        if request.ignore_case {
            text.to_lowercase()
        } else {
            text.to_owned()
        }
    };
    let pattern = fold(&request.pattern);
    let mut found: Vec<(bool, &FileRecord)> = files
        .iter()
        .filter_map(|record| {
            let path = fold(record.path.as_str());
            let basename = path.rsplit('/').next().unwrap_or(&path);
            path.contains(&pattern)
                .then(|| (basename == pattern, record))
        })
        .collect();
    found.sort_by(|(left_exact, left), (right_exact, right)| {
        (Reverse(*left_exact), left.path.as_str().len(), &left.path).cmp(&(
            Reverse(*right_exact),
            right.path.as_str().len(),
            &right.path,
        ))
    });
    collector.begin_file();
    for (_, record) in found {
        if collector.should_stop() {
            break;
        }
        if deadline.expired() {
            collector.time_out();
        }
        if collector.is_closed() {
            collector.omit();
            continue;
        }
        if !metadata_matches(root, record) {
            skipped.note_stale(&record.path);
            continue;
        }
        collector.offer(SearchHit {
            kind: HitKind::Path,
            path: record.path.clone(),
            line: None,
            column: None,
            byte_range: None,
            snippet: None,
            provenance: Provenance {
                revision: revision.cloned(),
                file_hash: record.content_hash,
                extractor: PATH_EXTRACTOR,
                certainty: Certainty::Explicit,
            },
        });
    }
}

fn metadata_matches(root: &Path, record: &FileRecord) -> bool {
    matches!(
        stat_regular_file(root, &record.path),
        Ok(Some(metadata))
            if stamps(&metadata).is_ok_and(|(size, mtime_ns)| {
                (size, mtime_ns) == (record.size, record.mtime_ns)
            })
    )
}

/// Compiles a `--path` value: a repository-relative file, directory or glob.
pub fn compile_glob(pattern: &str) -> Result<PathFilter, SearchError> {
    pattern.parse().map_err(|_| SearchError::InvalidPathGlob)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhumbly_core::RelativePath;

    #[test]
    fn path_glob_is_rooted_and_respects_component_boundaries()
    -> Result<(), Box<dyn std::error::Error>> {
        let glob = compile_glob("src/*.rs")?;
        assert!(glob.matches(&RelativePath::new("src/lib.rs")?));
        assert!(!glob.matches(&RelativePath::new("prefix/src/lib.rs")?));
        assert!(!glob.matches(&RelativePath::new("src/nested/lib.rs")?));
        assert!(compile_glob("src/[").is_err());
        Ok(())
    }
}
