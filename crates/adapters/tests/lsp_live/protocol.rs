use super::*;

pub(super) fn init_chatter_and_server_requests() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let offset = lib_src.find("target();").expect("offset");

    let init_client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("check_init"),
        &root,
    )
    .expect("check_init spawn");
    init_client.shutdown().expect("check_init shutdown");

    let mut config = LspClientConfig::new("rust");
    config.limits.max_notifications_skipped = 5;
    let mut client = LiveLspClient::spawn(config, &mock_trust("progress_chatter"), &root)
        .expect("chatter spawn");
    client.sync_document(&lib_rel, &lib_src).expect("sync");
    let def = client
        .definition(&lib_rel, offset)
        .expect("definition after >300 progress chatter");
    assert_eq!(def.locations.len(), 1);
    client.shutdown().expect("chatter shutdown");
}

pub(super) fn sync_document_did_open_skip_and_did_change() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let offset = lib_src.find("target();").expect("offset");

    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("sync_record"),
        &root,
    )
    .expect("sync_record spawn");
    assert!(client.is_alive());
    client.set_request_timeout(Duration::from_secs(6));

    client.sync_document(&lib_rel, &lib_src).expect("didOpen");
    client
        .sync_document(&lib_rel, &lib_src)
        .expect("no-op sync");
    let updated = format!("{lib_src}// edited\n");
    client.sync_document(&lib_rel, &updated).expect("didChange");
    fs::write(root.join("src/lib.rs"), &updated).expect("update file on disk");

    let _ = client
        .definition(&lib_rel, offset)
        .expect("definition ensures server processed prior notifications");
    client.shutdown().expect("sync_record shutdown");

    let log = fs::read_to_string(root.join("sync.log")).expect("sync.log");
    assert_eq!(log, "textDocument/didOpen:1\ntextDocument/didChange:2\n");
}

pub(super) fn graceful_truncation_across_operations() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");

    let mut config = LspClientConfig::new("rust");
    config.limits.max_targets = 2;
    let mut client =
        LiveLspClient::spawn(config, &mock_trust("truncate"), &root).expect("truncate spawn");
    client.sync_document(&lib_rel, &lib_src).expect("sync");

    let symbols = client.document_symbols(&lib_rel).expect("symbols");
    assert!(symbols.truncated);
    assert_eq!(symbols.symbols.len(), 2);

    let diags = client.diagnostics(&lib_rel).expect("diagnostics");
    assert!(diags.truncated);
    assert_eq!(diags.diagnostics.len(), 2);

    client.shutdown().expect("truncate shutdown");
}

pub(super) fn cross_file_navigate_rejects_stale_opened_doc_and_reconcile_closes_it() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let impl_rel = RelativePath::new("src/impls.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let impl_src = fs::read_to_string(root.join("src/impls.rs")).expect("read impls");
    let offset = lib_src.find("target();").expect("offset");

    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("sync_record"),
        &root,
    )
    .expect("sync_record spawn");
    client.sync_document(&lib_rel, &lib_src).expect("open lib");
    client
        .sync_document(&impl_rel, &impl_src)
        .expect("open impls");

    // Mutate src/impls.rs on disk without reconciling: navigate must reject stale opened target.
    fs::write(
        root.join("src/impls.rs"),
        "pub struct Impl;\r\nimpl Impl { pub fn run(&self) { /* changed */ } }\r\n",
    )
    .expect("mutate impls");
    let err = client
        .implementation(&lib_rel, offset)
        .expect_err("expected SourceChanged for stale opened target");
    assert!(matches!(err, LspLiveError::SourceChanged), "{err:?}");

    // Reconcile keeping src/lib.rs: must close src/impls.rs and allow implementation to succeed.
    client
        .reconcile_opened_docs(Some(&lib_rel))
        .expect("reconcile");
    let result = client
        .implementation(&lib_rel, offset)
        .expect("implementation after reconcile");
    assert_eq!(result.locations.len(), 1);
    assert_eq!(result.locations[0].path, Some(impl_rel));

    client.shutdown().expect("shutdown");
    let log = fs::read_to_string(root.join("sync.log")).expect("sync.log");
    assert!(
        log.contains("textDocument/didClose:") && log.contains("src/impls.rs"),
        "{log}"
    );
}

pub(super) fn content_modified_is_retried_until_the_deadline() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let offset = lib_src.find("target();").expect("offset");

    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("content_modified_once"),
        &root,
    )
    .expect("content_modified_once spawn");
    client.sync_document(&lib_rel, &lib_src).expect("sync");
    let def = client
        .definition(&lib_rel, offset)
        .expect("definition is re-issued after ContentModified");
    assert_eq!(def.locations.len(), 1);
    client.shutdown().expect("content_modified_once shutdown");

    let mut client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("content_modified_always"),
        &root,
    )
    .expect("content_modified_always spawn");
    // The answer takes 1.2 s, so a second one can no longer arrive in time.
    client.set_request_timeout(Duration::from_secs(2));
    client.sync_document(&lib_rel, &lib_src).expect("sync");
    let started = Instant::now();
    let error = client
        .definition(&lib_rel, offset)
        .expect_err("persistent ContentModified surfaces");
    assert!(
        matches!(error, LspLiveError::RpcError { code: -32801, .. }),
        "unexpected error: {error:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "retry ignored the deadline"
    );
    client.shutdown().expect("content_modified_always shutdown");

    let mut config = LspClientConfig::new("rust");
    config.limits.request_timeout = Duration::from_secs(2);
    let error = LiveLspClient::spawn(config, &mock_trust("init_content_modified"), &root)
        .err()
        .expect("initialize is never replayed");
    assert!(
        matches!(error, LspLiveError::RpcError { code: -32801, .. }),
        "unexpected error: {error:?}"
    );
}
