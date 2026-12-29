//! Mock TypeScript server: a rename sees one use while its project loads and every use after.
//! Shared with the `rhumbly-cli` live rename tests.

use rhumbly_adapters::lsp_live::{
    LspLimits,
    transport::{read_frame, write_frame},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::{self, BufReader, BufWriter},
    path::Path,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// Name that every fixture file declares and uses.
pub const NAME: &str = "parsePage";
/// One declaration and two uses.
pub const SOURCE: &str = "export function parsePage() {}\nparsePage();\nparsePage();\n";

const BEGIN_AFTER: Duration = Duration::from_millis(300);
const END_AFTER: Duration = Duration::from_millis(600);

/// `loads` reports progress for each new project folder, `silent` never does and `stuck` never
/// finishes. `moves_file` also proposes a file rename and `no_rename` offers no rename. The real server names no `serverInfo`, so neither does this one.
pub fn serve(mode: &str) {
    let (sender, messages) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(io::stdin().lock());
        while let Ok(Some(message)) = read_frame(&mut reader, &LspLimits::default()) {
            if sender.send(message).is_err() {
                return;
            }
        }
    });
    let mut writer = BufWriter::new(io::stdout().lock());
    let mut send = |message: Value| {
        write_frame(&mut writer, &message, &LspLimits::default()).expect("mock write");
    };
    let mut projects = HashSet::new();
    let mut progress: Vec<(Instant, &str)> = Vec::new();
    let mut loaded = false;
    loop {
        let wait = progress.first().map_or(Duration::from_secs(60), |(at, _)| {
            at.saturating_duration_since(Instant::now())
        });
        let message = match messages.recv_timeout(wait) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) if !progress.is_empty() => {
                let (_, kind) = progress.remove(0);
                loaded = kind == "end";
                send(json!({"jsonrpc":"2.0","method":"$/progress",
                    "params":{"token":"load","value":{"kind":kind,"title":"project"}}}));
                continue;
            }
            Err(_) => return,
        };
        let uri = message["params"]["textDocument"]["uri"].as_str();
        let result = match message["method"].as_str() {
            Some("initialize") => json!({"capabilities":{
                "renameProvider": mode != "no_rename",
                "diagnosticProvider":{"interFileDependencies":false,"workspaceDiagnostics":false}
            }}),
            Some("textDocument/didOpen") => {
                let folder = uri.and_then(|uri| uri.rsplit_once('/')).expect("uri").0;
                if matches!(mode, "loads" | "stuck") && projects.insert(folder.to_owned()) {
                    loaded = false;
                    progress.push((Instant::now() + BEGIN_AFTER, "begin"));
                    if mode == "loads" {
                        progress.push((Instant::now() + END_AFTER, "end"));
                    }
                }
                continue;
            }
            Some("textDocument/rename") => {
                let uses = if loaded { 3 } else { 1 };
                let uri = uri.expect("uri");
                let edit = rename(uri, &message["params"]["newName"], uses);
                if mode == "moves_file" {
                    json!({"documentChanges":[
                        {"textDocument":{"uri":uri,"version":null},"edits":edit["changes"][uri]},
                        {"kind":"rename","oldUri":uri,"newUri":format!("{uri}.moved")}
                    ]})
                } else {
                    edit
                }
            }
            Some("textDocument/diagnostic") => json!({"kind":"full","items":[]}),
            Some("exit") => return,
            _ => Value::Null,
        };
        if let Some(id) = message.get("id") {
            send(json!({"jsonrpc":"2.0","id":id,"result":result}));
        }
    }
}

fn rename(uri: &str, new_name: &Value, uses: usize) -> Value {
    let path = Path::new(
        uri.strip_prefix(if cfg!(windows) { "file:///" } else { "file://" })
            .expect("file URI"),
    );
    let source = fs::read_to_string(path).expect("renamed source");
    let edits: Vec<_> = source
        .lines()
        .enumerate()
        .filter_map(|(line, text)| Some((line, text.find(NAME)?)))
        .take(uses)
        .map(|(line, start)| {
            json!({"newText":new_name,"range":{
                "start":{"line":line,"character":start},
                "end":{"line":line,"character":start + NAME.len()}
            }})
        })
        .collect();
    json!({"changes":{uri:edits}})
}
