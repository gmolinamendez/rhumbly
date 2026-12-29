use super::*;
use rhumbly_adapters::lsp_live::{HierarchyDirection, LspDiagnosticOrigin, LspDiagnosticSeverity};

pub(super) fn call_hierarchy_directions_and_certainty() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let impl_rel = RelativePath::new("src/impls.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let offset = lib_src.find("target() {}").expect("target def");

    let mut client =
        LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
            .expect("spawn normal lsp");
    client.did_open(&lib_rel, &lib_src).expect("did_open");

    let incoming = client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Incoming)
        .expect("incoming call hierarchy");
    assert_eq!(incoming.items.len(), 1);
    assert_eq!(incoming.items[0].name, "target");
    assert_eq!(incoming.items[0].location.path, Some(lib_rel.clone()));
    assert_eq!(incoming.incoming.len(), 2);
    assert!(incoming.outgoing.is_empty());
    assert_eq!(incoming.certainty, Certainty::Candidate);
    assert_eq!(incoming.incoming[0].certainty, Certainty::Candidate);
    assert!(!incoming.incoming[0].call_sites.is_empty());
    assert_eq!(
        incoming.incoming[0].call_sites[0].certainty,
        Certainty::Candidate
    );

    let outgoing = client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Outgoing)
        .expect("outgoing call hierarchy");
    assert!(outgoing.incoming.is_empty());
    assert_eq!(outgoing.outgoing.len(), 1);
    assert_eq!(outgoing.outgoing[0].item.name, "Impl");
    assert_eq!(outgoing.outgoing[0].item.location.path, Some(impl_rel));
    assert_eq!(outgoing.outgoing[0].certainty, Certainty::Inferred);
    assert_eq!(outgoing.certainty, Certainty::Inferred);
    assert_eq!(outgoing.outgoing[0].call_sites.len(), 1);

    let both = client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Both)
        .expect("both call hierarchy");
    assert_eq!(both.incoming.len(), 2);
    assert_eq!(both.outgoing.len(), 1);
    assert_eq!(both.certainty, Certainty::Candidate);

    // Invalid direction for call hierarchy fails cleanly.
    let err = client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Subtypes)
        .expect_err("subtypes invalid for call hierarchy");
    assert!(matches!(err, LspLiveError::Protocol(_)));

    // Truncation bound.
    client.shutdown().expect("shutdown");

    let mut capped = LspClientConfig::new("rust");
    capped.limits.max_targets = 1;
    let mut capped_client =
        LiveLspClient::spawn(capped, &mock_trust("normal"), &root).expect("spawn capped");
    let res = capped_client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Both)
        .expect("capped call hierarchy");
    assert!(res.truncated);
    assert!(res.incoming.len() + res.outgoing.len() <= 1);
    capped_client.shutdown().expect("shutdown");
}

pub(super) fn type_hierarchy_subtypes_always_candidate() {
    let (_outer, root, _) = setup_workspace();
    let impl_rel = RelativePath::new("src/impls.rs").expect("rel");
    let impl_src = fs::read_to_string(root.join("src/impls.rs")).expect("read impls");
    let offset = impl_src.find("Impl").expect("Impl");

    let mut client =
        LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
            .expect("spawn normal lsp");

    let sup = client
        .type_hierarchy(&impl_rel, offset, HierarchyDirection::Supertypes)
        .expect("supertypes");
    assert_eq!(sup.supertypes.len(), 1);
    assert!(sup.subtypes.is_empty());
    assert_eq!(sup.supertypes[0].location.certainty, Certainty::Inferred);
    assert_eq!(sup.certainty, Certainty::Inferred);

    // Even with a single subtype, certainty MUST be Candidate (never VerifiedStatic).
    let sub = client
        .type_hierarchy(&impl_rel, offset, HierarchyDirection::Subtypes)
        .expect("subtypes");
    assert!(sub.supertypes.is_empty());
    assert_eq!(sub.subtypes.len(), 1);
    assert_eq!(sub.subtypes[0].location.certainty, Certainty::Candidate);
    assert_eq!(sub.certainty, Certainty::Candidate);

    let both = client
        .type_hierarchy(&impl_rel, offset, HierarchyDirection::Both)
        .expect("both type hierarchy");
    assert_eq!(both.supertypes.len(), 1);
    assert_eq!(both.subtypes.len(), 1);
    assert_eq!(both.certainty, Certainty::Candidate);

    client.shutdown().expect("shutdown");
}

