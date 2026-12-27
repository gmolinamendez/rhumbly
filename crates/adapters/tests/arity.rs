#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, Language};

fn extract(language: Language, source: &str) -> Extraction {
    extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("fixture extraction")
}

#[test]
fn csharp_records_constructors_locals_and_extension_parameter_counts() {
    let result = extract(
        Language::CSharp,
        "
class Widget { public Widget(int first, int second = 0) {} }
static class Extensions {
    static void Run(this Widget widget, int count = 0, params int[] rest) {}
    static void ArrayExtension(this int[] items, int limit) {}
    static void Outer() {
        void Local(int first, int second = 0) {}
        Local(first: 1);
        var widget = new Widget(1, 2);
    }
}",
    );
    for (name, min, max) in [
        ("Widget", Some(1), Some(2)),
        ("Run", Some(1), None),
        ("ArrayExtension", None, None),
        ("Outer", Some(0), Some(0)),
        ("Local", Some(1), Some(2)),
    ] {
        let symbol = result
            .symbols
            .iter()
            .find(|symbol| symbol.name == name && symbol.kind != rhumbly_core::SymbolKind::Class)
            .expect("callable");
        assert_eq!((symbol.param_min, symbol.param_max), (min, max), "{name}");
    }
    assert_eq!(
        result
            .references
            .iter()
            .map(|row| (row.name.as_str(), row.argument_count))
            .collect::<Vec<_>>(),
        [("Local", None), ("Widget", Some(2))],
    );
}

#[test]
fn php_records_promoted_constructor_defaults_variadics_and_unpacking() {
    let result = extract(
        Language::Php,
        "<?php
class Widget { function __construct(public int $first, $second = 0, ...$rest) {} }
function ping($first = 0) {}
ping(first: 1);
ping(...$args);
new Widget;
new Widget(1, 2);",
    );
    for (name, counts) in [
        ("__construct", (Some(1), None)),
        ("ping", (Some(0), Some(1))),
    ] {
        let symbol = result
            .symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .expect("callable");
        assert_eq!((symbol.param_min, symbol.param_max), counts);
    }
    assert_eq!(
        result
            .references
            .iter()
            .map(|row| (row.name.as_str(), row.argument_count))
            .collect::<Vec<_>>(),
        [
            ("ping", Some(1)),
            ("ping", None),
            ("Widget", Some(0)),
            ("Widget", Some(2))
        ],
    );
}

#[test]
fn csharp_unusable_argument_counts_are_unknown() {
    let result = extract(
        Language::CSharp,
        "
class Owner {
    void Run(dynamic receiver) {
        receiver.Ping();
        WithArglist(__arglist(1, 2));
        Bad(1, , 3);
    }
}",
    );
    for name in ["Ping", "WithArglist", "Bad"] {
        let row = result
            .references
            .iter()
            .find(|row| row.name == name)
            .expect("call");
        assert_eq!(row.argument_count, None, "{name}");
    }
}

#[test]
fn csharp_only_counts_positional_arguments_in_the_outer_list() {
    let result = extract(
        Language::CSharp,
        r#"
class C {
    void Caller(C x, ref int a, out int b, in int c) {
        x?.Named<string>(@value: 1);
        var item = new Widget(value: 1) { Value = 2 };
        Outer(Inner(value: 1));
        Ternary(true ? 1 : 2);
        Text("name: value");
        Comment(/* name: value */ 42);
        Positional(ref a, out b, in c);
    }
}"#,
    );
    assert_eq!(
        result
            .references
            .iter()
            .map(|row| (row.name.as_str(), row.argument_count))
            .collect::<Vec<_>>(),
        [
            ("Named", None),
            ("Widget", None),
            ("Outer", Some(1)),
            ("Inner", None),
            ("Ternary", Some(1)),
            ("Text", Some(1)),
            ("Comment", Some(1)),
            ("Positional", Some(3)),
        ]
    );
}

#[test]
fn rust_extraction_leaves_arity_unknown() {
    let result = extract(Language::Rust, "fn go(x: i32) { go(1); }");
    assert_eq!(
        (result.symbols[0].param_min, result.symbols[0].param_max),
        (None, None)
    );
    assert_eq!(result.references[0].argument_count, None);
}

#[test]
fn csharp_parameter_attributes_and_arglist_leave_arity_unknown() {
    let result = extract(
        Language::CSharp,
        r#"
class Example {
    void Varargs(int required, __arglist) {}
    void Optional(int required, [Optional] int optional) {}
    void Defaulted([DefaultParameterValue(1)] int value) {}
    void CallerInfo([CallerMemberName] string caller = "") {}
    void Spread([MyAttribute] params int[] values) {}
    void Positional(ref int a, out int b, in int c) { b = 0; }
}"#,
    );
    for name in ["Varargs", "Optional", "Defaulted", "CallerInfo", "Spread"] {
        let symbol = result
            .symbols
            .iter()
            .find(|row| row.name == name)
            .expect("method");
        assert_eq!((symbol.param_min, symbol.param_max), (None, None), "{name}");
    }
    let positional = result
        .symbols
        .iter()
        .find(|row| row.name == "Positional")
        .expect("method");
    assert_eq!(
        (positional.param_min, positional.param_max),
        (Some(3), Some(3))
    );
}
