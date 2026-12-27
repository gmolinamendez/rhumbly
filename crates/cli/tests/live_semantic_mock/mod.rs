use rhumbly_adapters::lsp_live::{
    LspLimits,
    transport::{read_frame, write_frame},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufReader, BufWriter, Write},
};

mod laravel;
mod preview;
mod trust;

pub fn serve(mode: &str) {
    if mode == "trust_runtime" {
        eprintln!("You must install or update .NET to run this application.");
        eprintln!("private server log");
        return;
    }
    if mode == "marker" {
        fs::write("started", "").expect("record process launch");
    }
    let mut reader = BufReader::new(io::stdin().lock());
    let mut writer = BufWriter::new(io::stdout().lock());
    let limits = LspLimits::default();
    let mut root_uri: Option<String> = None;
    let mut diagnostic_count = 0;
    while let Some(message) = read_frame(&mut reader, &limits).expect("read mock LSP request") {
        if mode.starts_with("mcp_warm") && message["id"] == "mock-configuration" {
            fs::write("configuration.json", message["result"].to_string())
                .expect("record workspace configuration response");
            continue;
        }
        let method = message["method"].as_str().expect("LSP method");
        if mode == "trust_intelephense" && method == "textDocument/didOpen" {
            fs::write("default_opened_document", "").expect("record default server document open");
        }
        if mode.starts_with("mcp_warm")
            && matches!(
                method,
                "initialize"
                    | "workspace/didChangeConfiguration"
                    | "textDocument/documentSymbol"
                    | "textDocument/diagnostic"
                    | "shutdown"
                    | "exit"
            )
        {
            let mut log = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("lsp_events")
                .expect("open LSP event log");
            writeln!(log, "{} {method}", std::process::id()).expect("record LSP event");
        }
        if mode.starts_with("mcp_warm") && method == "textDocument/documentSymbol" {
            let request = json!({
                "jsonrpc": "2.0",
                "id": "mock-configuration",
                "method": "workspace/configuration",
                "params": {"items": [
                    {"section": "rust-analyzer.check"},
                    {"section": "unknown"},
                    {}
                ]}
            });
            write_frame(&mut writer, &request, &limits).expect("request workspace configuration");
        }
        if mode == "mcp_warm_reload" && method == "workspace/didChangeConfiguration" {
            fs::write(
                "reloaded_settings.json",
                message["params"]["settings"].to_string(),
            )
            .expect("record configuration change");
        }
        if mode == "mcp_warm_reload" && method == "textDocument/diagnostic" {
            diagnostic_count += 1;
            let config = match diagnostic_count {
                1 => "[lsp.settings.rust.rust-analyzer.check]\ncommand = \"check\"\n",
                2 => "[invalid",
                _ => unreachable!("unexpected diagnostic call"),
            };
            fs::write(".rhumbly/config.toml", config).expect("change workspace config");
        }
        if method == "exit" {
            break;
        }
        let Some(id) = message.get("id") else {
            continue;
        };
        if method == "initialize" {
            root_uri = message["params"]["rootUri"].as_str().map(str::to_owned);
        }
        if mode == "daemon_count" && method == "initialize" {
            let count = fs::read_to_string("daemon_init_count")
                .ok()
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0)
                + 1;
            fs::write("daemon_init_count", count.to_string()).expect("record init count");
        }
        let params = &message["params"];
        let uri = &params["textDocument"]["uri"];
        if (method == "workspace/diagnostic" && mode == "ws_unsupported")
            || (method == "textDocument/hover" && mode == "m3_unsupported")
        {
            let err = json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}});
            write_frame(&mut writer, &err, &limits).expect("respond to LSP request");
            continue;
        }
        let result = result(mode, method, params, root_uri.as_deref());
        let response = if method == "textDocument/diagnostic" && mode == "push" {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}})
        } else {
            json!({"jsonrpc":"2.0","id":id,"result":result})
        };
        write_frame(&mut writer, &response, &limits).expect("respond to LSP request");
        if method == "textDocument/diagnostic" && mode == "push" {
            let notification = json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics",
                "params":{"uri":uri,"diagnostics":diagnostics()}});
            write_frame(&mut writer, &notification, &limits).expect("publish diagnostics");
        }
    }
}