pub(super) fn workspace_symbols_and_diagnostics_with_fallback() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");

    let mut client =
        LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
            .expect("spawn normal lsp");

    let syms = client
        .workspace_symbols("target")
        .expect("workspace symbols");
    assert_eq!(syms.symbols.len(), 2);
    assert_eq!(syms.rejected_targets, 1);
    assert!(!syms.truncated);
    assert_eq!(syms.symbols[0].name, "Impl");
    assert_eq!(
        syms.symbols[0].location.path,
        Some(RelativePath::new("src/impls.rs").expect("rel"))
    );
    assert_eq!(syms.symbols[1].name, "target");
    assert_eq!(syms.symbols[1].location.path, Some(lib_rel.clone()));
    assert!(!syms.symbols[0].location.external);

    let diags = client
        .workspace_diagnostics()
        .expect("workspace diagnostics");
    assert_eq!(diags.source, Some(LspDiagnosticOrigin::Pull));
    assert!(!diags.unsupported);
    assert_eq!(diags.diagnostics.len(), 2);
    assert_eq!(diags.rejected_diagnostics, 1);
    assert_eq!(
        diags.diagnostics[0].severity,
        LspDiagnosticSeverity::Warning
    );
    assert_eq!(diags.diagnostics[1].severity, LspDiagnosticSeverity::Error);
    client.shutdown().expect("shutdown");

    // Server returns -32601 -> clean empty result with source: None.
    let mut unsup = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("ws_diag_unsupported"),
        &root,
    )
    .expect("spawn unsupported ws diag");
    let empty = unsup
        .workspace_diagnostics()
        .expect("-32601 must return clean empty result");
    assert_eq!(empty.source, None);
    assert!(empty.diagnostics.is_empty());
    assert_eq!(empty.rejected_diagnostics, 0);
    assert!(!empty.truncated);
    assert!(empty.unsupported);
    unsup.shutdown().expect("shutdown");

    // Server advertises capabilities without diagnosticProvider.workspaceDiagnostics
    // -> must return unsupported: true without sending workspace/diagnostic.
    let mut no_cap = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("ws_diag_no_capability"),
        &root,
    )
    .expect("spawn no-cap ws diag");
    let skipped = no_cap
        .workspace_diagnostics()
        .expect("missing capability must return unsupported without RPC");
    assert_eq!(skipped.source, None);
    assert!(skipped.diagnostics.is_empty());
    assert!(skipped.unsupported);
    no_cap.shutdown().expect("shutdown");
}

pub(super) fn external_target_mode_gating_and_read_only_grounding() {
    let (_outer, root, outside) = setup_workspace();
    let outside_canon = fs::canonicalize(&outside).expect("canon outside");
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let line3_offset = lib_src.find("mixed()").expect("mixed");

    // Default (allow_external_targets = false): outside targets rejected.
    let mut default_client =
        LiveLspClient::spawn(LspClientConfig::new("rust"), &mock_trust("normal"), &root)
            .expect("spawn default");
    let ws_default = default_client
        .workspace_symbols("target")
        .expect("ws default");
    assert_eq!(ws_default.symbols.len(), 2);
    assert_eq!(ws_default.rejected_targets, 1);
    // Verify backward-compatible JSON omits external/external_path when false.
    let json_val = serde_json::to_value(&ws_default.symbols[0]).expect("serialize");
    assert!(json_val.get("external").is_none());
    assert!(json_val.get("external_path").is_none());
    default_client.shutdown().expect("shutdown");

    // Opt-in (allow_external_targets = true): outside.rs grounded read-only with external: true.
    let mut ext_cfg = LspClientConfig::new("rust");
    ext_cfg.allow_external_targets = true;
    let mut ext_client =
        LiveLspClient::spawn(ext_cfg, &mock_trust("normal"), &root).expect("spawn external");

    let ws_ext = ext_client.workspace_symbols("target").expect("ws external");
    assert_eq!(ws_ext.symbols.len(), 3);
    assert_eq!(ws_ext.rejected_targets, 0);
    let ext_sym = ws_ext
        .symbols
        .iter()
        .find(|s| s.location.external)
        .expect("external workspace symbol");
    assert_eq!(ext_sym.name, "secret");
    assert!(ext_sym.location.path.is_none());
    assert_eq!(
        ext_sym.location.external_path.as_deref(),
        Some(
            rhumbly_core::simplified(&outside_canon)
                .to_string_lossy()
                .as_ref()
        )
    );
    let ext_json = serde_json::to_value(ext_sym).expect("serialize external");
    assert_eq!(ext_json["external"], true);

    let diag_ext = ext_client
        .workspace_diagnostics()
        .expect("ws diag external");
    assert_eq!(diag_ext.diagnostics.len(), 3);
    assert_eq!(diag_ext.rejected_diagnostics, 0);
    assert!(diag_ext.diagnostics.iter().any(|d| d.location.external));

    // Also verify navigation with external + forbidden symlink inside workspace:
    // internal symlink `src/escape.rs` stays rejected even with allow_external_targets = true,
    // while direct external regular file URI is grounded.
    let def_ext = ext_client
        .definition(&lib_rel, line3_offset)
        .expect("mixed definition with external");
    assert!(def_ext.locations.iter().any(|l| l.external));
    ext_client.shutdown().expect("shutdown");
}

