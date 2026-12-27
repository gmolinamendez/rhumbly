//! MCP argument checks for trace ingestion and Git status.

use super::*;

#[test]
fn trace_ingest_requires_an_existing_repository_scoped_file() {
    let repo = tempfile::tempdir().expect("repository");
    let trace = repo.path().join("trace.json");
    std::fs::write(&trace, "{}").expect("trace file");
    let tool = tools::find("traces_ingest").expect("trace ingestion tool");
    let arguments = json!({"file": "trace.json"});
    let invocation = tool
        .argv(repo.path(), arguments.as_object().expect("object"))
        .unwrap_or_else(|_| panic!("repository trace path must be accepted"));
    assert_eq!(
        invocation.last().expect("file argument"),
        &trace
            .canonicalize()
            .expect("canonical trace")
            .into_os_string()
    );
    for file in ["../outside.json", "/etc/passwd", "missing.json"] {
        let arguments = json!({"file": file});
        assert_eq!(
            tool.argv(repo.path(), arguments.as_object().expect("object"))
                .map_err(|error| error.code),
            Err(-32602)
        );
    }

    let status = argv("status_git", &json!({})).expect("Git status tool");
    assert_eq!(
        status,
        [
            "rhumbly",
            "--format",
            "json",
            "--repo=/repo",
            "status",
            "--git"
        ]
    );
}
