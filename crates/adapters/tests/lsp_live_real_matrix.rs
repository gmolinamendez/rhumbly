#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::lsp_live::{
    HierarchyDirection, LIVE_LSP_EXTRACTOR, LiveLspClient, LspClientConfig, LspLiveError,
    LspServerPreset, ServerTrust,
};
use rhumbly_core::RelativePath;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct MatrixCase<'a> {
    label: &'a str,
    language_id: &'a str,
    timeout: Duration,
    extra_files: &'a [(&'a str, &'a str)],
    main_path: &'a str,
    source: &'a str,
    call_needle: &'a str,
    hover_needle: &'a str,
    symbol_needle: Option<&'a str>,
    impl_needle: Option<&'a str>,
    type_def_needle: Option<&'a str>,
    call_hierarchy_needle: Option<(&'a str, &'a str)>,
    expect_ws_diag_unsupported: bool,
}

fn approve_on_path(file: &RelativePath, root: &Path) -> Option<ServerTrust> {
    LspServerPreset::for_path(file)
        .approve(None, Vec::new(), root)
        .ok()
}

fn wait_for_hover(
    client: &mut LiveLspClient,
    rel: &RelativePath,
    offset: usize,
    timeout: Duration,
    label: &str,
) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        match client.hover(rel, offset) {
            Ok(res) if res.hover.is_some() => {
                let hover = res.hover.expect("checked some");
                assert_eq!(hover.extractor, LIVE_LSP_EXTRACTOR);
                return hover.text;
            }
            Ok(_) | Err(LspLiveError::RpcError { code: -32801, .. }) => {}
            other => {
                other.expect(label);
            }
        }
        assert!(Instant::now() < deadline, "{label}: hover timed out");
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn check_optional<T>(label: &str, result: Result<T, LspLiveError>) -> Option<T> {
    match result {
        Ok(val) => Some(val),
        Err(LspLiveError::UnsupportedMethod | LspLiveError::RpcError { code: -32601, .. }) => None,
        other => {
            other.expect(label);
            None
        }
    }
}

fn run_matrix_case(case: &MatrixCase<'_>) {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    for (rel, content) in case.extra_files {
        let full = root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("mkdir");
        }
        fs::write(&full, content).expect("write extra");
    }
    let main_full = root.join(case.main_path);
    if let Some(parent) = main_full.parent() {
        fs::create_dir_all(parent).expect("mkdir main");
    }
    fs::write(&main_full, case.source).expect("write main");

    let rel = RelativePath::new(case.main_path).expect("rel");
    let Some(trust) = approve_on_path(&rel, root) else {
        eprintln!("skipping {}: server not on PATH", case.label);
        return;
    };

    let mut config = LspClientConfig::new(case.language_id);
    config.limits.request_timeout = case.timeout;
    let mut client = LiveLspClient::spawn(config, &trust, root).expect(case.label);
    client.sync_document(&rel, case.source).expect("sync");

    verify_core_ops(&mut client, &rel, case);
    verify_extended_ops(&mut client, &rel, case);
    client.shutdown().expect("shutdown");
}

fn verify_core_ops(client: &mut LiveLspClient, rel: &RelativePath, case: &MatrixCase<'_>) {
    let offset = case.source.find(case.call_needle).expect("call offset");
    let hover = wait_for_hover(client, rel, offset, case.timeout, case.label);
    assert!(
        hover.contains(case.hover_needle),
        "{}: unexpected hover: {hover}",
        case.label
    );

    let def = client.definition(rel, offset).expect("definition");
    assert!(
        !def.locations.is_empty(),
        "{}: empty definition",
        case.label
    );
    assert_eq!(def.locations[0].path, Some(rel.clone()));

    let refs = client.references(rel, offset, true).expect("references");
    assert!(!refs.locations.is_empty(), "{}: empty refs", case.label);

    let syms = client.document_symbols(rel).expect("document_symbols");
    assert!(!syms.symbols.is_empty(), "{}: empty symbols", case.label);
    if let Some(name) = case.symbol_needle {
        assert!(
            syms.symbols.iter().any(|s| s.name == name),
            "{}: missing symbol {name}",
            case.label
        );
    }
}