pub(super) fn hierarchy_fanout_budget_and_shared_deadline() {
    let (_outer, root, _) = setup_workspace();
    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).expect("read lib");
    let offset = lib_src.find("target() {}").expect("target def");

    // 1. >16 prepared items capped at MAX_PREPARED_ITEMS (16) and marked truncated.
    let mut fanout_client = LiveLspClient::spawn(
        LspClientConfig::new("rust"),
        &mock_trust("fanout_cap"),
        &root,
    )
    .expect("spawn fanout_cap");
    let res = fanout_client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Incoming)
        .expect("fanout capped call hierarchy");
    assert!(res.truncated);
    let log = fs::read_to_string(root.join("fanout.log")).expect("read fanout.log");
    assert_eq!(log.lines().count(), 16);
    fanout_client.shutdown().expect("shutdown");

    // 2. Second direction (outgoingCalls / subtypes) skipped once max_targets is reached.
    let mut capped = LspClientConfig::new("rust");
    capped.limits.max_targets = 1;
    let mut budget_client =
        LiveLspClient::spawn(capped, &mock_trust("budget_stops_second_dir"), &root)
            .expect("spawn budget_stops_second_dir");
    let call_res = budget_client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Both)
        .expect("call hierarchy budget stop");
    assert!(call_res.truncated);
    assert_eq!(call_res.incoming.len(), 1);
    assert!(call_res.outgoing.is_empty());

    let impl_rel = RelativePath::new("src/impls.rs").expect("rel");
    let impl_src = fs::read_to_string(root.join("src/impls.rs")).expect("read impls");
    let impl_offset = impl_src.find("Impl").expect("Impl");
    let type_res = budget_client
        .type_hierarchy(&impl_rel, impl_offset, HierarchyDirection::Both)
        .expect("type hierarchy budget stop");
    assert!(type_res.truncated);
    assert_eq!(type_res.supertypes.len(), 1);
    assert!(type_res.subtypes.is_empty());
    budget_client.shutdown().expect("shutdown");

    // 3. Shared deadline bounds total time across prepare + incoming + outgoing.
    let mut slow_cfg = LspClientConfig::new("rust");
    slow_cfg.limits.request_timeout = Duration::from_millis(160);
    let mut slow_client = LiveLspClient::spawn(slow_cfg, &mock_trust("hierarchy_slow"), &root)
        .expect("spawn hierarchy_slow");
    let started = Instant::now();
    let err = slow_client
        .call_hierarchy(&lib_rel, offset, HierarchyDirection::Both)
        .expect_err("cumulative slow hierarchy RPCs must share one deadline");
    assert!(matches!(err, LspLiveError::Timeout));
    assert!(
        started.elapsed() < Duration::from_millis(400),
        "shared deadline took too long: {:?}",
        started.elapsed()
    );
}

