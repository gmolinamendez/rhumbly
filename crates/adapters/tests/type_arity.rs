#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, ExtractionStatus, Language, SymbolKind};

fn extract(language: Language, source: &str) -> Extraction {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("fixture extraction");
    assert_eq!(extraction.status, ExtractionStatus::Ok);
    extraction
}

#[test]
fn csharp_types_record_their_own_type_parameter_count() {
    let extraction = extract(
        Language::CSharp,
        r"
class Plain { }
class Pair<TKey, TValue> { class Inner { } struct Cell<T> { } }
interface IBox<T> { }
record Entry<T>(T Value);
delegate void Handler<A, B, C>(A a, B b, C c);
enum Color { Red }
struct Point { }
",
    );
    let arities: Vec<_> = extraction
        .symbols
        .iter()
        .filter(|symbol| {
            matches!(
                symbol.kind,
                SymbolKind::Class
                    | SymbolKind::Struct
                    | SymbolKind::Interface
                    | SymbolKind::Record
                    | SymbolKind::Delegate
                    | SymbolKind::Enum
            )
        })
        .map(|symbol| (symbol.name.as_str(), symbol.type_arity))
        .collect();
    assert_eq!(
        arities,
        [
            ("Plain", Some(0)),
            ("Pair", Some(2)),
            // A nested type counts its own parameters only.
            ("Inner", Some(0)),
            ("Cell", Some(1)),
            ("IBox", Some(1)),
            ("Entry", Some(1)),
            ("Handler", Some(3)),
            ("Color", Some(0)),
            ("Point", Some(0)),
        ]
    );
    assert!(
        extraction
            .symbols
            .iter()
            .filter(|symbol| symbol.kind == SymbolKind::Method)
            .all(|symbol| symbol.type_arity.is_none())
    );
}

#[test]
fn php_and_rust_types_record_no_arity() {
    let php = extract(Language::Php, "<?php class Entry {} interface Face {}");
    let rust = extract(Language::Rust, "struct Entry<T>(T); enum Kind { A }");
    for symbol in php.symbols.iter().chain(&rust.symbols) {
        assert_eq!(symbol.type_arity, None, "{}", symbol.name);
    }
}

#[test]
fn csharp_hints_keep_the_written_generic_arity() {
    let extraction = extract(
        Language::CSharp,
        r"
class Owner<T> : Base<T>, IPlain {
    Lib.Box<int> Field;
    Outer<int>.Inner Nested;
    Lib.Worker Property { get; }
    void Run<TMethod>(Lib.Pair<int, string> pair, TMethod generic) {
        pair.FromParameter();
        Field.FromField();
        Nested.FromNested();
        generic.FromTypeParameter();
        var made = new Lib.Maker<string>();
        made.FromInitializer();
        this.Property.Next.FromThis();
    }
}
static class E { static void Ext<T>(this Lib.Box<T> box) { } }
",
    );
    let hint = |name: &str| {
        let site = extraction
            .references
            .iter()
            .find(|site| site.name == name)
            .expect(name);
        (site.receiver_type.clone(), site.receiver_path.clone())
    };
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(hint("FromParameter"), (text("Pair`2"), None));
    assert_eq!(hint("FromField"), (text("Box`1"), None));
    assert_eq!(hint("FromNested"), (text("Inner`0"), None));
    assert_eq!(hint("FromTypeParameter"), (None, None));
    assert_eq!(hint("FromInitializer"), (text("Maker`1"), None));
    assert_eq!(hint("FromThis"), (None, text("Owner`1.Property.Next")));
    let owner = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Owner")
        .expect("Owner");
    assert_eq!(owner.bases, ["Base`1", "IPlain`0"]);
    let property = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Property")
        .expect("Property");
    assert_eq!(property.value_type.as_deref(), Some("Worker`0"));
    let ext = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Ext")
        .expect("Ext");
    assert_eq!(ext.extension_receiver.as_deref(), Some("Box`1"));
}

#[test]
fn unbound_initializers_and_any_receiver_extensions_carry_no_suffix() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Foo x) {
        var unknown = Build();
        unknown.Opaque();
    }
}
static class E {
    static void Any<T>(this T value) { }
    static void Obj(this object value) { }
}
",
    );
    let site = extraction
        .references
        .iter()
        .find(|site| site.name == "Opaque")
        .expect("Opaque");
    assert_eq!((&site.receiver_type, &site.receiver_path), (&None, &None));
    let receivers: Vec<_> = extraction
        .symbols
        .iter()
        .filter_map(|symbol| symbol.extension_receiver.as_deref())
        .collect();
    assert_eq!(receivers, ["*", "*"]);
}

#[test]
fn php_hints_carry_no_suffix() {
    let extraction = extract(
        Language::Php,
        "<?php class Entry extends Base { function run(Worker $worker) { $worker->go(); } }",
    );
    let site = extraction
        .references
        .iter()
        .find(|site| site.name == "go")
        .expect("go");
    assert_eq!(site.receiver_type.as_deref(), Some("Worker"));
    let entry = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Entry")
        .expect("Entry");
    assert_eq!(entry.bases, ["Base"]);
}

#[test]
fn written_type_forms_map_to_hints_with_the_expected_arity() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Foo<int>? nullable, global::A.B<int> qualified, Outer<int>.Inner nested,
             Foo<int>[] array, (int, string) tuple, Foo<int, string> pair) {
        nullable.Nullable();
        qualified.Qualified();
        nested.Nested();
        array.Array();
        tuple.Tuple();
        pair.Pair();
    }
}
",
    );
    let hint = |name: &str| {
        extraction
            .references
            .iter()
            .find(|site| site.name == name)
            .expect(name)
            .receiver_type
            .as_deref()
    };
    assert_eq!(hint("Nullable"), Some("Foo`1"));
    assert_eq!(hint("Qualified"), Some("B`1"));
    assert_eq!(hint("Nested"), Some("Inner`0"));
    assert_eq!(hint("Array"), None);
    assert_eq!(hint("Tuple"), None);
    assert_eq!(hint("Pair"), Some("Foo`2"));
}
