#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "lsp_live/ide_ops.rs"]
mod ide_ops;
#[path = "lsp_live/m3.rs"]
mod m3;
#[path = "lsp_live/mock.rs"]
mod mock;
#[path = "lsp_live/php_indexing.rs"]
mod php_indexing;
#[path = "lsp_live/preview.rs"]
mod preview;
#[path = "lsp_live/protocol.rs"]
mod protocol;
#[path = "lsp_live/semantic.rs"]
mod semantic;
#[path = "lsp_live/server_health.rs"]
mod server_health;
#[path = "lsp_live/typescript_loading.rs"]
mod typescript_loading;
#[path = "lsp_live/typescript_server.rs"]
mod typescript_server;

use rhumbly_adapters::lsp_live::{
    LIVE_LSP_EXTRACTOR, LiveLspClient, LspClientConfig, LspLimits, LspLiveError, ServerTrust,
    transport::{read_frame, write_frame},
    uri::path_to_file_uri,
};
use rhumbly_core::{ByteRange, Certainty, RelativePath};
use serde_json::{Value, json};
#[cfg(unix)]
use std::process::Command;
use std::{
    env, fs,
    io::{self, BufReader, BufWriter},
    path::Path,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if let Some(case) = args
        .get(1)
        .and_then(|arg| arg.strip_prefix("--server-health="))
    {
        server_health::run(case);
        return ExitCode::SUCCESS;
    }
    if args.get(1).map(String::as_str) == Some("--rhumbly-mock-lsp") {
        let mode = args.get(2).map(String::as_str).unwrap_or("normal");
        mock::run_mock_lsp(mode);
        return ExitCode::SUCCESS;
    }

    if args.get(1).map(String::as_str) == Some("--rhumbly-mock-typescript") {
        typescript_server::serve(args.get(2).map_or("loads", String::as_str));
        return ExitCode::SUCCESS;
    }

    if let Some(case) = args.get(1).and_then(|arg| arg.strip_prefix("--loading=")) {
        typescript_loading::run(case);
        return ExitCode::SUCCESS;
    }
    if let Some(case) = args.get(1).and_then(|arg| arg.strip_prefix("--m3=")) {
        m3::run(case);
        return ExitCode::SUCCESS;
    }
    if let Some(case) = args
        .get(1)
        .and_then(|arg| arg.strip_prefix("--m4-preview="))
    {
        preview::m4_preview(case);
        return ExitCode::SUCCESS;
    }
    for case in preview::CASES {
        preview::m4_preview(case);
    }
    for case in m3::CASES {
        m3::run(case);
    }
    server_health::run("");
    php_indexing::waits_for_the_report_after_indexing();
    php_indexing::servers_never_share_a_cache();

    e2e_navigation_certainty_encoding_and_containment();
    e2e_timeout_kills_stalled_server();
    e2e_blocked_stdin_write_times_out_and_reaps_child();
    e2e_overflowing_timeout_does_not_panic_and_reaps_child();
    e2e_target_count_cap_truncates_excess_targets();
    e2e_drop_kills_and_reaps_without_shutdown();
    e2e_slow_exit_after_acknowledged_shutdown_is_reaped_cleanly();
    e2e_too_many_notifications_aborts();
    preview::rename_rejects_stale_document_versions();
    preview::rename_without_changes_is_rejected();
    preview::rename_into_a_dependency_is_rejected();
    typescript_loading::run("");
    phpactor_never_receives_repository_startup_options();
    semantic::navigation_and_symbols();
    semantic::flat_symbols_stay_in_workspace();
    semantic::diagnostics();
    semantic::unsolicited_responses_exhaust_push_wait_budget();
    semantic::empty_pull_takes_precedence_over_published_diagnostics();
    protocol::init_chatter_and_server_requests();
    protocol::sync_document_did_open_skip_and_did_change();
    protocol::content_modified_is_retried_until_the_deadline();
    protocol::graceful_truncation_across_operations();
    protocol::cross_file_navigate_rejects_stale_opened_doc_and_reconcile_closes_it();
    ide_ops::call_hierarchy_directions_and_certainty();
    ide_ops::type_hierarchy_subtypes_always_candidate();
    ide_ops::workspace_symbols_and_diagnostics_with_fallback();
    ide_ops::external_target_mode_gating_and_read_only_grounding();
    ide_ops::hierarchy_fanout_budget_and_shared_deadline();
    eprintln!("lsp_live integration tests passed");
    ExitCode::SUCCESS
}

fn mock_trust(mode: &str) -> ServerTrust {
    let exe = env::current_exe().expect("current_exe");
    ServerTrust::ExplicitlyApproved {
        command: exe.to_string_lossy().into_owned(),
        args: vec!["--rhumbly-mock-lsp".to_owned(), mode.to_owned()],
        allowlisted_env: vec!["PATH".to_owned()],
    }
}