pub(super) fn mock_response(
    mode: &str,
    method: &str,
    id: Value,
    root: &Path,
    params: &Value,
) -> Value {
    let lib_uri = file_uri(root, "src/lib.rs");
    let impl_uri = file_uri(root, "src/impls.rs");
    let outside_path = root.parent().expect("parent").join("outside.rs");
    let outside_uri = path_to_file_uri(&outside_path, None).expect("outside uri");
    let lib_range_target =
        json!({"start":{"line":1,"character":7},"end":{"line":1,"character":13}});
    let lib_range_caller =
        json!({"start":{"line":2,"character":7},"end":{"line":2,"character":13}});
    let lib_range_call = json!({"start":{"line":2,"character":27},"end":{"line":2,"character":33}});
    let lib_range_mixed_call =
        json!({"start":{"line":3,"character":17},"end":{"line":3,"character":23}});
    let impl_range = json!({"start":{"line":0,"character":11},"end":{"line":0,"character":15}});
    let outside_range = json!({"start":{"line":0,"character":7},"end":{"line":0,"character":13}});

    if method == "workspace/diagnostic" && mode == "ws_diag_unsupported" {
        return json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"not supported"}});
    }
    if method == "workspace/diagnostic" && mode == "ws_diag_no_capability" {
        return json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"workspace/diagnostic must not be called"}});
    }
    if mode == "hierarchy_slow"
        && matches!(
            method,
            "textDocument/prepareCallHierarchy"
                | "callHierarchy/incomingCalls"
                | "callHierarchy/outgoingCalls"
        )
    {
        thread::sleep(Duration::from_millis(100));
    }
    if mode == "fanout_cap" {
        if method == "textDocument/prepareCallHierarchy" {
            let items: Vec<Value> = (0..20)
                .map(|idx| {
                    json!({
                        "name": format!("target_{idx}"),
                        "kind": 12,
                        "uri": lib_uri,
                        "range": lib_range_target,
                        "selectionRange": lib_range_target,
                        "data": {"id": idx}
                    })
                })
                .collect();
            return json!({"jsonrpc": "2.0", "id": id, "result": items});
        }
        if method == "callHierarchy/incomingCalls" {
            let log_path = root.join("fanout.log");
            let prev = fs::read_to_string(&log_path).unwrap_or_default();
            fs::write(&log_path, format!("{prev}incoming\n")).expect("write fanout log");
            return json!({"jsonrpc": "2.0", "id": id, "result": []});
        }
    }
    if mode == "budget_stops_second_dir" {
        assert!(
            !matches!(
                method,
                "callHierarchy/outgoingCalls" | "typeHierarchy/subtypes"
            ),
            "second direction {method} must be skipped once max_targets is reached"
        );
    }

    let result = match method {
        "textDocument/prepareCallHierarchy" => json!([{
            "name": "target",
            "kind": 12,
            "detail": "pub fn target()",
            "uri": lib_uri,
            "range": lib_range_target,
            "selectionRange": lib_range_target,
            "data": {"id": 1}
        }]),
        "callHierarchy/incomingCalls" => {
            assert_eq!(params["item"]["data"]["id"], 1);
            json!([
                {
                    "from": {
                        "name": "caller",
                        "kind": 12,
                        "uri": lib_uri,
                        "range": lib_range_caller,
                        "selectionRange": lib_range_caller
                    },
                    "fromRanges": [lib_range_call]
                },
                {
                    "from": {
                        "name": "mixed",
                        "kind": 12,
                        "uri": lib_uri,
                        "range": {"start":{"line":3,"character":7},"end":{"line":3,"character":12}},
                        "selectionRange": {"start":{"line":3,"character":7},"end":{"line":3,"character":12}}
                    },
                    "fromRanges": [lib_range_mixed_call]
                }
            ])
        }
        "callHierarchy/outgoingCalls" => json!([{
            "to": {
                "name": "Impl",
                "kind": 23,
                "uri": impl_uri,
                "range": impl_range,
                "selectionRange": impl_range
            },
            "fromRanges": [lib_range_target]
        }]),
        "textDocument/prepareTypeHierarchy" => json!([{
            "name": "Impl",
            "kind": 23,
            "uri": impl_uri,
            "range": impl_range,
            "selectionRange": impl_range,
            "data": {"typeId": 7}
        }]),
        "typeHierarchy/supertypes" => {
            assert_eq!(params["item"]["data"]["typeId"], 7);
            json!([{
                "name": "Base",
                "kind": 11,
                "uri": lib_uri,
                "range": lib_range_target,
                "selectionRange": lib_range_target
            }])
        }
        "typeHierarchy/subtypes" => json!([{
            "name": "SubImpl",
            "kind": 23,
            "uri": impl_uri,
            "range": impl_range,
            "selectionRange": impl_range
        }]),
        "workspace/symbol" => {
            assert_eq!(params["query"], "target");
            json!([
                {
                    "name": "target",
                    "kind": 12,
                    "containerName": "lib",
                    "location": {"uri": lib_uri, "range": lib_range_target}
                },
                {
                    "name": "Impl",
                    "kind": 23,
                    "location": {"uri": impl_uri}
                },
                {
                    "name": "secret",
                    "kind": 12,
                    "location": {"uri": outside_uri, "range": outside_range}
                }
            ])
        }
        "workspace/diagnostic" => json!({
            "items": [
                {
                    "kind": "full",
                    "uri": lib_uri,
                    "items": [{"range": lib_range_call, "severity": 1, "message": "ws err", "code": "E1"}]
                },
                {
                    "kind": "unchanged",
                    "uri": lib_uri
                },
                {
                    "kind": "full",
                    "uri": impl_uri,
                    "items": [{"range": impl_range, "severity": 2, "message": "ws warn"}]
                },
                {
                    "kind": "full",
                    "uri": outside_uri,
                    "items": [{"range": outside_range, "severity": 3, "message": "ext info"}]
                }
            ]
        }),
        _ => Value::Null,
    };
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}
