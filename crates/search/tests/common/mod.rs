#![allow(dead_code, clippy::expect_used)]

use rhumbly_index::{WalkLimits, index};
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_LIMIT, DEFAULT_TIMEOUT, SearchMode, SearchReport,
    SearchRequest, search,
};
use std::{fs, path::Path};
use tempfile::TempDir;

/// Writes files, indexes the workspace and returns it.
pub fn indexed(files: &[(&str, &[u8])]) -> TempDir {
    let directory = tempfile::tempdir().expect("create workspace");
    for (path, bytes) in files {
        let full = directory.path().join(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("create parents");
        fs::write(full, bytes).expect("write file");
    }
    index(directory.path(), &WalkLimits::default()).expect("index workspace");
    directory
}

pub fn request(pattern: &str, mode: SearchMode) -> SearchRequest {
    SearchRequest {
        pattern: pattern.to_owned(),
        mode,
        language: None,
        path: None,
        ignore_case: false,
        limit: DEFAULT_LIMIT,
        budget_bytes: DEFAULT_BUDGET_BYTES,
        format: BudgetFormat::Json,
        strict: false,
        timeout: DEFAULT_TIMEOUT,
    }
}

pub fn run(root: &Path, request: &SearchRequest) -> SearchReport {
    search(root, request).expect("search")
}
