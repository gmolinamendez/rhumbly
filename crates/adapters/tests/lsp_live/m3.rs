use super::*;
use rhumbly_adapters::lsp_live::{HierarchyDirection, LspReason};

pub(super) const CASES: &[&str] = &[
    "m3_progress",
    "m3_progress_late",
    "m3_quiescent",
    "m3_file_list",
    "m3_file_list_hidden",
    "m3_loading",
    "m3_no_project",
    "m3_gating",
    "m3_unsupported",
    "m3_missing",
    "m3_crash",
    "m3_proxy",
];

pub(super) fn run(case: &str) {
    let (_temp, root, _) = setup_workspace();
    if case == "m3_proxy" {
        proxy(&root);
        return;
    }
    let mut config = LspClientConfig::new("rust");
    config.limits.request_timeout = Duration::from_secs(1);
    let client = LiveLspClient::spawn(config, &mock_trust(case), &root);
    if matches!(case, "m3_missing" | "m3_crash") {
        let err = client.err().expect("early server exit");
        let wanted = if case == "m3_missing" {
            LspReason::ServerMissingComponent
        } else {
            LspReason::ServerCrashed
        };
        assert_eq!(err.reason(), Some(wanted), "{err}");
        return;
    }
    let mut client = client.expect("initialize mock");
    let path = RelativePath::new("src/lib.rs").expect("relative path");
    client
        .did_open(
            &path,
            &fs::read_to_string(root.join(path.as_str())).expect("source"),
        )
        .expect("open document");
    match case {
        "m3_no_project" => {
            let err = client.hover(&path, 0).expect_err("missing project");
            assert_eq!(err.reason(), Some(LspReason::NoProject), "{err}");
        }
        "m3_loading" => {
            let err = client
                .hover(&path, 0)
                .expect_err("server never becomes ready");
            assert_eq!(err.reason(), Some(LspReason::Loading), "{err}");
        }
        "m3_gating" => {
            let err = client
                .call_hierarchy(&path, 0, HierarchyDirection::Both)
                .expect_err("hierarchy unavailable");
            assert_eq!(err.reason(), Some(LspReason::UnsupportedMethod), "{err}");
        }
        "m3_unsupported" => {
            let err = client.hover(&path, 0).expect_err("method unavailable");
            assert_eq!(err.reason(), Some(LspReason::UnsupportedMethod), "{err}");
        }
        "m3_file_list_hidden" => {
            let started = std::time::Instant::now();
            client.hover(&path, 0).expect("answers without the list");
            assert!(started.elapsed() < Duration::from_secs(1));
        }
        _ => {
            for _ in 0..2 {
                let hover = client.hover(&path, 0).expect("ready and reusable");
                assert_eq!(
                    hover.hover.as_ref().map(|hover| hover.text.as_str()),
                    Some("ready")
                );
            }
            if case == "m3_quiescent" {
                assert_eq!(client.server_health(), Some("warning"));
            }
            client.shutdown().expect("shutdown");
        }
    }
}

