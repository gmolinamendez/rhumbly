//! Structural extractors never panic on arbitrary bytes and emit only grounded facts.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::Language;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, source)) = data.split_first() else {
        return;
    };
    let language = Language::ALL[usize::from(selector) % Language::ALL.len()];
    let Ok(extraction) = extractor_for(language).extract(source, &ExtractLimits::default()) else {
        return;
    };
    let length = u64::try_from(source.len()).unwrap_or(u64::MAX);
    for (index, symbol) in extraction.symbols.iter().enumerate() {
        assert!(!symbol.name.is_empty());
        assert!(symbol.range.end() <= length);
        assert!(symbol.range.start() <= symbol.name_range.start());
        assert!(symbol.name_range.end() <= symbol.range.end());
        assert!(
            symbol
                .param_max
                .is_none_or(|max| { symbol.param_min.is_some_and(|min| min <= max) })
        );
        if let Some(arity) = symbol.type_arity {
            assert!(language == Language::CSharp && arity <= 63);
        }
        for hint in symbol.extension_receiver.iter().chain(&symbol.bases) {
            assert!(rhumbly_core::valid_type_hint(hint));
            assert!(language == Language::CSharp || !hint.contains('`'));
        }
        if language == Language::Rust {
            assert!(symbol.param_min.is_none());
            assert!(symbol.param_max.is_none());
        }
        if let Some(parent) = symbol.parent {
            assert!(usize::try_from(parent).is_ok_and(|parent| parent < index));
        }
    }
    for reference in &extraction.references {
        if language == Language::Rust {
            assert!(reference.argument_count.is_none());
        }
        if let Some(hint) = &reference.receiver_type {
            assert!(rhumbly_core::valid_type_hint(hint));
            assert!(language == Language::CSharp || !hint.contains('`'));
        }
        assert!(!reference.range.is_empty());
        assert!(!reference.name_range.is_empty());
        assert!(reference.range.end() <= length);
        assert!(reference.range.start() <= reference.name_range.start());
        assert!(reference.name_range.end() <= reference.range.end());
        let name_start = usize::try_from(reference.name_range.start()).unwrap();
        let name_end = usize::try_from(reference.name_range.end()).unwrap();
        assert_eq!(
            source.get(name_start..name_end),
            Some(reference.name.as_bytes())
        );
        if let Some(enclosing) = reference.enclosing {
            let symbol = &extraction.symbols[usize::try_from(enclosing).unwrap()];
            assert!(symbol.range.start() <= reference.range.start());
            assert!(reference.range.end() <= symbol.range.end());
        }
    }
});