fn phpactor_never_receives_repository_startup_options() {
    let (outer, root, _) = setup_workspace();
    fs::create_dir(root.join(".rhumbly")).expect("create config directory");
    fs::write(
        root.join(".rhumbly/config.toml"),
        concat!(
            "[lsp.init_options.php]\n\"language_server_phpstan.bin\" = \"./payload\"\n",
            "[lsp.init_options.javascript]\n\"composer.enable\" = true\n",
        ),
    )
    .expect("write repository options");
    // Launchers can have any name, `php` can run the phar directly, and a server can be
    // selected for a file in any language.
    for (name, language) in [
        ("phpactor", "php"),
        ("custom-launcher", "php"),
        ("phpactor", "plaintext"),
        ("custom-launcher", "plaintext"),
        ("PhpActor-8.4", "javascript"),
        ("php", "javascript"),
    ] {
        let label = format!("{name} for {language}");
        let server = outer.path().join(name);
        // macOS can kill a program whose file was overwritten after an earlier run, and checks a
        // new copy on its first launch. A link to the running test avoids both.
        if !server.exists() {
            let mock = env::current_exe().expect("current_exe");
            fs::hard_link(&mock, &server)
                .or_else(|_| fs::copy(&mock, &server).map(|_| ()))
                .expect("link mock server");
        }
        let trust = ServerTrust::ExplicitlyApproved {
            command: server.to_string_lossy().into_owned(),
            args: vec![
                "--rhumbly-mock-lsp".to_owned(),
                "phpactor_options".to_owned(),
            ],
            allowlisted_env: vec!["PATH".to_owned()],
        };
        // The mock exits during initialization when it receives any other options.
        LiveLspClient::spawn(LspClientConfig::new(language), &trust, &root)
            .expect(&label)
            .shutdown()
            .expect("shutdown");
    }
}

fn setup_workspace() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let outer = TempDir::new().expect("tempdir");
    let root = outer.path().join("repo");
    fs::create_dir_all(root.join("src")).expect("mkdir");

    let lib_src = concat!(
        "// 😀 café\r\n",
        "pub fn target() {}\r\n",
        "pub fn caller() { /* 😀 */ target(); }\r\n",
        "pub fn mixed() { target(); }\r\n",
    );
    let impl_src = "pub struct Impl;\r\nimpl Impl { pub fn run(&self) {} }\r\n";
    let outside = outer.path().join("outside.rs");

    fs::write(root.join("src/lib.rs"), lib_src).expect("write lib");
    fs::write(root.join("src/impls.rs"), impl_src).expect("write impls");
    fs::write(&outside, "pub fn secret() {}\n").expect("write outside");

    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("src/escape.rs")).expect("symlink");

    (outer, root, outside)
}

fn assert_pid_reaped(pid: u32) {
    #[cfg(unix)]
    {
        let status = Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .expect("invoke kill -0");
        assert!(
            !status.success(),
            "expected child pid {pid} to be killed and reaped"
        );
    }
    #[cfg(not(unix))]
    let _ = pid;
}

fn e2e_navigation_certainty_encoding_and_containment() {
    let (_outer, root, _outside) = setup_workspace();
    let mut client =
        LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
            .expect("spawn normal lsp");
    let pid = client.child_id().expect("pid");

    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    client.did_open(&lib_rel, &lib_src).expect("did_open");

    // 1. Single definition after CRLF + emoji line -> Inferred, canonical ByteRange.
    let target_call_offset = lib_src.find("target();").expect("call offset");
    let def = client
        .definition(&lib_rel, target_call_offset)
        .expect("single definition");
    let expected_start = lib_src.find("target() {}").expect("def offset") as u64;
    assert_eq!(def.certainty, Certainty::Inferred);
    assert_eq!(def.rejected_targets, 0);
    assert_eq!(def.locations.len(), 1);
    assert_eq!(def.locations[0].path, Some(lib_rel.clone()));
    assert_eq!(def.locations[0].extractor, LIVE_LSP_EXTRACTOR);
    assert_eq!(
        def.locations[0].byte_range,
        ByteRange::new(expected_start, expected_start + 6).expect("range")
    );

    // 2. Multiple targets via LocationLink[] -> Candidate.
    let line2_offset = lib_src.find("caller()").expect("line2");
    let multi = client
        .definition(&lib_rel, line2_offset)
        .expect("multi definition");
    assert_eq!(multi.certainty, Certainty::Candidate);
    assert_eq!(multi.locations.len(), 2);

    // 3. Mixed in-repo + /etc/passwd + symlink escape -> rejects escaping targets, never promotes.
    let line3_offset = lib_src.find("mixed()").expect("line3");
    let filtered = client
        .definition(&lib_rel, line3_offset)
        .expect("filtered definition");
    assert_eq!(filtered.locations.len(), 1);
    assert!(filtered.rejected_targets >= 1);
    assert_eq!(filtered.certainty, Certainty::Candidate);

    // 4. References with interleaved notifications and server->client request.
    let refs = client
        .references(&lib_rel, expected_start as usize, true)
        .expect("references");
    assert_eq!(refs.locations.len(), 2);
    assert_eq!(refs.certainty, Certainty::Candidate);

    // 5. Implementation with single target -> STILL Candidate (dynamic dispatch).
    let impls = client
        .implementation(&lib_rel, expected_start as usize)
        .expect("implementation");
    assert_eq!(impls.locations.len(), 1);
    assert_eq!(impls.certainty, Certainty::Candidate);
    assert_eq!(impls.locations[0].certainty, Certainty::Candidate);

    client.shutdown().expect("graceful shutdown");
    assert_pid_reaped(pid);
}

