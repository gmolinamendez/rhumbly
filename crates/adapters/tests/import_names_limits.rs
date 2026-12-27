#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use proptest::prelude::*;
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Language, MAX_IMPORT_NAMES, ReceiverKind, ReferenceKind};

fn limits() -> ExtractLimits {
    let default = ExtractLimits::default();
    ExtractLimits {
        timeout: default.timeout * 5,
        ..default
    }
}

fn check_invariants(extraction: &rhumbly_core::Extraction, source_len: usize) {
    assert!(extraction.import_names.len() <= MAX_IMPORT_NAMES);
    let mut previous_start = 0;
    for row in &extraction.import_names {
        assert!(!row.range.is_empty());
        assert!(row.range.end() <= source_len as u64);
        // An export of the file points to its declaration, which can stand anywhere.
        if row.local.is_some() {
            assert!(row.range.start() >= previous_start);
            previous_start = row.range.start();
        }
    }
    for reference in &extraction.references {
        if let Some(ordinal) = reference.import_ordinal {
            assert!((ordinal as usize) < extraction.import_names.len());
            assert!((ordinal as usize) < MAX_IMPORT_NAMES);
            assert_eq!(reference.kind, ReferenceKind::Call);
            assert!(matches!(
                reference.receiver,
                ReceiverKind::None | ReceiverKind::Expression
            ));
            assert_eq!(reference.plain_scope, None);
        }
    }
}

#[test]
fn deep_nesting_large_imports_and_unterminated_import_stay_bounded() {
    let depth = 50_000;
    let nested_js = format!(
        "import {{ f }} from './x';\n{}f(){}\n",
        "{".repeat(depth),
        "}".repeat(depth)
    );
    let extraction = extractor_for(Language::JavaScript)
        .extract(nested_js.as_bytes(), &limits())
        .expect("deep nesting must not crash");
    check_invariants(&extraction, nested_js.len());

    let line = "import {a} from 'b'\n";
    let one_mb = line.repeat(1_000_000 / line.len());
    let extraction = extractor_for(Language::TypeScript)
        .extract(one_mb.as_bytes(), &limits())
        .expect("1 MB imports must not crash");
    check_invariants(&extraction, one_mb.len());
    assert_eq!(extraction.import_names.len(), MAX_IMPORT_NAMES);
    assert!(!extraction.import_names_complete);

    for (lang, bad) in [
        (Language::TypeScript, "import { a from 'b'"),
        (Language::JavaScript, "import { a from 'b'"),
        (Language::Python, "from pkg import (a, b"),
    ] {
        let extraction = extractor_for(lang)
            .extract(bad.as_bytes(), &limits())
            .expect("unterminated import must not crash");
        check_invariants(&extraction, bad.len());
        assert!(extraction.import_names.is_empty());
        assert!(!extraction.import_names_complete);
    }
}

fn import_like_text() -> impl Strategy<Value = String> {
    let tokens = prop::sample::select(vec![
        "import ",
        "export ",
        "from ",
        "as ",
        "default ",
        "type ",
        "const ",
        "require(",
        "exports.",
        "module.exports",
        "def ",
        "class ",
        "function ",
        "{",
        "}",
        "*",
        ".",
        ",",
        ";",
        ":",
        "=",
        "(",
        ")",
        "'./x'",
        "''",
        "\"s\"",
        "f",
        "g",
        "u",
        "a.b",
        "f()",
        "u.f()",
        "a.b.f()",
        "\n",
        "    ",
    ]);
    prop::collection::vec(tokens, 0..48).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn random_bytes_preserve_import_name_invariants(
        lang_idx in 0usize..3,
        bytes in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        let language = [Language::TypeScript, Language::JavaScript, Language::Python][lang_idx];
        if let Ok(extraction) = extractor_for(language).extract(&bytes, &limits()) {
            check_invariants(&extraction, bytes.len());
        }
    }

    #[test]
    fn random_import_like_text_preserves_invariants(
        lang_idx in 0usize..3,
        text in import_like_text(),
    ) {
        let language = [Language::TypeScript, Language::JavaScript, Language::Python][lang_idx];
        if let Ok(extraction) = extractor_for(language).extract(text.as_bytes(), &limits()) {
            check_invariants(&extraction, text.len());
        }
    }
}
