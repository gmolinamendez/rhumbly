use super::*;

pub(super) fn run_mock_lsp(mode: &str) {
    if super::m3::run_server(mode)
        || super::server_health::run_server(mode)
        || super::php_indexing::run_server(mode)
    {
        return;
    }
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let limits = LspLimits::default();
    let mut root_path: Option<std::path::PathBuf> = None;
    let mut content_modified_sent = false;

    while let Ok(Some(msg)) = read_frame(&mut reader, &limits) {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned();

        if preview::CASES.contains(&mode) {
            if let Some(req_id) = id {
                let result = preview::mock_reply(mode, method, &msg["params"]).expect("mock reply");
                write_frame(
                    &mut writer,
                    &json!({"jsonrpc":"2.0","id":req_id,"result":result}),
                    &limits,
                )
                .expect("preview reply");
            } else if method == "textDocument/didOpen" && mode == "quick_fix" {
                thread::sleep(Duration::from_millis(160));
                let diagnostic = json!({
                    "range":{"start":{"line":1,"character":7},"end":{"line":1,"character":13}},
                    "message":"Needs fix","data":{"opaque":17}
                });
                write_frame(&mut writer, &json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics",
                    "params":{"uri":msg["params"]["textDocument"]["uri"],"version":1,"diagnostics":[diagnostic]}}), &limits)
                    .expect("diagnostic");
            } else if method == "exit" {
                break;
            }
            continue;
        }

        match method {
            "initialize" => {
                assert!(
                    env::var_os("CARGO_MANIFEST_DIR").is_none(),
                    "non-allowlisted env var leaked into child"
                );
                assert!(env::var_os("PATH").is_some(), "allowlisted PATH missing");
                if let Some(params) = msg.get("params") {
                    if mode == "check_init" {
                        let folders = params["workspaceFolders"]
                            .as_array()
                            .expect("workspaceFolders");
                        assert_eq!(folders.len(), 1);
                        assert_eq!(folders[0]["uri"], params["rootUri"]);
                        assert!(folders[0]["name"].as_str().is_some_and(|n| !n.is_empty()));
                        assert_eq!(params["capabilities"]["window"]["workDoneProgress"], true);
                        assert_eq!(
                            params["capabilities"]["workspace"]["workspaceFolders"],
                            true
                        );
                        assert_eq!(params["capabilities"]["workspace"]["configuration"], true);
                        assert_eq!(
                            params["capabilities"]["textDocument"]["synchronization"]["didSave"],
                            false
                        );
                        assert!(params["capabilities"]["workspace"]["symbol"].is_object());
                        assert!(params["capabilities"]["workspace"]["diagnostic"].is_object());
                        assert!(
                            params["capabilities"]["textDocument"]["callHierarchy"].is_object()
                        );
                        assert!(
                            params["capabilities"]["textDocument"]["typeHierarchy"].is_object()
                        );
                    }
                    if let Some(uri) = params.get("rootUri").and_then(Value::as_str)
                        && let Some(stripped) =
                            uri.strip_prefix(if cfg!(windows) { "file:///" } else { "file://" })
                    {
                        root_path = Some(std::path::PathBuf::from(stripped));
                    }
                }
                if mode == "phpactor_options" {
                    assert_eq!(
                        msg["params"]["initializationOptions"],
                        json!({
                            "composer.enable": false,
                            "language_server.diagnostic_outsource": false,
                            "language_server.code_action_outsource": false,
                            "language_server_configuration.auto_config": false,
                        }),
                        "repository options must not reach Phpactor"
                    );
                }
                if mode == "init_content_modified" {
                    assert!(!content_modified_sent, "initialize was sent twice");
                    content_modified_sent = true;
                    if let Some(req_id) = id {
                        let resp = json!({"jsonrpc": "2.0", "id": req_id, "error": {"code": -32801, "message": "content modified"}});
                        let _ = write_frame(&mut writer, &resp, &limits);
                    }
                    continue;
                }
                if let Some(req_id) = id {
                    let capabilities = if mode == "ws_diag_no_capability" {
                        json!({"hoverProvider": true})
                    } else if matches!(
                        mode,
                        "rename_version" | "rename_empty" | "rename_dependency"
                    ) {
                        json!({"renameProvider": true})
                    } else {
                        json!({
                            "callHierarchyProvider": true,
                            "typeHierarchyProvider": true,
                            "diagnosticProvider": {"workspaceDiagnostics": true}
                        })
                    };
                    let resp = json!({"jsonrpc": "2.0", "id": req_id, "result": {"capabilities": capabilities}});
                    let _ = write_frame(&mut writer, &resp, &limits);
                }
                if mode == "block_stdin" {
                    // Consume the `initialized` notification? No — stop reading stdin completely
                    // so a large didOpen frame fills the kernel pipe buffer and stalls writes.
                    thread::sleep(Duration::from_secs(5));
                    break;
                }
            }
            "textDocument/rename" if mode == "rename_empty" => {
                write_frame(
                    &mut writer,
                    &json!({"jsonrpc":"2.0", "id":id, "result":{"documentChanges":[]}}),
                    &limits,
                )
                .expect("empty rename response");
            }
            "textDocument/rename" if mode == "rename_dependency" => {
                let uri = &msg["params"]["textDocument"]["uri"];
                let library = uri
                    .as_str()
                    .expect("uri")
                    .replace("src/lib.rs", "node_modules/lib/api.rs");
                let edit = json!({
                    "range":{"start":{"line":1,"character":7},"end":{"line":1,"character":13}},
                    "newText":msg["params"]["newName"]
                });
                write_frame(
                    &mut writer,
                    &json!({"jsonrpc":"2.0", "id":id, "result":{"documentChanges":[
                        {"textDocument":{"uri":uri,"version":null},"edits":[edit]},
                        {"textDocument":{"uri":library,"version":null},"edits":[edit]}
                    ]}}),
                    &limits,
                )
                .expect("rename into a dependency");
            }
            "textDocument/rename" if mode == "rename_version" => {
                let uri = &msg["params"]["textDocument"]["uri"];
                let sibling = |name: &str| uri.as_str().expect("uri").replace("lib.rs", name);
                let edit = json!({
                    "range":{"start":{"line":1,"character":7},"end":{"line":1,"character":13}},
                    "newText":msg["params"]["newName"]
                });
                write_frame(
                    &mut writer,
                    &json!({
                        "jsonrpc":"2.0", "id":id,
                        "result":{"documentChanges":[
                            {"textDocument":{"uri":uri,"version":999},"edits":[edit]},
                            {"textDocument":{"uri":uri,"version":null},"edits":[edit]},
                            {"textDocument":{"uri":sibling("on_disk.rs"),"version":0},"edits":[edit]},
                            {"textDocument":{"uri":sibling("elsewhere.rs"),"version":3},"edits":[edit]}
                        ]}
                    }),
                    &limits,
                )
                .expect("rename workspace edit response");
            }
            "textDocument/definition" => {
                if mode == "content_modified_always"
                    || (mode == "content_modified_once" && !content_modified_sent)
                {
                    if mode == "content_modified_always" {
                        thread::sleep(Duration::from_millis(1200));
                    }
                    content_modified_sent = true;
                    if let Some(req_id) = id {
                        let resp = json!({"jsonrpc": "2.0", "id": req_id, "error": {"code": -32801, "message": "content modified"}});
                        let _ = write_frame(&mut writer, &resp, &limits);
                    }
                    continue;
                }
                if mode == "stall" {
                    thread::sleep(Duration::from_secs(5));
                    continue;
                }
                if mode == "flood" {
                    for i in 0..10 {
                        let note = json!({"jsonrpc": "2.0", "method": "custom/flood", "params": {"message": i}});
                        let _ = write_frame(&mut writer, &note, &limits);
                    }
                    continue;
                }
                if mode == "progress_chatter" {
                    for i in 0..350 {
                        let note = json!({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "idx", "value": i}});
                        let _ = write_frame(&mut writer, &note, &limits);
                    }
                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "method": "window/showMessage", "params": {"type": 3, "message": "ready"}}),
                        &limits,
                    );
                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "id": 901, "method": "workspace/configuration", "params": {"items": [{"section": "rust"}, {"section": "go"}]}}),
                        &limits,
                    );
                    let cfg_reply = read_frame(&mut reader, &limits)
                        .expect("read config reply")
                        .expect("config reply");
                    assert_eq!(cfg_reply["id"], json!(901));
                    assert_eq!(cfg_reply["result"], json!([null, null]));

                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "id": 902, "method": "client/registerCapability", "params": {"registrations": []}}),
                        &limits,
                    );
                    let reg_reply = read_frame(&mut reader, &limits)
                        .expect("read reg reply")
                        .expect("reg reply");
                    assert_eq!(reg_reply["id"], json!(902));
                    assert_eq!(reg_reply["result"], json!(null));

                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "id": 903, "method": "workspace/workspaceFolders"}),
                        &limits,
                    );
                    let wf_reply = read_frame(&mut reader, &limits)
                        .expect("read wf reply")
                        .expect("wf reply");
                    assert_eq!(wf_reply["id"], json!(903));
                    assert_eq!(wf_reply["result"].as_array().map(Vec::len), Some(1));

                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "id": 904, "method": "workspace/applyEdit", "params": {"edit": {"changes": {}}}}),
                        &limits,
                    );
                    let apply_reply = read_frame(&mut reader, &limits)
                        .expect("read applyEdit reply")
                        .expect("applyEdit reply");
                    assert_eq!(apply_reply["id"], json!(904));
                    assert_eq!(apply_reply["result"]["applied"], json!(false));
                }
                if let (Some(req_id), Some(root)) = (id, root_path.as_deref()) {
                    let result = mock_definition(root, &msg["params"]);
                    let resp = json!({"jsonrpc": "2.0", "id": req_id, "result": result});
                    let _ = write_frame(&mut writer, &resp, &limits);
                }
            }
            "textDocument/references" => {
                if let (Some(req_id), Some(root)) = (id, root_path.as_deref()) {
                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "method": "window/logMessage", "params": {}}),
                        &limits,
                    );
                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "id": 900, "method": "window/workDoneProgress/create", "params": {"token": "1"}}),
                        &limits,
                    );
                    let reply = read_frame(&mut reader, &limits)
                        .expect("read reply")
                        .expect("reply payload");
                    assert_eq!(reply["id"], json!(900));
                    assert_eq!(reply["result"], json!(null));

                    let _ = write_frame(
                        &mut writer,
                        &json!({"jsonrpc": "2.0", "id": 901, "method": "custom/unsupported", "params": {}}),
                        &limits,
                    );
                    let err_reply = read_frame(&mut reader, &limits)
                        .expect("read err reply")
                        .expect("err reply payload");
                    assert_eq!(err_reply["id"], json!(901));
                    assert_eq!(err_reply["error"]["code"], json!(-32601));

                    let lib_uri = file_uri(root, "src/lib.rs");
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": [
                            {"uri": lib_uri, "range": {"start": {"line": 2, "character": 27}, "end": {"line": 2, "character": 33}}},
                            {"uri": lib_uri, "range": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 13}}}
                        ]
                    });
                    let _ = write_frame(&mut writer, &resp, &limits);
                }
            }
            "textDocument/implementation" => {
                if let (Some(req_id), Some(root)) = (id, root_path.as_deref()) {
                    let impl_uri = file_uri(root, "src/impls.rs");
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {"uri": impl_uri, "range": {"start": {"line": 0, "character": 11}, "end": {"line": 0, "character": 15}}}
                    });
                    let _ = write_frame(&mut writer, &resp, &limits);
                }
            }
            "textDocument/typeDefinition"
            | "textDocument/hover"
            | "textDocument/documentSymbol"
            | "textDocument/diagnostic" => {
                if let (Some(req_id), Some(root)) = (id, root_path.as_deref()) {
                    if matches!(method, "textDocument/typeDefinition" | "textDocument/hover") {
                        assert_eq!(
                            msg["params"]["position"],
                            json!({"line": 2, "character": 27})
                        );
                    }
                    for reply in semantic::mock_response(mode, method, req_id, root) {
                        write_frame(&mut writer, &reply, &limits).expect("semantic response");
                    }
                }
            }
            "textDocument/prepareCallHierarchy"
            | "callHierarchy/incomingCalls"
            | "callHierarchy/outgoingCalls"
            | "textDocument/prepareTypeHierarchy"
            | "typeHierarchy/supertypes"
            | "typeHierarchy/subtypes"
            | "workspace/symbol"
            | "workspace/diagnostic" => {
                if let (Some(req_id), Some(root)) = (id, root_path.as_deref()) {
                    let reply = ide_ops::mock_response(mode, method, req_id, root, &msg["params"]);
                    write_frame(&mut writer, &reply, &limits).expect("ide_ops response");
                }
            }
            "shutdown" => {
                if let Some(req_id) = id {
                    let resp = json!({"jsonrpc": "2.0", "id": req_id, "result": null});
                    let _ = write_frame(&mut writer, &resp, &limits);
                }
            }
            "textDocument/didOpen" | "textDocument/didChange" => {
                if mode == "sync_record"
                    && let Some(root) = root_path.as_deref()
                {
                    let version = msg["params"]["textDocument"]["version"]
                        .as_i64()
                        .unwrap_or(0);
                    let entry = format!("{method}:{version}\n");
                    let log_path = root.join("sync.log");
                    let prev = fs::read_to_string(&log_path).unwrap_or_default();
                    fs::write(&log_path, format!("{prev}{entry}")).expect("write sync log");
                }
            }
            "textDocument/didClose" => {
                if mode == "sync_record"
                    && let Some(root) = root_path.as_deref()
                {
                    let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap_or("");
                    let entry = format!("{method}:{uri}\n");
                    let log_path = root.join("sync.log");
                    let prev = fs::read_to_string(&log_path).unwrap_or_default();
                    fs::write(&log_path, format!("{prev}{entry}")).expect("write sync log");
                }
            }
            "exit" => {
                if mode == "slow_exit" {
                    // Acknowledged shutdown, then keeps running (e.g. waiting on a build).
                    thread::sleep(Duration::from_secs(5));
                }
                break;
            }
            _ => {}
        }
    }
}