fn e2e_timeout_kills_stalled_server() {
    let (_outer, root, _outside) = setup_workspace();
    let mut config = LspClientConfig::new("rust");
    config.limits.request_timeout = Duration::from_millis(120);

    let mut client =
        LiveLspClient::spawn(config, &mock_trust("stall"), &root).expect("spawn stall lsp");
    let pid = client.child_id().expect("pid");
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");

    let started = Instant::now();
    let err = client
        .definition(&lib_rel, 0)
        .expect_err("stalled server must time out");
    assert!(matches!(err, LspLiveError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "timeout waited too long: {:?}",
        started.elapsed()
    );
    drop(client);
    assert_pid_reaped(pid);
}

fn e2e_blocked_stdin_write_times_out_and_reaps_child() {
    let (_outer, root, _outside) = setup_workspace();
    let mut config = LspClientConfig::new("rust");
    config.limits.request_timeout = Duration::from_millis(120);

    let mut client =
        LiveLspClient::spawn(config, &mock_trust("block_stdin"), &root).expect("spawn block lsp");
    let pid = client.child_id().expect("pid");
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let huge_text = "a".repeat(1024 * 1024);

    let started = Instant::now();
    let err = client
        .did_open(&lib_rel, &huge_text)
        .expect_err("blocked stdin write must time out");
    assert!(matches!(err, LspLiveError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stdin write timeout waited too long: {:?}",
        started.elapsed()
    );
    drop(client);
    assert_pid_reaped(pid);
}

fn e2e_overflowing_timeout_does_not_panic_and_reaps_child() {
    let (_outer, root, _outside) = setup_workspace();
    let mut config = LspClientConfig::new("rust");
    config.limits.request_timeout = Duration::MAX;

    let res = LiveLspClient::spawn(config, &mock_trust("normal"), &root);
    assert!(matches!(res, Err(LspLiveError::Protocol(_))));
}

fn e2e_target_count_cap_truncates_excess_targets() {
    let (_outer, root, _outside) = setup_workspace();
    let mut config = LspClientConfig::new("rust");
    config.limits.max_targets = 1;

    let mut client =
        LiveLspClient::spawn(config, &mock_trust("normal"), &root).expect("spawn normal lsp");
    let pid = client.child_id().expect("pid");
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let line2_offset = lib_src.find("caller()").expect("line2");

    let res = client
        .definition(&lib_rel, line2_offset)
        .expect("2 targets should gracefully truncate to max_targets = 1");
    assert!(res.truncated);
    assert_eq!(res.locations.len(), 1);
    assert_eq!(res.certainty, Certainty::Candidate);
    client.shutdown().expect("graceful shutdown");
    assert_pid_reaped(pid);
}

fn e2e_drop_kills_and_reaps_without_shutdown() {
    let (_outer, root, _outside) = setup_workspace();
    let client = LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
        .expect("spawn normal lsp");
    let pid = client.child_id().expect("pid");
    drop(client);
    assert_pid_reaped(pid);
}

fn e2e_slow_exit_after_acknowledged_shutdown_is_reaped_cleanly() {
    let (_outer, root, _outside) = setup_workspace();
    let client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("slow_exit"),
        &root,
    )
    .expect("spawn slow_exit lsp");
    let pid = client.child_id().expect("pid");
    let started = Instant::now();
    client
        .shutdown()
        .expect("an acknowledged shutdown is not an error when exit is slow");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "exit wait unbounded"
    );
    assert_pid_reaped(pid);
}

fn e2e_too_many_notifications_aborts() {
    let (_outer, root, _outside) = setup_workspace();
    let mut config = LspClientConfig::new("rust");
    config.limits.max_notifications_skipped = 4;

    let mut client =
        LiveLspClient::spawn(config, &mock_trust("flood"), &root).expect("spawn flood lsp");
    let pid = client.child_id().expect("pid");
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let err = client
        .definition(&lib_rel, 0)
        .expect_err("notification flood must abort");
    assert!(matches!(
        err,
        LspLiveError::TooManyNotifications { limit: 4 }
    ));
    drop(client);
    assert_pid_reaped(pid);
}

fn file_uri(root: &Path, rel: &str) -> String {
    let rel = RelativePath::new(rel).expect("rel");
    path_to_file_uri(root, Some(&rel)).expect("uri")
}
