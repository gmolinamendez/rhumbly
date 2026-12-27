use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, ExtractionStatus, Language};

pub fn extract(language: Language, source: &str) -> Extraction {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("fixture extraction");
    assert_eq!(extraction.status, ExtractionStatus::Ok);
    extraction
}

pub fn assert_hints(extraction: &Extraction, expected: &[(&str, Option<&str>)]) {
    for &(name, hint) in expected {
        let site = extraction
            .references
            .iter()
            .find(|site| site.name == name)
            .expect(name);
        assert_eq!(site.receiver_type.as_deref(), hint, "{name}");
    }
}

pub fn assert_paths(extraction: &Extraction, expected: &[(&str, Option<&str>)]) {
    for &(name, path) in expected {
        let site = extraction
            .references
            .iter()
            .find(|site| site.name == name)
            .expect(name);
        assert_eq!(site.receiver_path.as_deref(), path, "{name}");
        assert_eq!(site.receiver_type, None, "{name}");
    }
}
