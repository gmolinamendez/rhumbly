#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language, SymbolKind, rust_impl_name};

type Definition<'a> = (SymbolKind, &'a str, Option<&'a str>, &'a str);

fn assert_definitions(language: Language, source: &[u8], expected: &[Definition<'_>]) {
    let extraction = extractor_for(language)
        .extract(source, &ExtractLimits::default())
        .expect("extract fixture");
    assert_eq!(extraction.status, ExtractionStatus::Ok);
    assert_eq!(extraction.error_nodes, 0);
    let actual: Vec<_> = extraction
        .symbols
        .iter()
        .map(|symbol| {
            (
                symbol.kind,
                symbol.name.as_str(),
                symbol.container.as_deref(),
            )
        })
        .collect();
    let identities: Vec<_> = expected
        .iter()
        .map(|&(kind, name, container, _)| (kind, name, container))
        .collect();
    assert_eq!(actual, identities);
    for (ordinal, (symbol, &(_, name, _, keyword))) in
        extraction.symbols.iter().zip(expected).enumerate()
    {
        let start = usize::try_from(symbol.range.start()).expect("definition start");
        let end = usize::try_from(symbol.range.end()).expect("definition end");
        let name_start = usize::try_from(symbol.name_range.start()).expect("name start");
        let name_end = usize::try_from(symbol.name_range.end()).expect("name end");
        assert!(start <= name_start && name_start < name_end && name_end <= end);
        assert!(source[start..end].starts_with(keyword.as_bytes()), "{name}");
        let anchored_name = std::str::from_utf8(&source[name_start..name_end]).expect("UTF-8 name");
        if symbol.kind == SymbolKind::Impl {
            assert_eq!(rust_impl_name(anchored_name), name);
        } else {
            assert_eq!(anchored_name, name);
        }
        if let Some(parent) = symbol.parent {
            assert!(usize::try_from(parent).expect("parent index") < ordinal);
        }
    }
}

#[test]
fn rust_definitions_preserve_nested_modules_and_impl_method_containers() {
    use SymbolKind::*;
    let inner = Some("outer.inner");
    assert_definitions(
        Language::Rust,
        include_bytes!("fixtures/rust/definitions.rs"),
        &[
            (Module, "outer", None, "mod"),
            (Module, "inner", Some("outer"), "mod"),
            (Struct, "Repository", inner, "struct"),
            (Trait, "Refreshable", inner, "trait"),
            (Method, "refresh", Some("outer.inner.Refreshable"), "fn"),
            (Constant, "COUNT", Some("outer.inner.Refreshable"), "const"),
            (TypeAlias, "Output", Some("outer.inner.Refreshable"), "type"),
            (Impl, "Repository", inner, "impl"),
            (Method, "new", Some("outer.inner.Repository"), "fn"),
            (Impl, "Repository", inner, "impl"),
            (Method, "refresh", Some("outer.inner.Repository"), "fn"),
            (Macro, "define", inner, "macro_rules!"),
            (Constant, "LIMIT", inner, "const"),
            (Static, "DEFAULT", inner, "static"),
            (TypeAlias, "Count", inner, "type"),
            (Enum, "State", inner, "enum"),
            (Union, "Number", inner, "union"),
            (Field, "n", Some("outer.inner.Number"), "n"),
            (Function, "standalone", inner, "fn"),
            (Function, "nested", Some("outer.inner.standalone"), "fn"),
            (Impl, "Repository", Some("outer.inner.standalone"), "impl"),
            (
                Method,
                "nested_impl",
                Some("outer.inner.standalone.Repository"),
                "fn",
            ),
        ],
    );
}

#[test]
fn csharp_definitions_keep_overloads_declarators_and_generic_base_names() {
    use SymbolKind::*;
    let namespace = Some("Outer.Inner");
    let repository = Some("Outer.Inner.Repository");
    let nested = Some("Outer.Inner.Repository.Nested");
    assert_definitions(
        Language::CSharp,
        include_bytes!("fixtures/csharp/Definitions.cs"),
        &[
            (Namespace, "Inner", Some("Outer"), "namespace"),
            (Class, "Repository", namespace, "partial class"),
            (Class, "Nested", repository, "class"),
            (Method, "Refresh", nested, "void"),
            (Method, "Refresh", nested, "void"),
            (Constructor, "Repository", repository, "Repository"),
            (Property, "Count", repository, "int"),
            (Field, "left", repository, "int"),
            (Field, "right", repository, "int"),
            (Event, "Started", repository, "event"),
            (Event, "Stopped", repository, "event"),
            (Event, "Updated", repository, "event"),
            (Record, "Entry", namespace, "record"),
            (Property, "Id", Some("Outer.Inner.Entry"), "int"),
            (Record, "Point", namespace, "record struct"),
            (Property, "X", Some("Outer.Inner.Point"), "int"),
            (Struct, "Position", namespace, "struct"),
            (Interface, "IStore", namespace, "interface"),
            (Enum, "State", namespace, "enum"),
            (Delegate, "Callback", namespace, "delegate"),
        ],
    );
    assert_definitions(
        Language::CSharp,
        include_bytes!("fixtures/csharp/OtherPart.cs"),
        &[
            (Namespace, "Inner", Some("Outer"), "namespace"),
            (Class, "Repository", namespace, "partial class"),
            (Method, "Save", repository, "void"),
        ],
    );
}

#[test]
fn csharp_only_record_primary_constructor_parameters_declare_properties() {
    use SymbolKind::*;
    assert_definitions(
        Language::CSharp,
        b"record class Entry(Service Service);\nrecord Variadic(params Service[] Services);\nclass Plain(Service Input) {}\n",
        &[
            (Record, "Entry", None, "record class"),
            (Property, "Service", Some("Entry"), "Service"),
            (Record, "Variadic", None, "record"),
            (Property, "Services", Some("Variadic"), "Service[]"),
            (Class, "Plain", None, "class"),
        ],
    );
}

#[test]
fn csharp_block_namespace_uses_identifier_segments() {
    assert_definitions(
        Language::CSharp,
        include_bytes!("fixtures/csharp/BlockNamespace.cs"),
        &[
            (
                SymbolKind::Namespace,
                "Block",
                Some("Top.Outer"),
                "namespace",
            ),
            (SymbolKind::Class, "Item", Some("Top.Outer.Block"), "class"),
        ],
    );
}

#[test]
fn php_braced_namespace_preserves_declarations_and_strips_property_sigils() {
    use SymbolKind::*;
    let namespace = Some("Braced");
    let repository = Some("Braced.Repository");
    assert_definitions(
        Language::Php,
        include_bytes!("fixtures/php/braced.php"),
        &[
            (Namespace, "Braced", None, "namespace"),
            (Interface, "Store", namespace, "interface"),
            (Trait, "Refreshable", namespace, "trait"),
            (Method, "refresh", Some("Braced.Refreshable"), "function"),
            (Enum, "State", namespace, "enum"),
            (Class, "Repository", namespace, "class"),
            (Property, "left", repository, "public"),
            (Property, "right", repository, "public"),
            (Constant, "LIMIT", repository, "const"),
            (Method, "save", repository, "function"),
            (Constant, "DEFAULT_LIMIT", namespace, "const"),
            (Function, "standalone", namespace, "function"),
        ],
    );
}

#[test]
fn php_unbraced_namespace_applies_until_the_next_namespace() {
    use SymbolKind::*;
    assert_definitions(
        Language::Php,
        include_bytes!("fixtures/php/unbraced.php"),
        &[
            (Namespace, "Inner", Some("Top.Outer"), "namespace"),
            (Function, "alpha", Some("Top.Outer.Inner"), "function"),
            (Namespace, "Other", None, "namespace"),
            (Function, "beta", Some("Other"), "function"),
        ],
    );
}

#[test]
fn rust_impl_names_follow_the_self_type() {
    use SymbolKind::{Impl, Method};
    assert_definitions(
        Language::Rust,
        br#"
impl<T> Display for crate::a::Foo<T> { fn fmt() {} }
impl Trait for &Foo { fn read() {} }
impl Trait for &'a mut *const *mut crate::a::Foo<u8> { fn write() {} }
impl Foo for [u8] { fn slice() {} }
impl Trait for (u8,   u16) { fn tuple() {} }
"#,
        &[
            (Impl, "Foo", None, "impl"),
            (Method, "fmt", Some("Foo"), "fn"),
            (Impl, "Foo", None, "impl"),
            (Method, "read", Some("Foo"), "fn"),
            (Impl, "Foo", None, "impl"),
            (Method, "write", Some("Foo"), "fn"),
            (Impl, "[u8]", None, "impl"),
            (Method, "slice", Some("[u8]"), "fn"),
            (Impl, "(u8, u16)", None, "impl"),
            (Method, "tuple", Some("(u8, u16)"), "fn"),
        ],
    );
}

#[test]
fn rust_named_struct_fields_are_definitions_but_variant_fields_are_not() {
    use SymbolKind::*;
    assert_definitions(
        Language::Rust,
        b"struct Point { pub x: i32, y: i32 }\nenum Shape { Circle { radius: u8 } }\n",
        &[
            (Struct, "Point", None, "struct"),
            (Field, "x", Some("Point"), "pub"),
            (Field, "y", Some("Point"), "y"),
            (Enum, "Shape", None, "enum"),
        ],
    );
}

#[test]
fn php_promoted_constructor_parameters_are_properties_of_the_class() {
    use SymbolKind::*;
    assert_definitions(
        Language::Php,
        b"<?php\nclass Record {\n    public function __construct(public readonly array $extra = [], int $plain = 0) {}\n}\n",
        &[
            (Class, "Record", None, "class"),
            (Method, "__construct", Some("Record"), "public"),
            (Property, "extra", Some("Record"), "public"),
        ],
    );
}

#[test]
fn php_promotion_outside_a_constructor_declares_no_property() {
    use SymbolKind::*;
    assert_definitions(
        Language::Php,
        b"<?php\nfunction helper(public $q) {}\nclass Box {\n    public function build(private $r) {}\n}\n",
        &[
            (Function, "helper", None, "function"),
            (Class, "Box", None, "class"),
            (Method, "build", Some("Box"), "public"),
        ],
    );
}
