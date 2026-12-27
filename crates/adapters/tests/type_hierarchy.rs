#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language};

#[test]
fn extractors_preserve_normalized_base_names_in_declaration_order() {
    for (language, source, expected) in [
        (
            Language::CSharp,
            r"
namespace Sample;
class Child : Company.Models.Parent<int>, Company.Contracts.IFirst, ISecond<string> {}
",
            &["Parent`1", "IFirst`0", "ISecond`1"][..],
        ),
        (
            Language::Php,
            r"<?php
class Child extends \Company\ParentType implements \Company\IFirst, ISecond {
    use \Company\FirstTrait, SecondTrait;
}
",
            &[
                "ParentType",
                "IFirst",
                "ISecond",
                "FirstTrait",
                "SecondTrait",
            ][..],
        ),
        (
            Language::Rust,
            "trait Parent {} trait Child: Parent {}",
            &["Parent"][..],
        ),
    ] {
        let extraction = extractor_for(language)
            .extract(source.as_bytes(), &ExtractLimits::default())
            .expect("extract type declaration");
        assert_eq!(extraction.status, ExtractionStatus::Ok, "{language:?}");
        let child = extraction
            .symbols
            .iter()
            .find(|symbol| symbol.name == "Child")
            .expect("Child type declaration");
        assert_eq!(child.bases, expected, "{language:?}");
    }
}

#[test]
fn csharp_extension_receiver_is_normalized_from_the_first_parameter() {
    let source = br"
static class Extensions {
    public static void Extend(this Company.Models.Item<int> receiver, string second) {}
    public static void Ordinary(Company.Models.Item<int> receiver) {}
}
";
    let extraction = extractor_for(Language::CSharp)
        .extract(source, &ExtractLimits::default())
        .expect("extract C# methods");
    assert_eq!(extraction.status, ExtractionStatus::Ok);
    for (method, expected) in [("Extend", Some("Item`1")), ("Ordinary", None)] {
        let symbol = extraction
            .symbols
            .iter()
            .find(|symbol| symbol.name == method)
            .expect("C# method declaration");
        assert_eq!(symbol.extension_receiver.as_deref(), expected, "{method}");
    }
}

#[test]
fn csharp_enum_underlying_types_are_not_bases() {
    let extraction = extractor_for(Language::CSharp)
        .extract(b"enum Color : byte { Red }", &ExtractLimits::default())
        .expect("extract enum");
    let color = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Color")
        .expect("Color enum");
    assert!(color.bases.is_empty());
    assert_eq!(extraction.status, ExtractionStatus::Ok);
}

#[test]
fn a_type_with_too_many_bases_records_none_and_marks_the_extraction_partial() {
    let bases = (0..65)
        .map(|n| format!("I{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!("class Wide : {bases} {{}} class Narrow : Parent {{}}");
    let extraction = extractor_for(Language::CSharp)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract wide type");
    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert!(extraction.skipped_symbols > 0);
    let bases_of = |name: &str| {
        extraction
            .symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .map(|symbol| symbol.bases.clone())
    };
    assert_eq!(bases_of("Wide"), Some(Vec::new()));
    assert_eq!(bases_of("Narrow"), Some(vec!["Parent`0".to_owned()]));
}
