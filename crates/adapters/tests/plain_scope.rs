#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "plain_scope/hidden.rs"]
mod hidden;

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Language, PlainScope, ReceiverKind, ReferenceKind};

fn call_scopes(language: Language, source: &str, name: &str) -> Vec<Option<PlainScope>> {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract fixture");
    extraction
        .references
        .into_iter()
        .filter(|reference| {
            reference.kind == ReferenceKind::Call
                && reference.receiver == ReceiverKind::None
                && (reference.name == name
                    || language == Language::Php && reference.name.eq_ignore_ascii_case(name))
        })
        .map(|reference| reference.plain_scope)
        .collect()
}

#[test]
fn rust_patterns_parse_errors_and_non_lexical_macros() {
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn c(o: Option<fn() -> i32>) { if let Some(helper) = o { helper(); } }\n",
            "helper",
        ),
        [None]
    );
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn c(o: Option<fn() -> i32>) { while let Some(helper) = o { helper(); } }\n",
            "helper",
        ),
        [None]
    );
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn c(o: Option<fn() -> i32>) { match o { Some(helper) => { helper(); } None => {} } }\n",
            "helper",
        ),
        [None]
    );
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn c() { let f = |helper: fn() -> i32| helper(); let _ = f; }\n",
            "helper",
        ),
        [None]
    );
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn c() { assert_eq!((|helper: fn() -> i32| helper())(helper), 1); }\n",
            "helper",
        ),
        [None]
    );
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn broken() { helper(); let = ; }\n",
            "helper",
        ),
        [None]
    );
    assert_eq!(
        call_scopes(
            Language::Rust,
            "fn helper() -> i32 { 1 }\nfn c() { ::helper(); }\n",
            "helper",
        ),
        [None]
    );
}

#[test]
fn script_rest_default_named_exprs_enums_and_outer_reassignment() {
    for (label, lang, source) in [
        (
            "default param",
            Language::JavaScript,
            "function helper() { return 1; }\nfunction c(helper = () => 2) { return helper(); }\n",
        ),
        (
            "rest param",
            Language::JavaScript,
            "function helper() { return 1; }\nfunction c(...helper) { return helper(); }\n",
        ),
        (
            "named fn expr",
            Language::JavaScript,
            "function helper() { return 1; }\nconst f = function helper() { return helper(); };\n",
        ),
        (
            "named class expr",
            Language::JavaScript,
            "function helper() { return 1; }\nconst C = class helper { m() { return helper(); } };\n",
        ),
        (
            "reassigned in other fn",
            Language::JavaScript,
            "function helper() { return 1; }\nfunction mutate() { helper = () => 2; }\nfunction c() { return helper(); }\n",
        ),
        (
            "ts enum",
            Language::TypeScript,
            "enum helper { A }\nfunction c() { return helper(); }\n",
        ),
        (
            "parse error on outermost node",
            Language::JavaScript,
            "function helper() { return 1; }\nfunction c() { const = ; return helper(); }\n",
        ),
    ] {
        assert_eq!(call_scopes(lang, source, "helper"), [None], "{label}");
    }
}

#[test]
fn python_walrus_with_match_nonlocal_and_class_body() {
    for (label, source) in [
        (
            "walrus",
            "def helper():\n    return 1\ndef c(f):\n    if (helper := f):\n        return helper()\n",
        ),
        (
            "with as",
            "def helper():\n    return 1\ndef c(ctx):\n    with ctx() as helper:\n        return helper()\n",
        ),
        (
            "match capture",
            "def helper():\n    return 1\ndef c(v):\n    match v:\n        case helper:\n            return helper()\n",
        ),
        (
            "nonlocal rebinding",
            "def outer():\n    def helper():\n        return 1\n    def mutate():\n        nonlocal helper\n        helper = lambda: 2\n    return helper()\n",
        ),
        (
            "del",
            "def helper():\n    return 1\ndel helper\ndef c():\n    return helper()\n",
        ),
        (
            "class body sees method as other binding",
            "def helper():\n    return 1\nclass S:\n    def helper(self):\n        return 2\n    x = helper()\n",
        ),
        (
            "single conditional def",
            "if True:\n    def helper():\n        return 1\ndef c():\n    return helper()\n",
        ),
    ] {
        assert_eq!(
            call_scopes(Language::Python, source, "helper"),
            [None],
            "{label}"
        );
    }
}

#[test]
fn go_bindings_and_package_scope() {
    for (label, source, expected) in [
        (
            "named result shadows",
            "package p\nfunc helper() int { return 1 }\nfunc c() (helper func() int) { return helper() }\n",
            None,
        ),
        (
            "receiver shadows",
            "package p\ntype T func() int\nfunc helper() int { return 1 }\nfunc (helper T) c() int { return helper() }\n",
            None,
        ),
        (
            "type switch alias shadows",
            "package p\nfunc helper() int { return 1 }\nfunc c(x any) { switch helper := x.(type) { default: helper() } }\n",
            None,
        ),
        (
            "select receive shadows",
            "package p\nfunc helper() int { return 1 }\nfunc c(ch chan func() int) { select { case helper := <-ch: helper() } }\n",
            None,
        ),
        (
            "import alias shadows",
            "package p\nimport helper \"fmt\"\nfunc c() { helper() }\n",
            None,
        ),
        (
            "var shadows package call",
            "package p\nvar helper = func() int { return 1 }\nfunc c() int { return helper() }\n",
            None,
        ),
        (
            "unbound gets package scope",
            "package p\nfunc c() int { return helper() }\n",
            Some(PlainScope::Package),
        ),
    ] {
        assert_eq!(
            call_scopes(Language::Go, source, "helper"),
            [expected],
            "{label}"
        );
    }
}

#[test]
fn php_grouped_use_function_alias_and_global_call() {
    for (label, source) in [
        (
            "use function alias",
            "<?php\nnamespace App;\nuse function Other\\other as helper;\nfunction c() { return helper(); }\n",
        ),
        (
            "grouped use function",
            "<?php\nnamespace App;\nuse function Other\\{foo, helper};\nfunction c() { return helper(); }\n",
        ),
        (
            "per-clause grouped use function",
            "<?php\nnamespace App;\nuse Other\\{function helper};\nfunction c() { return helper(); }\n",
        ),
        (
            "leading backslash global call in namespace",
            "<?php\nnamespace App;\nfunction helper() { return 1; }\nfunction c() { return \\helper(); }\n",
        ),
    ] {
        assert_eq!(
            call_scopes(Language::Php, source, "helper"),
            [None],
            "{label}"
        );
    }
}

#[test]
fn csharp_extractor_id_and_plain_scope_unchanged() {
    let extractor = extractor_for(Language::CSharp);
    assert_eq!(extractor.id().as_str(), "rhumbly.treesitter.csharp/23");
    assert_eq!(
        call_scopes(
            Language::CSharp,
            "class S { int Helper() => 1; int Caller() => Helper(); }",
            "Helper",
        ),
        [None]
    );
}

#[test]
fn a_guard_or_an_iterated_expression_is_not_part_of_the_pattern() {
    for source in [
        "fn helper(x: i32) -> bool { x > 1 }\nfn c(o: i32) { match o { x if helper(x) => {} _ => {} } }\n",
        "fn helper(x: i32) -> Vec<i32> { vec![x] }\nfn c() { for helper in helper(1) { drop(helper); } }\n",
    ] {
        assert_eq!(
            call_scopes(Language::Rust, source, "helper"),
            [Some(PlainScope::File)],
            "{source}"
        );
    }
}
