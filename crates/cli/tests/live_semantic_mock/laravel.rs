//! Mock reports for `lib.php`: guard calls on `auth()` and, in mixed mode, one real finding.

use serde_json::{Value, json};

pub fn result(mode: &str, method: &str, params: &Value) -> Value {
    match method {
        "initialize" => json!({"capabilities":{
            "diagnosticProvider":{"interFileDependencies":false,"workspaceDiagnostics":false}
        }}),
        "textDocument/diagnostic" => {
            let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
            let mut items = Vec::new();
            if uri.ends_with("/lib.php") {
                items.extend([finding(1, 8, 12), finding(2, 8, 10)]);
                if mode == "laravel_mixed" {
                    items.push(finding(3, 7, 14));
                }
            }
            json!({"kind":"full","items":items})
        }
        _ => Value::Null,
    }
}

fn finding(line: u32, start: u32, end: u32) -> Value {
    json!({
        "range":{"start":{"line":line,"character":start},"end":{"line":line,"character":end}},
        "severity":1, "code":"P1013", "source":"intelephense", "message":"Undefined method"
    })
}