/// A regular file outside the workspace. Windows has no `/etc/passwd`.
fn system_file_uri(root: &Path) -> String {
    if cfg!(windows) {
        file_uri(root.parent().expect("parent"), "outside.rs")
    } else {
        "file:///etc/passwd".to_owned()
    }
}

fn mock_definition(root: &Path, params: &Value) -> Value {
    let line = params["position"]["line"].as_u64().unwrap_or(0);
    let lib_uri = file_uri(root, "src/lib.rs");
    let impl_uri = file_uri(root, "src/impls.rs");
    match line {
        2 if params["position"]["character"].as_u64() == Some(27) => json!({
            "uri": lib_uri,
            "range": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 13}}
        }),
        2 => json!([
            {
                "targetUri": lib_uri,
                "targetRange": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 13}},
                "targetSelectionRange": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 13}}
            },
            {
                "targetUri": impl_uri,
                "targetRange": {"start": {"line": 0, "character": 11}, "end": {"line": 0, "character": 15}},
                "targetSelectionRange": {"start": {"line": 0, "character": 11}, "end": {"line": 0, "character": 15}}
            }
        ]),
        3 => {
            let escape_uri = file_uri(root, "src/escape.rs");
            json!([
                {"uri": lib_uri, "range": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 13}}},
                {"uri": system_file_uri(root), "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}},
                {"uri": escape_uri, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}}
            ])
        }
        _ => Value::Null,
    }
}
