#![allow(dead_code, clippy::expect_used)]

use rhumbly_context::{ContextReport, ContextRequest};
use rhumbly_index::{WalkLimits, index};
use std::{fs, path::Path, time::Duration};
use tempfile::{TempDir, tempdir};

pub const REPOSITORY_CS: &str = "namespace App.Data\n{\n    public class Repository\n    {\n        public void Refresh()\n        {\n            Reload();\n        }\n\n        private void Reload() { }\n    }\n}\n";
pub const SERVICE_CS: &str = "namespace App.Data\n{\n    public class Service\n    {\n        private Repository repository;\n\n        public void Run()\n        {\n            repository.Refresh();\n        }\n    }\n}\n";
pub const WORKER_RS: &str = "pub fn spawn_worker() {\n    poll();\n}\n\nfn poll() {}\n";
pub const REPORT_PHP: &str =
    "<?php\nclass Report\n{\n    public function render()\n    {\n        return 1;\n    }\n}\n";

/// A small Rust, C# and PHP workspace, already indexed.
pub fn fixture() -> TempDir {
    let repo = tempdir().expect("create workspace");
    for (path, source) in [
        ("src/Repository.cs", REPOSITORY_CS),
        ("src/Service.cs", SERVICE_CS),
        ("src/worker.rs", WORKER_RS),
        ("src/Report.php", REPORT_PHP),
    ] {
        write(repo.path(), path, source);
    }
    reindex(repo.path());
    repo
}

pub fn write(root: &Path, path: &str, source: &str) {
    let target = root.join(path);
    fs::create_dir_all(target.parent().expect("parent")).expect("create directory");
    fs::write(target, source).expect("write fixture");
}

pub fn reindex(root: &Path) {
    index(root, &WalkLimits::default()).expect("index fixture");
}

pub fn request(task: &str, budget_bytes: usize) -> ContextRequest {
    ContextRequest {
        task: task.to_owned(),
        budget_bytes,
        limit: 40,
        language: None,
        strict: false,
        timeout: Duration::from_secs(30),
    }
}

pub fn compile(root: &Path, task: &str, budget_bytes: usize) -> ContextReport {
    rhumbly_context::compile(root, &request(task, budget_bytes)).expect("compile context")
}