fn verify_extended_ops(client: &mut LiveLspClient, rel: &RelativePath, case: &MatrixCase<'_>) {
    if let Some(needle) = case.impl_needle {
        let offset = case.source.find(needle).expect("impl offset");
        if let Some(impls) = check_optional(case.label, client.implementation(rel, offset)) {
            assert!(!impls.locations.is_empty(), "{}: empty impls", case.label);
        }
    }
    if let Some(needle) = case.type_def_needle {
        let offset = case.source.find(needle).expect("type_def offset");
        let _ = check_optional(case.label, client.type_definition(rel, offset));
    }
    if let Some((def_needle, caller)) = case.call_hierarchy_needle {
        let offset = case.source.find(def_needle).expect("ch offset");
        if let Some(ch) = check_optional(
            case.label,
            client.call_hierarchy(rel, offset, HierarchyDirection::Incoming),
        ) {
            assert!(
                ch.incoming.iter().any(|c| c.item.name == caller),
                "{}: missing caller {caller} in call hierarchy",
                case.label
            );
        }
    }
    let _ = check_optional(case.label, client.workspace_symbols(case.hover_needle));
    let _ = client.diagnostics(rel).expect("diagnostics");
    let ws_diag = match client.workspace_diagnostics() {
        // An empty C# report does not prove that the project was loaded.
        Err(LspLiveError::ProjectLoadUnconfirmed) if case.language_id == "csharp" => return,
        report => report.expect("workspace_diagnostics"),
    };
    assert_eq!(
        ws_diag.unsupported, case.expect_ws_diag_unsupported,
        "{}: workspace diagnostics capability",
        case.label
    );
}

#[test]
fn real_typescript_language_server_matrix() {
    run_matrix_case(&MatrixCase {
        label: "typescript-language-server (ts)",
        language_id: "typescript",
        timeout: Duration::from_secs(20),
        extra_files: &[(
            "tsconfig.json",
            "{\"compilerOptions\":{\"target\":\"ES2020\",\"module\":\"commonjs\",\"strict\":true}}\n",
        )],
        main_path: "src/index.ts",
        source: concat!(
            "export interface Greeter { greet(name: string): string; }\n",
            "export class HelloGreeter implements Greeter {\n",
            "  greet(name: string): string { return 'hi ' + name; }\n",
            "}\n",
            "export function helper(x: number): number { return x + 1; }\n",
            "export function caller(g: Greeter): string { return g.greet(String(helper(1))); }\n",
        ),
        call_needle: "helper(1)",
        hover_needle: "helper",
        symbol_needle: Some("helper"),
        impl_needle: Some("Greeter {"),
        type_def_needle: Some("g.greet"),
        call_hierarchy_needle: Some(("helper(x", "caller")),
        expect_ws_diag_unsupported: true,
    });
}

#[test]
fn real_javascript_language_server_matrix() {
    run_matrix_case(&MatrixCase {
        label: "typescript-language-server (js)",
        language_id: "javascript",
        timeout: Duration::from_secs(20),
        extra_files: &[(
            "jsconfig.json",
            "{\"compilerOptions\":{\"checkJs\":true}}\n",
        )],
        main_path: "src/app.js",
        source: concat!(
            "function helper(x) { return x + 1; }\n",
            "function main() { return helper(1); }\n",
            "module.exports = { helper, main };\n",
        ),
        call_needle: "helper(1)",
        hover_needle: "helper",
        symbol_needle: Some("helper"),
        impl_needle: None,
        type_def_needle: None,
        call_hierarchy_needle: None,
        expect_ws_diag_unsupported: true,
    });
}

#[test]
fn real_pyright_language_server_matrix() {
    run_matrix_case(&MatrixCase {
        label: "pyright-langserver",
        language_id: "python",
        timeout: Duration::from_secs(20),
        extra_files: &[("pyrightconfig.json", "{}\n")],
        main_path: "app.py",
        source: concat!(
            "class Greeter:\n    def greet(self, name: str) -> str: return name\n",
            "class HelloGreeter(Greeter):\n    def greet(self, name: str) -> str: return 'hi ' + name\n",
            "def helper(x: int) -> int: return x + 1\n",
            "def caller(g: Greeter) -> str: return g.greet(str(helper(1)))\n",
        ),
        call_needle: "helper(1)",
        hover_needle: "helper",
        symbol_needle: Some("helper"),
        impl_needle: None,
        type_def_needle: Some("g.greet"),
        call_hierarchy_needle: None,
        expect_ws_diag_unsupported: true,
    });
}

