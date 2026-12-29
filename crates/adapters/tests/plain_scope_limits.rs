#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Language, PlainScope};

/// Tests run without optimization, and next to other builds in CI. Five times the default limit
/// leaves room for that and still stops work that grows with the square of the file. The same
/// inputs take about twice as long on Windows: the slowest needs 16 s there, so 20 s would be too
/// little margin.
fn limits() -> ExtractLimits {
    let default = ExtractLimits::default();
    ExtractLimits {
        timeout: default.timeout * if cfg!(windows) { 20 } else { 5 },
        ..default
    }
}

fn extract_keeps_symbol(language: Language, source: &str, symbol: &str) {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &limits())
        .expect("extraction must succeed without timeout or crash");
    assert!(
        extraction.symbols.iter().any(|item| item.name == symbol),
        "expected symbol {symbol:?} to survive extraction"
    );
}

#[test]
fn deeply_nested_patterns_and_imports_do_not_overflow_stack() {
    let depth = 100_000;
    let js_var = format!(
        "function keep() {{ return 1; }}\nvar {}x{} = 1;\n",
        "[".repeat(depth),
        "]".repeat(depth)
    );
    extract_keeps_symbol(Language::JavaScript, &js_var, "keep");

    let js_assign = format!(
        "function keep() {{ return 1; }}\n{}x{} = 1;\n",
        "[".repeat(depth),
        "]".repeat(depth)
    );
    extract_keeps_symbol(Language::JavaScript, &js_assign, "keep");

    let py_assign = format!(
        "def keep():\n    return 1\n{}x{} = 1\n",
        "(".repeat(depth),
        ",)".repeat(depth)
    );
    extract_keeps_symbol(Language::Python, &py_assign, "keep");

    let rust_let = format!(
        "fn keep() {{}}\nfn host() {{ let {}x{} = 1; }}\n",
        "(".repeat(depth),
        ",)".repeat(depth)
    );
    extract_keeps_symbol(Language::Rust, &rust_let, "keep");

    let rust_use = format!(
        "fn keep() {{}}\nuse {}x{};\n",
        "a::{".repeat(depth),
        "}".repeat(depth)
    );
    extract_keeps_symbol(Language::Rust, &rust_use, "keep");
}

#[test]
fn minified_bundle_heavy_assignments_and_nested_blocks_do_not_time_out() {
    // Every block binds and calls one name: comparing each call with each binding takes
    // 6,400,000,000 steps.
    let bundle = format!(
        "function keep(){{return 1;}}\n{}",
        "{let e;e()}".repeat(80_000)
    );
    extract_keeps_symbol(Language::JavaScript, &bundle, "keep");

    let mut assigns = String::with_capacity(450_000);
    assigns.push_str("function keep(){return 1;}\n");
    for _ in 0..60_000 {
        assigns.push_str("e=e(1);");
    }
    extract_keeps_symbol(Language::JavaScript, &assigns, "keep");

    let mut nested = String::with_capacity(450_000);
    nested.push_str("function keep(){return 1;}\n");
    for _ in 0..40_000 {
        nested.push_str("{let x=1;");
    }
    for _ in 0..40_000 {
        nested.push('}');
    }
    extract_keeps_symbol(Language::JavaScript, &nested, "keep");
}

#[test]
fn many_sibling_scopes_do_not_use_up_the_allowance() {
    let source = format!(
        "def keep():\n    pass\n{}{}def run():\n    keep()\n",
        "x = lambda: 1\n".repeat(20_000),
        "keep()\n".repeat(500)
    );
    let extraction = extractor_for(Language::Python)
        .extract(source.as_bytes(), &limits())
        .expect("extract");
    assert_eq!(extraction.references.len(), 501);
    assert!(
        extraction
            .references
            .iter()
            .all(|call| call.plain_scope == Some(PlainScope::File))
    );
}