fn range() -> Value {
    json!({"start":{"line":0,"character":2},"end":{"line":0,"character":8}})
}

fn diagnostics() -> Value {
    json!([
        {"range":range(),"severity":1,"message":"mock error"},
        {"range":range(),"severity":2,"message":"mock warning","code":"W001"}
    ])
}

fn result(mode: &str, method: &str, params: &Value, root_uri: Option<&str>) -> Value {
    if mode.starts_with("trust_") {
        return trust::result(mode, method, params);
    }
    if mode.starts_with("laravel_") {
        return laravel::result(mode, method, params);
    }
    if mode.starts_with("preview")
        && let Some(response) = preview::result(mode, method, params)
    {
        return response;
    }
    let lib_uri = root_uri
        .map(|root| format!("{root}/lib.rs"))
        .unwrap_or_else(|| {
            params["textDocument"]["uri"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        });
    let target = || json!({"uri":lib_uri,"range":range()});
    if matches!(
        method,
        "textDocument/definition"
            | "textDocument/references"
            | "textDocument/implementation"
            | "textDocument/typeDefinition"
            | "textDocument/hover"
    ) {
        let expected_char = if mode == "symbol_hover" { 7 } else { 2 };
        assert_eq!(
            params["position"],
            json!({"line": 0, "character": expected_char})
        );
    }
    match method {
        "initialize" => json!({"capabilities":{
            "callHierarchyProvider":true,
            "typeHierarchyProvider":true,
            "diagnosticProvider":{"interFileDependencies":false,"workspaceDiagnostics":true}
        }}),
        "textDocument/definition"
        | "textDocument/implementation"
        | "textDocument/typeDefinition" => target(),
        "textDocument/references" => {
            assert_eq!(params["context"]["includeDeclaration"], true);
            json!([target()])
        }
        "textDocument/hover" => {
            json!({"contents":{"kind":"plaintext","value":"type Needle"},"range":range()})
        }
        "textDocument/documentSymbol" => {
            json!([{"name":"Needle","kind":5,"range":range(),"selectionRange":range()}])
        }
        "textDocument/diagnostic" => json!({"kind":"full","items":diagnostics()}),
        "textDocument/prepareCallHierarchy" => json!([{
            "name": "needle",
            "kind": 12,
            "uri": lib_uri,
            "range": range(),
            "selectionRange": range()
        }]),
        "callHierarchy/incomingCalls" => json!([{
            "from": {
                "name": "caller",
                "kind": 12,
                "uri": lib_uri,
                "range": range(),
                "selectionRange": range()
            },
            "fromRanges": [range()]
        }]),
        "callHierarchy/outgoingCalls" => json!([]),
        "textDocument/prepareTypeHierarchy" => json!([{
            "name": "Needle",
            "kind": 23,
            "uri": lib_uri,
            "range": range(),
            "selectionRange": range()
        }]),
        "typeHierarchy/supertypes" => json!([{
            "name": "Base",
            "kind": 11,
            "uri": lib_uri,
            "range": range(),
            "selectionRange": range()
        }]),
        "typeHierarchy/subtypes" => json!([{
            "name": "SubNeedle",
            "kind": 23,
            "uri": lib_uri,
            "range": range(),
            "selectionRange": range()
        }]),
        "workspace/symbol" => {
            let mut syms = vec![json!({
                "name": "Needle",
                "kind": 5,
                "location": {"uri": lib_uri, "range": range()}
            })];
            if let Ok(ext_uri) = fs::read_to_string("outside_uri.txt") {
                syms.push(json!({
                    "name": "Outside",
                    "kind": 5,
                    "location": {"uri": ext_uri.trim(), "range": range()}
                }));
            }
            Value::Array(syms)
        }
        "workspace/diagnostic" => json!({
            "items": [{
                "kind": "full",
                "uri": lib_uri,
                "items": diagnostics()
            }]
        }),
        "shutdown" => Value::Null,
        _ => unreachable!("unexpected LSP request {method}"),
    }
}
