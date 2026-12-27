#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::lsp_live::{
    HierarchyDirection, LIVE_LSP_EXTRACTOR, LiveLspClient, LspClientConfig, LspServerPreset,
    ServerTrust,
};
use rhumbly_core::{Certainty, RelativePath};
use std::{fs, path::Path, time::Duration};
use tempfile::TempDir;

/// A busy CI machine can need far longer than an idle one. The tests end as soon as the server is ready.
const LOAD_TIMEOUT: Duration = Duration::from_secs(90);

fn approve_on_path(file: &RelativePath, root: &Path) -> Option<ServerTrust> {
    LspServerPreset::for_path(file)
        .approve(None, Vec::new(), root)
        .ok()
}

#[test]
fn real_rust_analyzer_hover_symbols_definition_and_diagnostics() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("src")).expect("mkdir src");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"rhumbly_lsp_probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");
    // The server runs with a cleared environment, so a rustup shim resolves the toolchain
    // from the project. Pin the probe to the repository toolchain, which ships
    // rust-analyzer, instead of relying on a rustup default (CI runners have none).
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .expect("copy rust-toolchain.toml");
    let lib_src = concat!(
        "pub trait Greeter { fn greet(&self) -> i32; }\n",
        "pub struct Hello;\n",
        "impl Greeter for Hello { fn greet(&self) -> i32 { 1 } }\n",
        "pub fn helper(x: i32) -> i32 { x + 1 }\n",
        "pub fn caller(g: &Hello) -> i32 {\n",
        "    let unused = 5;\n",
        "    helper(g.greet())\n",
        "}\n",
    );
    fs::write(root.join("src/lib.rs"), lib_src).expect("write src/lib.rs");

    let lib_rel = RelativePath::new("src/lib.rs").expect("rel");
    let Some(trust) = approve_on_path(&lib_rel, root) else {
        eprintln!("skipping real_rust_analyzer test: rust-analyzer not on PATH");
        return;
    };

    let mut config = LspClientConfig::new("rust");
    config.limits.request_timeout = LOAD_TIMEOUT;
    let mut client = LiveLspClient::spawn(config, &trust, root).expect("spawn rust-analyzer");
    assert!(client.is_alive());
    client
        .sync_document(&lib_rel, lib_src)
        .expect("sync_document");

    let call_offset = lib_src.find("helper(g").expect("call offset");

    // rust-analyzer loads Cargo metadata asynchronously after `initialized` and may
    // return `ContentModified` (-32801) or empty hover while indexing finishes.
    let deadline = std::time::Instant::now() + LOAD_TIMEOUT;
    let hover = loop {
        match client.hover(&lib_rel, call_offset) {
            Ok(res) if res.hover.is_some() => break res.hover.expect("checked some"),
            Ok(_)
            | Err(rhumbly_adapters::lsp_live::LspLiveError::RpcError { code: -32801, .. }) => {}
            other => {
                other.expect("hover failed unexpectedly");
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "rust-analyzer did not become ready within {LOAD_TIMEOUT:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(
        hover.text.contains("helper"),
        "unexpected hover: {}",
        hover.text
    );
    assert_eq!(hover.extractor, LIVE_LSP_EXTRACTOR);

    // A cold rust-analyzer can answer hover before document symbols are ready and
    // return an empty list; retry within the same readiness budget.
    let symbols = loop {
        let symbols = client.document_symbols(&lib_rel).expect("document_symbols");
        if !symbols.symbols.is_empty() || std::time::Instant::now() >= deadline {
            break symbols;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(
        symbols.symbols.iter().any(|s| s.name == "helper"),
        "expected helper symbol in {:?}",
        symbols.symbols
    );
    assert!(
        symbols.symbols.iter().any(|s| s.name == "caller"),
        "expected caller symbol in {:?}",
        symbols.symbols
    );

    let def = client
        .definition(&lib_rel, call_offset)
        .expect("definition");
    assert!(!def.locations.is_empty(), "expected definition location");
    assert_eq!(def.locations[0].path, Some(lib_rel.clone()));

    let diags = client.diagnostics(&lib_rel).expect("diagnostics");
    assert!(diags.source.is_some(), "expected diagnostic source");

    let helper_def_offset = lib_src.find("helper(x").expect("helper def");
    let ch = client
        .call_hierarchy(&lib_rel, helper_def_offset, HierarchyDirection::Incoming)
        .expect("rust-analyzer call_hierarchy");
    assert!(
        ch.incoming.iter().any(|c| c.item.name == "caller"),
        "expected caller in incoming call hierarchy: {ch:?}"
    );

    let ws_syms = client
        .workspace_symbols("helper")
        .expect("rust-analyzer workspace_symbols");
    assert!(
        ws_syms.symbols.iter().any(|s| s.name == "helper"),
        "expected helper in workspace_symbols: {ws_syms:?}"
    );

    let trait_offset = lib_src.find("Greeter {").expect("trait offset");
    let impls = client
        .implementation(&lib_rel, trait_offset)
        .expect("rust-analyzer implementation");
    assert!(!impls.locations.is_empty(), "expected trait impl");

    let param_offset = lib_src.find("g.greet").expect("param offset");
    let tdef = client
        .type_definition(&lib_rel, param_offset)
        .expect("rust-analyzer type_definition");
    assert!(!tdef.locations.is_empty(), "expected type_definition");

    let _ = client
        .workspace_diagnostics()
        .expect("rust-analyzer workspace_diagnostics");

    client.shutdown().expect("shutdown rust-analyzer");
}

#[test]
fn real_gopls_definition_references_hover_symbols_and_diagnostics() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    fs::write(root.join("go.mod"), "module example.com/probe\n\ngo 1.21\n").expect("write go.mod");
    let main_src = concat!(
        "package main\n\n",
        "type Greeter interface { Greet() int }\n",
        "type Hello struct{}\n",
        "func (Hello) Greet() int { return 1 }\n\n",
        "func helper(x int) int {\n",
        "\treturn x + 1\n",
        "}\n\n",
        "func main() {\n",
        "\tvar h Hello\n",
        "\t_ = helper(h.Greet())\n",
        "}\n",
    );
    fs::write(root.join("main.go"), main_src).expect("write main.go");

    let main_rel = RelativePath::new("main.go").expect("rel");
    let Some(trust) = approve_on_path(&main_rel, root) else {
        eprintln!("skipping real_gopls test: gopls not on PATH");
        return;
    };

    let mut config = LspClientConfig::new("go");
    config.limits.request_timeout = LOAD_TIMEOUT;
    let mut client = LiveLspClient::spawn(config, &trust, root).expect("spawn gopls");
    assert!(client.is_alive());
    client
        .sync_document(&main_rel, main_src)
        .expect("sync_document");

    let call_offset = main_src.find("helper(h").expect("call offset");

    let def = client
        .definition(&main_rel, call_offset)
        .expect("definition");
    assert_eq!(def.locations.len(), 1);
    assert_eq!(def.locations[0].path, Some(main_rel.clone()));
    assert_eq!(def.certainty, Certainty::Inferred);

    let refs = client
        .references(&main_rel, call_offset, true)
        .expect("references");
    assert!(refs.locations.len() >= 2, "expected def + call refs");

    let hover = client.hover(&main_rel, call_offset).expect("hover");
    let hover = hover.hover.expect("hover payload");
    assert!(
        hover.text.contains("helper"),
        "unexpected hover: {}",
        hover.text
    );

    let symbols = client
        .document_symbols(&main_rel)
        .expect("document_symbols");
    assert!(symbols.symbols.iter().any(|s| s.name == "helper"));
    assert!(symbols.symbols.iter().any(|s| s.name == "main"));

    let diags = client.diagnostics(&main_rel).expect("diagnostics");
    assert!(diags.source.is_some(), "expected diagnostic source");

    let helper_def_offset = main_src.find("helper(x").expect("helper def");
    let ch = client
        .call_hierarchy(&main_rel, helper_def_offset, HierarchyDirection::Incoming)
        .expect("gopls call_hierarchy");
    assert!(
        ch.incoming.iter().any(|c| c.item.name == "main"),
        "expected main in incoming call hierarchy: {ch:?}"
    );

    let ws_syms = client
        .workspace_symbols("helper")
        .expect("gopls workspace_symbols");
    assert!(
        ws_syms.symbols.iter().any(|s| s.name == "helper"),
        "expected helper in workspace_symbols: {ws_syms:?}"
    );

    let iface_offset = main_src.find("Greeter interface").expect("iface offset");
    let impls = client
        .implementation(&main_rel, iface_offset)
        .expect("gopls implementation");
    assert!(!impls.locations.is_empty(), "expected gopls impl");

    let var_offset = main_src.find("h.Greet").expect("var offset");
    let tdef = client
        .type_definition(&main_rel, var_offset)
        .expect("gopls type_definition");
    assert!(!tdef.locations.is_empty(), "expected gopls type_definition");

    let _ = client
        .workspace_diagnostics()
        .expect("gopls workspace_diagnostics");

    client.shutdown().expect("shutdown gopls");
}