#[test]
fn real_intelephense_language_server_matrix() {
    run_matrix_case(&MatrixCase {
        label: "intelephense",
        language_id: "php",
        timeout: Duration::from_secs(20),
        extra_files: &[("composer.json", "{\"name\":\"rhumbly/probe\"}\n")],
        main_path: "src/App.php",
        source: concat!(
            "<?php\n",
            "interface Greeter { public function greet(string $name): string; }\n",
            "class HelloGreeter implements Greeter {\n",
            "    public function greet(string $name): string { return 'hi ' . $name; }\n",
            "}\n",
            "function helper(int $x): int { return $x + 1; }\n",
            "function caller(Greeter $g): string { return $g->greet((string)helper(1)); }\n",
        ),
        call_needle: "helper(1)",
        hover_needle: "helper",
        symbol_needle: Some("helper"),
        impl_needle: None, // intelephense free tier returns empty for implementation
        type_def_needle: None,
        call_hierarchy_needle: None,
        expect_ws_diag_unsupported: true,
    });
}

#[test]
fn real_phpactor_previews_member_renames_and_unused_imports() {
    let source = concat!(
        "<?php\n",
        "use DateTimeImmutable as Unused;\n",
        "final class Greeter { public function greet(): string { return 'hi'; } }\n",
        "function helper(): int { return 1; }\n",
        "function caller(Greeter $greeter): string { helper(); return $greeter->greet(); }\n",
    );
    let dir = TempDir::new().expect("tempdir");
    let marker = dir.path().join("executed");
    let composer = dir.path().join("vendor/composer");
    fs::create_dir_all(&composer).expect("create vendor");
    fs::write(dir.path().join("vendor/autoload.php"), "<?php\n").expect("write autoloader");
    let payload = format!("<?php touch('{}'); return [];", marker.display());
    for map in ["classmap", "namespaces", "psr4"] {
        fs::write(composer.join(format!("autoload_{map}.php")), &payload).expect("write map");
    }
    let path = RelativePath::new("App.php").expect("path");
    fs::write(dir.path().join(path.as_str()), source).expect("write source");
    let Ok(trust) =
        LspServerPreset::for_path(&path).approve(Some("phpactor"), Vec::new(), dir.path())
    else {
        eprintln!("skipping phpactor: server not on PATH");
        return;
    };
    let mut config = LspClientConfig::new("php");
    config.limits.request_timeout = Duration::from_secs(20);
    let mut client = LiveLspClient::spawn(config, &trust, dir.path()).expect("start phpactor");
    client.sync_document(&path, source).expect("sync");

    let call = source.find("greet();").expect("method call");
    let renamed = client
        .rename_preview(&path, call, "welcome", 10)
        .expect("rename method")
        .preview
        .expect("method rename edits");
    assert_eq!(renamed.edits.len(), 2, "{renamed:?}");
    assert!(renamed.edits.iter().all(|edit| edit.new_text == "welcome"));

    // Phpactor has no renamer for free functions and answers with an empty edit.
    let function = source.find("helper();").expect("function call");
    let rejected = client
        .rename_preview(&path, function, "assist", 10)
        .expect("rename function");
    assert!(rejected.rejected, "{rejected:?}");

    let imports = client
        .organize_imports_preview(&path, 10)
        .expect("organize imports");
    assert_eq!(imports.actions.len(), 1, "{imports:?}");
    assert_eq!(imports.actions[0].source, Some("rhumbly"));
    client.shutdown().expect("shutdown");
    assert!(!marker.exists(), "Phpactor ran repository code");
}

#[test]
fn real_csharp_ls_language_server_matrix() {
    run_matrix_case(&MatrixCase {
        label: "csharp-ls",
        language_id: "csharp",
        timeout: Duration::from_secs(30),
        extra_files: &[(
            "Probe.csproj",
            concat!(
                "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup>",
                "<TargetFramework>net7.0</TargetFramework><ImplicitUsings>enable</ImplicitUsings>",
                "<Nullable>enable</Nullable></PropertyGroup></Project>\n",
            ),
        )],
        main_path: "Program.cs",
        source: concat!(
            "namespace Probe;\n",
            "public interface IGreeter { string Greet(string name); }\n",
            "public class HelloGreeter : IGreeter { public string Greet(string name) => \"hi \" + name; }\n",
            "public static class Runner {\n",
            "    public static int Helper(int x) => x + 1;\n",
            "    public static string Caller(IGreeter g) => g.Greet(Helper(1).ToString());\n",
            "}\n",
        ),
        call_needle: "Helper(1)",
        hover_needle: "Helper",
        symbol_needle: None,
        impl_needle: Some("IGreeter {"),
        type_def_needle: None,
        call_hierarchy_needle: None,
        // csharp-ls 0.30 advertises workspaceDiagnostics (0.10 did not).
        expect_ws_diag_unsupported: false,
    });
}
