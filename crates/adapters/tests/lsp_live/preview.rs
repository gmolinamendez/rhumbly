use super::*;

pub(super) fn rename_rejects_stale_document_versions() {
    let (_workspace, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("source path");
    let source = fs::read_to_string(root.join(path.as_str())).expect("source");
    let start = source.find("target() {}").expect("target offset");
    for name in ["on_disk.rs", "elsewhere.rs"] {
        fs::write(root.join("src").join(name), &source).expect("unopened file");
    }
    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("rename_version"),
        &root,
    )
    .expect("start mock language server");

    let result = client
        .rename_preview(&path, start, "renamed", 10)
        .expect("rename");
    let preview = result.preview.expect("workspace edit");
    // Rejected: another version of the open file, and a version of a file that nobody opened.
    assert_eq!(preview.rejected_targets, 2);
    let mut edited: Vec<_> = preview
        .edits
        .iter()
        .filter_map(|edit| edit.path.as_ref().map(RelativePath::as_str))
        .collect();
    edited.sort_unstable();
    assert_eq!(edited, ["src/lib.rs", "src/on_disk.rs"]);
    assert_eq!(preview.edits[0].new_text, "renamed");
    assert_eq!(
        preview.edits[0].byte_range,
        ByteRange::new(start as u64, (start + "target".len()) as u64).expect("expected byte range")
    );
    client.shutdown().expect("shutdown");
}

pub(super) fn rename_without_changes_is_rejected() {
    let (_workspace, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("source path");
    let source = fs::read_to_string(root.join(path.as_str())).expect("source");
    let start = source.find("target() {}").expect("target offset");
    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("rename_empty"),
        &root,
    )
    .expect("start mock language server");

    let result = client
        .rename_preview(&path, start, "renamed", 10)
        .expect("rename");
    assert!(result.rejected && !result.unsupported);
    assert!(result.preview.is_none());
    client.shutdown().expect("shutdown");
}

pub(super) fn rename_into_a_dependency_is_rejected() {
    let (_workspace, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("source path");
    let source = fs::read_to_string(root.join(path.as_str())).expect("source");
    let start = source.find("target() {}").expect("target offset");
    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("rename_dependency"),
        &root,
    )
    .expect("start mock language server");

    // The limit cuts the preview before the dependency, which must not hide it.
    let result = client
        .rename_preview(&path, start, "renamed", 1)
        .expect("rename");
    assert!(result.rejected && result.preview.is_none());
    let file = result.dependency_file.expect("file of the dependency");
    assert_eq!(file.as_str(), "node_modules/lib/api.rs");
    client.shutdown().expect("shutdown");
}

pub(super) fn m4_preview(case: &str) {
    let (_workspace, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("path");
    let source = fs::read_to_string(root.join(path.as_str())).expect("source");
    let mut client = LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust(case), &root)
        .expect("start mock");
    client.did_open(&path, &source).expect("open");
    let start = source.find("target() {}").expect("target offset");
    let value = match case {
        "quick_fix" => json!(
            client
                .quick_fix_preview(&path, start - 7, start + 10, 10)
                .expect("quick fix")
        ),
        "organize_imports" | "remove_unused_imports" | "organize_unsupported" => json!(
            client
                .organize_imports_preview(&path, 10)
                .expect("organize")
        ),
        "format" | "format_unsupported" => json!(client.format_preview(&path, 10).expect("format")),
        _ => unreachable!(),
    };
    if case.ends_with("unsupported") {
        assert_eq!(value["unsupported"], true);
    } else {
        let preview = if case == "format" {
            &value["preview"]
        } else {
            &value["actions"][0]["preview"]
        };
        assert_eq!(preview["edits"][0]["path"], path.as_str(), "{value}");
        assert_eq!(preview["edits"][0]["new_text"], "edited");
        assert!(preview["edits"][0]["file_hash"].is_string());
    }
    assert_eq!(
        fs::read_to_string(root.join(path.as_str())).expect("read"),
        source
    );
    client.shutdown().expect("shutdown");
}

pub(super) const CASES: &[&str] = &[
    "quick_fix",
    "organize_imports",
    "remove_unused_imports",
    "organize_unsupported",
    "format",
    "format_unsupported",
];

pub(super) fn mock_reply(case: &str, method: &str, params: &Value) -> Option<Value> {
    if !CASES.contains(&case) {
        return None;
    }
    let range = json!({"start":{"line":1,"character":7},"end":{"line":1,"character":13}});
    let edit = json!({"range":range,"newText":"edited"});
    let uri = &params["textDocument"]["uri"];
    Some(match method {
        "initialize" => json!({"capabilities": match case {
            "quick_fix" => json!({"codeActionProvider":{"resolveProvider":true}}),
            "organize_imports" => json!({"codeActionProvider":{"codeActionKinds":["source"]}}),
            "remove_unused_imports" => json!({"codeActionProvider":{"codeActionKinds":["source.organizeImports.ts","source.removeUnusedImports.ts"]}}),
            "organize_unsupported" => json!({"codeActionProvider":{"codeActionKinds":["quickfix"]}}),
            "format" => json!({"documentFormattingProvider":true}),
            _ => json!({}),
        }}),
        "textDocument/codeAction" if case == "quick_fix" => {
            assert_eq!(params["range"], range);
            assert_eq!(params["context"]["only"], json!(["quickfix"]));
            assert_eq!(
                params["context"]["diagnostics"][0]["data"],
                json!({"opaque":17})
            );
            json!([
                {"title":"Unrelated refactoring","kind":"refactor","data":"must not resolve"},
                {"title":"Fix target","kind":"quickfix","data":uri}
            ])
        }
        "codeAction/resolve" if case == "quick_fix" => {
            assert_eq!(params["title"], "Fix target");
            json!({"title":"Fix target","edit":{"changes":{(params["data"].as_str().expect("resolve data")):[edit]}}})
        }
        "textDocument/codeAction" if case == "organize_imports" => {
            assert_eq!(params["context"]["only"], json!(["source.organizeImports"]));
            assert_eq!(params["context"]["diagnostics"], json!([]));
            json!([{"title":"Organize","kind":"source.organizeImports","edit":{"changes":{(uri.as_str().expect("uri")):[edit]}}}])
        }
        "textDocument/codeAction" if case == "remove_unused_imports" => {
            assert_eq!(
                params["context"]["only"],
                json!(["source.organizeImports", "source.removeUnusedImports"])
            );
            json!([{"title":"Remove unused imports","kind":"source.removeUnusedImports.ts","edit":{"changes":{(uri.as_str().expect("uri")):[edit]}}}])
        }
        "textDocument/formatting" if case == "format" => {
            assert_eq!(params["options"]["insertSpaces"], true);
            json!([edit])
        }
        "shutdown" => Value::Null,
        _ => unreachable!("unexpected {method} in {case}"),
    })
}
