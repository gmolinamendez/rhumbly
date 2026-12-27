#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::{prelude::*, test_runner::RngSeed};
use rhumbly_adapters::{AdapterError, ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language, SymbolKind, rust_impl_name};
use std::time::Duration;

#[test]
fn syntax_errors_report_partial_and_preserve_valid_definitions() {
    let extraction = extractor_for(Language::Rust)
        .extract(b"fn good() {}\nfn {", &ExtractLimits::default())
        .expect("parse recoverable source");

    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert!(extraction.error_nodes > 0);
    assert!(
        extraction
            .symbols
            .iter()
            .any(|symbol| symbol.name == "good")
    );
}

#[test]
fn invalid_utf8_does_not_hide_a_valid_definition() {
    let extraction = extractor_for(Language::Rust)
        .extract(b"fn good() {}\nfn \xff() {}", &ExtractLimits::default())
        .expect("parse invalid UTF-8");

    assert!(
        extraction
            .symbols
            .iter()
            .any(|symbol| symbol.name == "good")
    );
}

#[test]
fn deeply_nested_source_reaches_the_depth_cap_without_overflow() {
    let source = format!(
        "fn outer() {{ {} {} }}",
        "{".repeat(10_000),
        "}".repeat(10_000)
    );
    let extraction = extractor_for(Language::Rust)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("parse deep source");

    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert_eq!(extraction.symbols[0].name, "outer");
}

#[test]
fn symbol_cap_reports_partial_and_preserves_document_order() {
    let limits = ExtractLimits {
        max_symbols: 1,
        ..ExtractLimits::default()
    };
    let extraction = extractor_for(Language::Rust)
        .extract(b"fn first() {} fn second() {}", &limits)
        .expect("extract capped source");

    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert_eq!(extraction.symbols.len(), 1);
    assert_eq!(extraction.symbols[0].name, "first");
}

#[test]
fn zero_timeout_returns_timeout() {
    let limits = ExtractLimits {
        timeout: Duration::ZERO,
        ..ExtractLimits::default()
    };
    assert!(matches!(
        extractor_for(Language::Rust).extract(b"fn first() {}", &limits),
        Err(AdapterError::Timeout)
    ));
}

#[test]
fn source_larger_than_one_mib_is_rejected_before_parsing() {
    let limits = ExtractLimits::default();
    assert_eq!(limits.max_input_bytes, 1_048_576);
    let mut source = vec![b' '; limits.max_input_bytes];
    let extractor = extractor_for(Language::Rust);
    assert!(extractor.extract(&source, &limits).is_ok());
    source.push(0xff);
    assert!(matches!(
        extractor.extract(&source, &limits),
        Err(AdapterError::InputTooLarge)
    ));
}

#[test]
fn oversized_definition_skips_descendants_and_preserves_the_next_sibling() {
    let source = format!(
        "mod {} {{ fn nested() {{}} }} fn sibling() {{}}",
        "a".repeat(1025)
    );
    let extraction = extractor_for(Language::Rust)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract recoverable source");
    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert_eq!(extraction.error_nodes, 0);
    assert_eq!(extraction.skipped_symbols, 2);
    assert_eq!(extraction.symbols.len(), 1);
    assert_eq!(extraction.symbols[0].name, "sibling");
    assert_eq!(extraction.symbols[0].parent, None);
}

#[test]
fn oversized_container_skips_the_affected_symbol_and_descendants() {
    let long = "a".repeat(1024);
    let source = format!(
        "mod {long} {{ mod {long} {{ mod {long} {{ mod {long} {{ fn skip() {{ fn nested() {{}} }} }} fn keep() {{}} }} }} }}"
    );
    let extraction = extractor_for(Language::Rust)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract recoverable source");
    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert_eq!(extraction.skipped_symbols, 2);
    assert_eq!(extraction.symbols.len(), 5);
    assert_eq!(extraction.symbols[4].name, "keep");
    assert_eq!(extraction.symbols[4].parent, Some(2));
}