#[cfg(unix)]
fn proxy(root: &Path) {
    let parent = env::var_os("RHUMBLY_TEST_SECURE_TOOL_DIR")
        .or_else(|| env::var_os("HOME"))
        .expect("trusted test tool parent");
    let tools = TempDir::new_in(parent).expect("private tool dir");
    let rustup = tools.path().join("rustup");
    let proxy = tools.path().join("rust-analyzer");
    fs::copy(env::current_exe().expect("mock executable"), &rustup).expect("fake rustup");
    std::os::unix::fs::symlink(&rustup, &proxy).expect("fake rustup proxy");
    let trust = ServerTrust::ExplicitlyApproved {
        command: proxy.to_str().expect("proxy path").to_owned(),
        args: vec!["--rhumbly-mock-lsp".to_owned(), "normal".to_owned()],
        allowlisted_env: vec!["PATH".to_owned()],
    };
    let canonical = root.canonicalize().expect("canonical workspace");
    let toolchain = root
        .parent()
        .expect("workspace parent")
        .join("rust-toolchain.toml");
    for unsafe_selection in [
        "[toolchain]\npath = '/untrusted'\n",
        "[toolchain]\nchannel = '../untrusted'\n",
        "[toolchain\n",
    ] {
        fs::write(&toolchain, unsafe_selection).expect("ancestor toolchain");
        assert!(
            rhumbly_adapters::lsp_live::trust::build_command(&trust, &canonical).is_err(),
            "unsafe ancestor toolchain accepted: {unsafe_selection:?}"
        );
    }
    fs::write(&toolchain, "[toolchain]\nchannel = 'stable'\n").expect("valid toolchain");
    let command = rhumbly_adapters::lsp_live::trust::build_command(&trust, &canonical)
        .expect("safe toolchain accepted");
    let pinned = command
        .get_envs()
        .find(|(name, _)| *name == "RUSTUP_TOOLCHAIN")
        .and_then(|(_, value)| value);
    assert_eq!(pinned, Some(std::ffi::OsStr::new("stable")));

    // A real rust-analyzer (not a rustup link) still runs cargo/rustc proxies.
    let direct_dir = TempDir::new_in(tools.path()).expect("direct tool dir");
    let direct = direct_dir.path().join("rust-analyzer");
    fs::copy(&rustup, &direct).expect("direct rust-analyzer");
    let direct_trust = ServerTrust::ExplicitlyApproved {
        command: direct.to_str().expect("direct path").to_owned(),
        args: vec!["--rhumbly-mock-lsp".to_owned(), "normal".to_owned()],
        allowlisted_env: vec!["PATH".to_owned()],
    };
    let command = rhumbly_adapters::lsp_live::trust::build_command(&direct_trust, &canonical)
        .expect("direct server accepted");
    let pinned = command
        .get_envs()
        .find(|(name, _)| *name == "RUSTUP_TOOLCHAIN")
        .and_then(|(_, value)| value);
    assert_eq!(pinned, Some(std::ffi::OsStr::new("stable")));
    fs::write(&toolchain, "[toolchain]\npath = '/untrusted'\n").expect("ancestor toolchain");
    assert!(
        rhumbly_adapters::lsp_live::trust::build_command(&direct_trust, &canonical).is_err(),
        "direct rust-analyzer accepted a path toolchain"
    );
}

#[cfg(not(unix))]
fn proxy(_: &Path) {}

