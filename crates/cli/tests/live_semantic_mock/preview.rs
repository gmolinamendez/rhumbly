use serde_json::{Value, json};
use std::fs;

pub fn result(mode: &str, method: &str, params: &Value) -> Option<Value> {
    let uri = &params["textDocument"]["uri"];
    let range = super::range();
    let edit = json!({"range": range, "newText": "renamed"});
    Some(match method {
        "initialize" if mode == "preview_unsupported" => json!({"capabilities": {}}),
        "initialize" if mode.starts_with("preview_unused_import") => json!({"capabilities": {
            "codeActionProvider": mode != "preview_unused_import_unsupported",
            "diagnosticProvider": {"interFileDependencies": false, "workspaceDiagnostics": false}
        }}),
        "textDocument/diagnostic" if mode.starts_with("preview_unused_import") => {
            let (line, start, end, code, tags) =
                if uri.as_str().is_some_and(|uri| uri.ends_with(".go")) {
                    (1, 7, 12, "UnusedImport", json!([]))
                } else if uri.as_str().is_some_and(|uri| uri.ends_with(".rs")) {
                    (0, 14, 19, "unused_imports", json!([]))
                } else {
                    (0, 7, 9, "F401", json!([1]))
                };
            json!({
                "kind": "full",
                "items": [{
                    "range": {
                        "start": {"line": line, "character": start},
                        "end": {"line": line, "character": end}
                    },
                    "message": "unused import",
                    "tags": tags,
                    "code": code
                }]
            })
        }
        "textDocument/codeAction" if mode.starts_with("preview_unused_import") => json!([]),
        "initialize" if mode == "preview_resolve" => json!({"capabilities": {
            "codeActionProvider": {"resolveProvider": true},
            "diagnosticProvider": {"interFileDependencies": false, "workspaceDiagnostics": false}
        }}),
        "initialize" => json!({"capabilities": {
            "renameProvider": {"prepareProvider": true}, "codeActionProvider": true
        }}),
        "textDocument/prepareRename" if mode == "preview_prepare_rejected" => Value::Null,
        "textDocument/prepareRename" => range,
        "textDocument/rename" => {
            assert_ne!(mode, "preview_prepare_rejected");
            assert_ne!(mode, "preview_unsupported");
            assert_eq!(params["position"], json!({"line":0,"character":2}));
            assert_eq!(params["newName"], "renamed");
            rename_edit(mode, uri, &edit)
        }
        "textDocument/diagnostic" if mode == "preview_resolve" => json!({
            "kind": "full",
            "items": [
                {"range": range, "message": "selected diagnostic", "data": {"id": 7}},
                {"range": {
                    "start": {"line": 1, "character": 0},
                    "end": {"line": 1, "character": 3}
                }, "message": "outside selected range"}
            ]
        }),
        "textDocument/codeAction" if mode == "preview_resolve" => {
            assert_eq!(
                params["range"],
                json!({
                    "start":{"line":0,"character":2},"end":{"line":0,"character":8}
                })
            );
            assert_eq!(
                params["context"]["diagnostics"],
                json!([
                    {"range": range, "message": "selected diagnostic", "data": {"id": 7}}
                ])
            );
            json!([{"title": "Resolve this fix", "kind": "quickfix", "data": {"uri": uri}}])
        }
        "codeAction/resolve" if mode == "preview_resolve" => {
            assert_eq!(params["title"], "Resolve this fix");
            let uri = params["data"]["uri"]
                .as_str()
                .expect("file URI from action data");
            json!({"title": "Resolve this fix",
                "edit": {"changes": {uri: [edit]}},
                "command": {"title":"Run command","command":"mock.resolved"}
            })
        }
        "textDocument/codeAction" => {
            assert_ne!(mode, "preview_unsupported");
            json!([
                {"title": "Run command", "command": "mock.run"},
                {"title": "Preview fix", "kind": "quickfix",
                    "edit": {"changes": {uri.as_str().expect("file URI"): [edit]}},
                    "command": {"title":"Run command","command":"mock.run"}}
            ])
        }
        "workspace/executeCommand" => {
            fs::write("command_executed", "").expect("record command execution");
            Value::Null
        }
        _ => return None,
    })
}

fn rename_edit(mode: &str, uri: &Value, edit: &Value) -> Value {
    let document = json!({"textDocument": {"uri":uri,"version":null}, "edits":[edit]});
    let uri = uri.as_str().expect("file URI");
    match mode {
        "preview_document_changes" => json!({"documentChanges": [document]}),
        "preview_resource" => json!({"documentChanges": [
            document,
            {"kind": "create", "uri": format!("{uri}.created")},
            {"kind": "rename", "oldUri": uri, "newUri": format!("{uri}.renamed")},
            {"kind": "delete", "uri": uri}
        ]}),
        "preview_oversized_edit" => json!({"changes": {uri: [
            edit,
            {"range": super::range(), "newText": "x".repeat(32 * 1024)}
        ]}}),
        "preview_bad_edits" => {
            let targets: Vec<String> = serde_json::from_str(
                &fs::read_to_string("invalid_targets.json").expect("read target fixture"),
            )
            .expect("invalid target URIs");
            let mut changes = serde_json::Map::new();
            for target in targets {
                changes.insert(target, json!([edit]));
            }
            changes.insert(
                uri.into(),
                json!([
                    edit,
                    {"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":2}},
                     "newText":"invalid"}
                ]),
            );
            json!({"changes": changes})
        }
        _ => json!({"changes": {uri: [edit]}}),
    }
}
