use super::super::live_semantic_mock;
use std::{env, path::Path};

#[cfg(unix)]
use super::{parse, rename, rhumbly, server};
#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use tempfile::tempdir;

pub(crate) fn serve_preset() -> bool {
    let Some(arg) = env::args_os().next() else {
        return false;
    };
    let mode = match Path::new(&arg).file_name().and_then(|name| name.to_str()) {
        Some("intelephense") => "trust_intelephense",
        Some("phpactor") => "trust_phpactor",
        _ => return false,
    };
    live_semantic_mock::serve(mode);
    true
}

#[cfg(unix)]
pub(super) fn fallback() {
    let workspace = tempdir().expect("workspace");
    let bin = tempdir().expect("executable path");
    for name in ["intelephense", "phpactor"] {
        std::os::unix::fs::symlink(server(), bin.path().join(name)).expect("mock preset");
    }
    let repo = workspace.path();
    fs::write(repo.join("A.php"), "<?php function avisar() {}").expect("source");
    for explicit in [false, true] {
        let mut command = rename(repo, "json", "A.php", 15);
        command.env("PATH", bin.path());
        if explicit {
            command.args(["--server", "intelephense"]);
        }
        let result = command.assert().success();
        let report = parse(result.get_output());
        assert_eq!(report["unsupported"], explicit, "{report}");
        if !explicit {
            assert_eq!(report["server"], "phpactor", "{report}");
            assert!(report["preview"]["edits"][0].is_object(), "{report}");
        }
    }
    assert_warm_fallback(repo, bin.path());
    assert!(!repo.join("default_opened_document").exists());
    fs::remove_file(bin.path().join("phpactor")).expect("remove test executable");
    rename(repo, "compact", "A.php", 15)
        .env("PATH", bin.path())
        .assert()
        .success()
        .stdout(predicates::str::contains("--server phpactor"));
}

#[cfg(unix)]
fn assert_warm_fallback(repo: &Path, bin: &Path) {
    let mut command = rhumbly(repo);
    command.env("PATH", bin);
    let calls = [2, 3].map(|id| {
        (
            id,
            "semantic",
            json!({
                "operation":"rename", "path":"A.php", "byte_offset":15,
                "new_name":"notificar", "trust_lsp":true,
            }),
        )
    });
    let responses = super::super::mcp_session_with(command, &["--trust-lsp"], calls);
    for id in [2, 3] {
        let response = responses
            .iter()
            .find(|response| response["id"] == id)
            .expect("warm reply");
        assert_eq!(response["result"]["isError"], false, "{response}");
        let report: Value = serde_json::from_str(
            response["result"]["content"][0]["text"]
                .as_str()
                .expect("report text"),
        )
        .expect("warm report");
        assert_eq!(report["server"], "phpactor", "{report}");
        assert_eq!(report["preview"]["edits"][0]["line"], 1, "{report}");
        assert!(
            report["preview"]["edits"][0]
                .get("resulting_line")
                .is_none()
        );
    }
}
