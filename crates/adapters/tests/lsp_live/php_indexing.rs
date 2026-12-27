use super::*;
use std::path::PathBuf;

const CASE: &str = "php_indexing";
const SOURCE: &str = "<?php new Sale();\n";
/// Longer than Rhumbly waits for a server that is not known to index the workspace.
const BEFORE_INDEXING: Duration = Duration::from_millis(250);
const INDEXING: Duration = Duration::from_millis(300);
/// Intelephense writes its cache between the end of the index and the final report.
const BEFORE_REPORT: Duration = Duration::from_millis(300);

/// Intelephense reports an opened file at once, indexes the project, and then reports again.
pub(super) fn waits_for_the_report_after_indexing() {
    let (outer, root, _) = setup_workspace();
    let mut client = start_server(outer.path(), &root);
    assert!(
        final_report(&mut client, &root).starts_with("after indexing"),
        "the report from before the index must be dropped"
    );
}

/// Intelephense rewrites its cache in place, so a shared one can be read half-written.
pub(super) fn servers_never_share_a_cache() {
    let (outer, root, _) = setup_workspace();
    fs::create_dir(root.join(".rhumbly")).expect("config folder");
    fs::write(
        root.join(".rhumbly/config.toml"),
        "[lsp.init_options.php]\nstoragePath = \"/shared\"\nmaxMemory = 512\n",
    )
    .expect("config");
    let mut first = start_server(outer.path(), &root);
    let mut second = start_server(outer.path(), &root);
    let first_cache = reported_cache(&mut first, &root);
    let second_cache = reported_cache(&mut second, &root);
    assert_ne!(first_cache, second_cache);
    assert!(first_cache.is_dir() && second_cache.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&first_cache)
            .expect("cache")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "only the user may read the cache");
    }
    drop(first);
    assert!(!first_cache.exists(), "the cache goes with its server");
    assert!(second_cache.is_dir());
}

fn start_server(outer: &Path, root: &Path) -> LiveLspClient {
    // Rhumbly recognizes Intelephense by the name of its program.
    let server = outer.join("intelephense");
    if !server.exists() {
        let mock = env::current_exe().expect("current_exe");
        fs::hard_link(&mock, &server)
            .or_else(|_| fs::copy(&mock, &server).map(|_| ()))
            .expect("link the mock");
    }
    let trust = ServerTrust::ExplicitlyApproved {
        command: server.to_string_lossy().into_owned(),
        args: vec!["--rhumbly-mock-lsp".to_owned(), CASE.to_owned()],
        allowlisted_env: vec!["PATH".to_owned()],
    };
    let mut config = LspClientConfig::new("php");
    config.limits.request_timeout = Duration::from_secs(30);
    LiveLspClient::spawn(config, &trust, root).expect("start Intelephense mock")
}

fn final_report(client: &mut LiveLspClient, root: &Path) -> String {
    let path = RelativePath::new("Example.php").expect("path");
    fs::write(root.join(path.as_str()), SOURCE).expect("source");
    client.did_open(&path, SOURCE).expect("open PHP document");
    let report = client.diagnostics(&path).expect("report after indexing");
    assert_eq!(report.diagnostics.len(), 1);
    report.diagnostics[0].message.clone()
}

fn reported_cache(client: &mut LiveLspClient, root: &Path) -> PathBuf {
    let report = final_report(client, root);
    let (_, options) = report.split_once(": ").expect("options in the report");
    let options: Value = serde_json::from_str(options).expect("options");
    assert_eq!(options["maxMemory"], 512, "other options stay");
    PathBuf::from(options["storagePath"].as_str().expect("storagePath"))
}

pub(super) fn run_server(case: &str) -> bool {
    if case != CASE {
        return false;
    }
    let mut reader = BufReader::new(io::stdin().lock());
    let limits = LspLimits::default();
    let mut options = Value::Null;
    while let Ok(Some(message)) = read_frame(&mut reader, &limits) {
        let id = &message["id"];
        match message["method"].as_str() {
            Some("initialize") => {
                options = message["params"]["initializationOptions"].clone();
                send(json!({"jsonrpc":"2.0","id":id,"result":{"capabilities":{}}}));
            }
            Some("textDocument/didOpen") => {
                let uri = message["params"]["textDocument"]["uri"].clone();
                send(report(&uri, "Undefined type 'Sale'."));
                let after = format!("after indexing: {options}");
                // The server keeps answering requests before and while it indexes.
                thread::spawn(move || index(&uri, &after));
            }
            Some("textDocument/diagnostic") => send(json!({
                "jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unsupported"}
            })),
            Some("shutdown") => send(json!({"jsonrpc":"2.0","id":id,"result":null})),
            Some("exit") => break,
            _ => {}
        }
    }
    true
}

/// Sends the messages of Intelephense 1.18.5 in its order.
fn index(uri: &Value, after: &str) {
    thread::sleep(BEFORE_INDEXING);
    send(progress("begin"));
    thread::sleep(INDEXING);
    send(
        json!({"jsonrpc":"2.0","method":"window/logMessage","params":{
            "type":3,"message":"Indexer: Indexing finished. 1 of 1 files indexed in 0.3 s."
        }}),
    );
    send(progress("end"));
    thread::sleep(BEFORE_REPORT);
    send(report(uri, after));
}

fn progress(kind: &str) -> Value {
    json!({"jsonrpc":"2.0","method":"$/progress","params":{"token":"index","value":{"kind":kind}}})
}

fn send(message: Value) {
    let mut writer = BufWriter::new(io::stdout().lock());
    write_frame(&mut writer, &message, &LspLimits::default()).expect("mock reply");
}

fn report(uri: &Value, message: &str) -> Value {
    let range = json!({"start":{"line":0,"character":10},"end":{"line":0,"character":14}});
    json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{
        "uri":uri,"diagnostics":[{"range":range,"severity":1,"message":message}]
    }})
}
