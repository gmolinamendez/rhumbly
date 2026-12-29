use serde_json::{Value, json};

pub(super) fn result(mode: &str, method: &str, params: &Value) -> Value {
    match method {
        "initialize" => json!({
            "capabilities": {
                "renameProvider": mode != "trust_intelephense",
                "diagnosticProvider": {"workspaceDiagnostics": true}
            },
            "serverInfo": {"name": if mode.contains("loaded") { "csharp-ls" } else { "mock" }}
        }),
        "textDocument/diagnostic" => json!({"kind":"full", "items": diagnostics(mode, params)}),
        "workspace/diagnostic" => json!({"items":[]}),
        "shutdown" => Value::Null,
        "textDocument/rename" if matches!(mode, "trust_loaded" | "trust_unloaded") => Value::Null,
        "textDocument/rename" if mode == "trust_all_uses" => all_uses(params),
        "textDocument/rename" => {
            let uri = params["textDocument"]["uri"].as_str().expect("file URI");
            let line = params["position"]["line"].as_u64().expect("source line");
            let start = params["position"]["character"].as_u64().expect("column");
            let mut edits = vec![edit(line, start, &params["newName"])];
            if mode == "trust_two_edits" {
                edits.push(edit(line, start + 7, &params["newName"]));
            }
            json!({"changes": {uri: edits}})
        }
        _ => unreachable!("unexpected request {method}"),
    }
}

/// csharp-ls 0.30: without its framework it reports CS0518 instead of the planted CS0029.
fn diagnostics(mode: &str, params: &Value) -> Value {
    let uri = params["textDocument"]["uri"].as_str().expect("file URI");
    let code = match (mode, uri.ends_with("RhumblyLoadProbe.g.cs")) {
        ("trust_loaded", true) => "CS0029",
        ("trust_unloaded_errors", _) => "CS0518",
        _ => return json!([]),
    };
    json!([{"range":super::range(),"severity":1,"code":code,"message":"error"}])
}

/// Renames every `status` of the file.
fn all_uses(params: &Value) -> Value {
    let uri = params["textDocument"]["uri"].as_str().expect("file URI");
    let path = uri
        .strip_prefix(if cfg!(windows) { "file:///" } else { "file://" })
        .expect("local file");
    let source = std::fs::read_to_string(path).expect("source");
    let edits: Vec<_> = source
        .lines()
        .enumerate()
        .flat_map(|(line, text)| {
            text.match_indices("status")
                .map(move |(start, _)| edit(line as u64, start as u64, &params["newName"]))
        })
        .collect();
    json!({"changes": {uri: edits}})
}

fn edit(line: u64, start: u64, name: &Value) -> Value {
    json!({
        "range": {
            "start": {"line":line,"character":start},
            "end": {"line":line,"character":start + 6},
        },
        "newText": name
    })
}
