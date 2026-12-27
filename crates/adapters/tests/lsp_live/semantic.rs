use super::*;
use rhumbly_adapters::lsp_live::{LspDiagnosticOrigin, LspDiagnosticSeverity};

pub(super) fn navigation_and_symbols() {
    let (_outer, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("relative path");
    let source = fs::read_to_string(root.join("src/lib.rs")).expect("source");
    let offset = source.find("target();").expect("call");
    let mut client =
        LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
            .expect("server");
    client.did_open(&path, &source).expect("open");

    let target = client
        .type_definition(&path, offset)
        .expect("type definition");
    assert_eq!(target.certainty, Certainty::VerifiedStatic);
    assert_eq!(target.locations.len(), 1);
    assert_eq!(target.locations[0].path, Some(path.clone()));
    assert_eq!(target.locations[0].certainty, Certainty::VerifiedStatic);
    assert_file_hash(&source, &target.locations[0].file_hash);
    assert_eq!(target.locations[0].byte_range, expected_range(&source));

    let hover = client
        .hover(&path, offset)
        .expect("hover")
        .hover
        .expect("hover text");
    assert_eq!(hover.text, "fn target()");
    assert_eq!(hover.byte_range, Some(expected_range(&source)));
    assert_eq!(hover.certainty, Certainty::VerifiedStatic);
    assert_eq!(hover.extractor, LIVE_LSP_EXTRACTOR);
    assert_file_hash(&source, &hover.file_hash);

    let symbols = client.document_symbols(&path).expect("document symbols");
    assert_eq!(symbols.symbols.len(), 1);
    let symbol = &symbols.symbols[0];
    assert_eq!(symbol.name, "caller");
    assert_eq!(symbol.location.byte_range, expected_range(&source));
    assert_eq!(symbol.location.path, Some(path.clone()));
    assert_eq!(symbol.location.certainty, Certainty::VerifiedStatic);
    assert_file_hash(&source, &symbol.location.file_hash);
    assert_eq!(symbol.children.len(), 1);
    assert_eq!(symbol.children[0].name, "target");
    client.shutdown().expect("shutdown");
}

pub(super) fn flat_symbols_stay_in_workspace() {
    let (_outer, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("relative path");
    let source = fs::read_to_string(root.join("src/lib.rs")).expect("source");
    let mut client = LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("flat"), &root)
        .expect("server");
    client.did_open(&path, &source).expect("open");
    let symbols = client.document_symbols(&path).expect("flat symbols");
    assert_eq!(symbols.symbols.len(), 1);
    assert_eq!(symbols.symbols[0].name, "target");
    assert_eq!(symbols.symbols[0].location.path, Some(path));
    client.shutdown().expect("shutdown");
}

pub(super) fn diagnostics() {
    let (_outer, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("relative path");
    let source = fs::read_to_string(root.join("src/lib.rs")).expect("source");
    for mode in ["pull", "push_before", "push_after", "push_initially_empty"] {
        let mut client =
            LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust(mode), &root)
                .expect("server");
        client.did_open(&path, &source).expect("open");
        let result = client.diagnostics(&path).expect("diagnostics");
        let origin = if mode == "pull" {
            LspDiagnosticOrigin::Pull
        } else {
            LspDiagnosticOrigin::Push
        };
        assert_eq!(result.source, Some(origin), "{mode}");
        assert_eq!(result.diagnostics.len(), 1, "{mode}");
        let diagnostic = &result.diagnostics[0];
        assert_eq!(diagnostic.location.path, Some(path.clone()));
        assert_eq!(diagnostic.location.byte_range, expected_range(&source));
        assert_eq!(
            (diagnostic.location.line, diagnostic.location.column),
            (3, 27)
        );
        assert_eq!(diagnostic.severity, LspDiagnosticSeverity::Warning);
        assert_eq!(diagnostic.code.as_deref(), Some("42"));
        assert_eq!(diagnostic.source.as_deref(), Some("mock"));
        assert_eq!(diagnostic.message, "call needs review");
        assert_eq!(diagnostic.location.certainty, Certainty::VerifiedStatic);
        assert_eq!(diagnostic.location.extractor, LIVE_LSP_EXTRACTOR);
        assert_file_hash(&source, &diagnostic.location.file_hash);
        if mode == "push_after" {
            let cached = client.diagnostics(&path).expect("cached push diagnostics");
            assert_eq!(cached.source, Some(LspDiagnosticOrigin::Push));
            assert_eq!(cached.diagnostics.len(), 1);
        }
        client.shutdown().expect("shutdown");
    }
}

pub(super) fn empty_pull_takes_precedence_over_published_diagnostics() {
    let (_outer, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("relative path");
    let source = fs::read_to_string(root.join("src/lib.rs")).expect("source");
    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("empty_pull"),
        &root,
    )
    .expect("server");
    client.did_open(&path, &source).expect("open");
    let result = client.diagnostics(&path).expect("diagnostics");
    assert_eq!(result.source, Some(LspDiagnosticOrigin::Pull));
    assert!(result.diagnostics.is_empty());
    client.shutdown().expect("shutdown");
}

pub(super) fn unsolicited_responses_exhaust_push_wait_budget() {
    let (_outer, root, _) = setup_workspace();
    let path = RelativePath::new("src/lib.rs").expect("relative path");
    let source = fs::read_to_string(root.join("src/lib.rs")).expect("source");
    let mut config = LspClientConfig::new("rust");
    config.limits.max_notifications_skipped = 1;
    let mut client =
        LiveLspClient::spawn(config, &mock_trust("push_response_flood"), &root).expect("server");
    let pid = client.child_id().expect("pid");
    client.did_open(&path, &source).expect("open");
    let error = client
        .diagnostics(&path)
        .expect_err("unsolicited responses must exhaust the wait budget");
    assert!(
        matches!(error, LspLiveError::TooManyNotifications { limit: 1 }),
        "{error}"
    );
    assert_pid_reaped(pid);
}

fn assert_file_hash(source: &str, hash: &impl ToString) {
    assert_eq!(
        hash.to_string(),
        blake3::hash(source.as_bytes()).to_string()
    );
}

fn expected_range(source: &str) -> ByteRange {
    let start = source.find("target();").expect("call offset") as u64;
    ByteRange::new(start, start + 6).expect("range")
}

pub(super) fn mock_response(mode: &str, method: &str, id: Value, root: &Path) -> Vec<Value> {
    let uri = file_uri(root, "src/lib.rs");
    let range = json!({
        "start": {"line": 2, "character": 27},
        "end": {"line": 2, "character": 33}
    });
    let result = match method {
        "textDocument/typeDefinition" => json!({"uri":uri,"range":range}),
        "textDocument/hover" => {
            json!({"contents":{"kind":"markdown","value":"  fn target()\r\n"},"range":range})
        }
        "textDocument/documentSymbol" if mode == "flat" => json!([
            {"name":"target","kind":12,"location":{"uri":uri,"range":range}},
            {"name":"external","kind":12,"location":{"uri":"file:///outside.rs","range":range}}
        ]),
        "textDocument/documentSymbol" if mode == "truncate" => json!([
            {"name":"sym_a","kind":12,"range":range,"selectionRange":range},
            {"name":"sym_b","kind":12,"range":range,"selectionRange":range},
            {"name":"sym_c","kind":12,"range":range,"selectionRange":range}
        ]),
        "textDocument/documentSymbol" => json!([{
            "name":"caller","kind":12,"range":range,"selectionRange":range,
            "children":[{"name":"target","kind":12,"range":range,"selectionRange":range}]
        }]),
        "textDocument/diagnostic" => return diagnostic_response(mode, id, uri, range),
        _ => unreachable!("unknown mock method"),
    };
    vec![json!({"jsonrpc":"2.0","id":id,"result":result})]
}

fn diagnostic_response(mode: &str, id: Value, uri: String, range: Value) -> Vec<Value> {
    let items = json!([{
        "range":range,"message":"call needs review","severity":2,"code":42,"source":"mock"
    }]);
    if mode == "pull" {
        return vec![json!({
            "jsonrpc":"2.0","id":id,"result":{"kind":"full","items":items}
        })];
    }
    if mode == "truncate" {
        let many = json!([
            {"range":range,"message":"diag 1","severity":2,"code":1,"source":"mock"},
            {"range":range,"message":"diag 2","severity":2,"code":2,"source":"mock"},
            {"range":range,"message":"diag 3","severity":2,"code":3,"source":"mock"}
        ]);
        return vec![json!({
            "jsonrpc":"2.0","id":id,"result":{"kind":"full","items":many}
        })];
    }
    let outside = json!({
        "jsonrpc":"2.0","method":"textDocument/publishDiagnostics",
        "params":{"uri":"file:///outside.rs","diagnostics":[]}
    });
    let publish = json!({
        "jsonrpc":"2.0","method":"textDocument/publishDiagnostics",
        "params":{"uri":uri,"version":1,"diagnostics":items}
    });
    let response = if mode == "empty_pull" {
        json!({"jsonrpc":"2.0","id":id,"result":{"kind":"full","items":[]}})
    } else {
        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unsupported"}})
    };
    if mode == "push_initially_empty" {
        let mut empty = publish.clone();
        empty["params"]["diagnostics"] = json!([]);
        vec![empty, response, publish]
    } else if mode == "push_after" && response["id"] == 3 {
        vec![response]
    } else if mode == "push_response_flood" {
        let unsolicited = json!({"jsonrpc":"2.0","id":0,"result":null});
        vec![response, unsolicited.clone(), unsolicited]
    } else if matches!(mode, "push_before" | "empty_pull") {
        vec![outside, publish, response]
    } else {
        vec![response, outside, publish]
    }
}