pub(super) fn run_server(case: &str) -> bool {
    if !CASES.contains(&case) {
        return false;
    }
    if case == "m3_missing" {
        eprintln!(
            "error: the 'rust-analyzer' binary, normally provided by the 'rust-analyzer' component, is not applicable to the 'stable-aarch64-apple-darwin' toolchain"
        );
        std::process::exit(1);
    }
    if case == "m3_crash" {
        std::process::exit(1);
    }
    let mut reader = BufReader::new(io::stdin().lock());
    let mut writer = BufWriter::new(io::stdout().lock());
    let limits = LspLimits::default();
    let mut ready = false;
    let mut first_hover = true;
    let mut send = |msg: Value| write_frame(&mut writer, &msg, &limits).expect("mock write");
    while let Ok(Some(msg)) = read_frame(&mut reader, &limits) {
        let id = &msg["id"];
        match msg["method"].as_str() {
            Some("initialize") => {
                if case == "m3_quiescent" {
                    assert_eq!(
                        msg["params"]["capabilities"]["experimental"]["serverStatusNotification"],
                        true
                    );
                }
                let server_info = if matches!(case, "m3_quiescent" | "m3_loading" | "m3_no_project")
                {
                    json!({"name":"rust-analyzer"})
                } else if case == "m3_progress_late" {
                    json!({"name":"phpactor/phpactor"})
                } else {
                    json!({"name":"rhumbly-mock"})
                };
                send(
                    json!({"jsonrpc":"2.0","id":id,"result":{"capabilities":{},"serverInfo":server_info}}),
                );
            }
            // Phpactor asks for a progress token well before the work begins.
            Some("textDocument/didOpen") if case == "m3_progress_late" => {
                std::thread::sleep(Duration::from_millis(200));
                send(
                    json!({"jsonrpc":"2.0","id":73,"method":"window/workDoneProgress/create","params":{"token":7}}),
                );
            }
            None if id == 73 => {
                for kind in ["begin", "end"] {
                    std::thread::sleep(Duration::from_millis(200));
                    send(
                        json!({"jsonrpc":"2.0","method":"$/progress","params":{"token":7,"value":{"kind":kind,"title":"index"}}}),
                    );
                }
                ready = true;
            }
            // Pyright starts to list the files and reports the end only as a log message.
            Some("textDocument/didOpen") if case.starts_with("m3_file_list") => {
                send(
                    json!({"jsonrpc":"2.0","method":"window/logMessage","params":{"type":3,"message":"Pyright language server 1.1.414 starting"}}),
                );
                if case == "m3_file_list" {
                    send(
                        json!({"jsonrpc":"2.0","id":72,"method":"workspace/configuration","params":{"items":[]}}),
                    );
                }
            }
            None if id == 72 => {
                std::thread::sleep(Duration::from_millis(300));
                send(
                    json!({"jsonrpc":"2.0","method":"window/logMessage","params":{"type":3,"message":"Found 4 source files"}}),
                );
                ready = true;
            }
            Some("textDocument/didOpen")
                if matches!(
                    case,
                    "m3_progress" | "m3_quiescent" | "m3_loading" | "m3_no_project"
                ) =>
            {
                if case == "m3_progress" {
                    send(
                        json!({"jsonrpc":"2.0","id":70,"method":"window/workDoneProgress/create","params":{"token":7}}),
                    );
                    send(
                        json!({"jsonrpc":"2.0","method":"$/progress","params":{"token":7,"value":{"kind":"begin","title":"project"}}}),
                    );
                } else {
                    let message =
                        (case == "m3_no_project").then_some("Failed to discover workspace");
                    send(
                        json!({"jsonrpc":"2.0","method":"experimental/serverStatus","params":{"quiescent":false,"health":"warning","message":message}}),
                    );
                }
                if matches!(case, "m3_progress" | "m3_quiescent") {
                    send(
                        json!({"jsonrpc":"2.0","id":71,"method":"workspace/configuration","params":{"items":[]}}),
                    );
                }
            }
            None if id == 71 => {
                if case == "m3_progress" {
                    send(
                        json!({"jsonrpc":"2.0","method":"$/progress","params":{"token":7,"value":{"kind":"end"}}}),
                    );
                } else {
                    send(
                        json!({"jsonrpc":"2.0","method":"experimental/serverStatus","params":{"quiescent":true,"health":"ok"}}),
                    );
                }
                ready = true;
            }
            Some("textDocument/hover") if case == "m3_unsupported" => {
                send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unhandled"}}))
            }
            Some("textDocument/hover") => {
                if ready && first_hover && case == "m3_quiescent" {
                    send(
                        json!({"jsonrpc":"2.0","method":"experimental/serverStatus","params":{"quiescent":false,"health":"warning"}}),
                    );
                }
                first_hover = false;
                let result = if ready {
                    json!({"contents":"ready"})
                } else {
                    Value::Null
                };
                send(json!({"jsonrpc":"2.0","id":id,"result":result}));
            }
            Some("textDocument/prepareCallHierarchy") => {
                assert_ne!(case, "m3_gating", "unadvertised provider queried");
                send(json!({"jsonrpc":"2.0","id":id,"result":null}));
            }
            Some("shutdown") => send(json!({"jsonrpc":"2.0","id":id,"result":null})),
            Some("exit") => break,
            _ => {}
        }
    }
    true
}