#[test]
fn skipped_file_namespace_releases_scope_at_the_next_namespace() {
    let source = format!(
        "<?php namespace {}; function skip() {{}} namespace Valid; function keep() {{}}",
        "a".repeat(1025)
    );
    let extraction = extractor_for(Language::Php)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract recoverable source");
    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert_eq!(extraction.skipped_symbols, 2);
    assert_eq!(extraction.symbols.len(), 2);
    assert_eq!(extraction.symbols[1].name, "keep");
    assert_eq!(extraction.symbols[1].container.as_deref(), Some("Valid"));
}

#[test]
fn non_identifier_namespace_segment_skips_the_affected_scope() {
    let extraction = extractor_for(Language::CSharp)
        .extract(
            b"namespace Outer<T>.Inner { class Skip {} } class Keep {}",
            &ExtractLimits::default(),
        )
        .expect("extract recoverable namespace");
    assert_eq!(extraction.status, ExtractionStatus::Partial);
    assert_eq!(extraction.skipped_symbols, 2);
    assert_eq!(extraction.symbols.len(), 1);
    assert_eq!(extraction.symbols[0].name, "Keep");
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(0x51ce_0003),
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_bytes_produce_only_source_grounded_names(
        bytes in proptest::collection::vec(any::<u8>(), 0..=4096),
        marker in "[a-z]{1,12}",
    ) {
        for (language, source) in [
            (Language::Rust, format!("fn {marker}() {{}}\n")),
            (Language::CSharp, format!("class {marker} {{}}\n")),
            (Language::Php, format!("<?php function {marker}() {{}}\n")),
        ] {
            let extractor = extractor_for(language);
            let mut structured = source.into_bytes();
            let remaining = 4096 - structured.len();
            structured.extend(bytes.iter().take(remaining));
            for (source, has_marker) in [(&bytes, false), (&structured, true)] {
                let extraction = extractor
                    .extract(source, &ExtractLimits::default())
                    .expect("parse arbitrary bytes");
                if has_marker {
                    prop_assert!(extraction.symbols.iter().any(|symbol| symbol.name == marker));
                }
                for symbol in extraction.symbols {
                    let start = usize::try_from(symbol.name_range.start()).expect("name start");
                    let end = usize::try_from(symbol.name_range.end()).expect("name end");
                    let anchored = std::str::from_utf8(&source[start..end]).expect("valid name bytes");
                    if symbol.kind == SymbolKind::Impl {
                        prop_assert_eq!(rust_impl_name(anchored), symbol.name);
                    } else {
                        prop_assert_eq!(anchored, symbol.name);
                    }
                }
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(0x51ce_0003),
        ..ProptestConfig::default()
    })]

    #[test]
    fn arbitrary_scripting_bytes_only_produce_source_grounded_names(
        bytes in proptest::collection::vec(any::<u8>(), 0..=4096),
        suffix in "[a-z]{1,12}",
    ) {
        let marker = format!("rhumbly_{suffix}");
        for (language, fixture) in [
            (Language::TypeScript, format!("function {marker}() {{}}\n")),
            (Language::JavaScript, format!("function {marker}() {{}}\n")),
            (Language::Python, format!("def {marker}(): pass\n\n")),
            (Language::Go, format!("package fixture\nfunc {marker}() {{}}\n")),
        ] {
            let mut mixed = fixture.as_bytes().to_vec();
            mixed.extend(bytes.iter().take(4096 - mixed.len()));
            for (source, valid_fixture) in [
                (bytes.as_slice(), false),
                (fixture.as_bytes(), true),
                (mixed.as_slice(), false),
            ] {
                let extraction = extractor_for(language)
                    .extract(source, &ExtractLimits::default())
                    .expect("parse arbitrary bytes");
                if valid_fixture {
                    prop_assert!(extraction.symbols.iter().any(|symbol| symbol.name == marker));
                }
                for (name, range) in extraction.symbols.iter().map(|symbol| (&symbol.name, symbol.name_range))
                    .chain(extraction.references.iter().map(|call| (&call.name, call.name_range)))
                {
                    let start = usize::try_from(range.start()).expect("name start");
                    let end = usize::try_from(range.end()).expect("name end");
                    prop_assert_eq!(source.get(start..end), Some(name.as_bytes()));
                }
            }
        }
    }
}
