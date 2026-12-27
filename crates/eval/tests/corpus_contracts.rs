#![forbid(unsafe_code)]

use std::{collections::BTreeMap, path::Path};

use rhumbly_eval::check_corpus;

fn workspace_root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[test]
fn checked_in_corpus_covers_all_seven_languages() -> Result<(), Box<dyn std::error::Error>> {
    let manifest: toml::Value = toml::from_str(include_str!("../../../eval/corpus/repos.toml"))?;
    let repos = manifest
        .get("repos")
        .and_then(toml::Value::as_array)
        .ok_or("manifest has no repository array")?;
    assert!(
        repos.len() >= 60,
        "expected at least 60 pinned repositories"
    );
    let mut languages = BTreeMap::new();
    for repo in repos {
        let language = repo
            .get("language")
            .and_then(toml::Value::as_str)
            .ok_or("repository has no language")?;
        *languages.entry(language).or_insert(0) += 1;
    }
    check_corpus(workspace_root())?;
    let minimums = [
        ("csharp", 10),
        ("go", 8),
        ("javascript", 8),
        ("php", 10),
        ("python", 8),
        ("rust", 8),
        ("typescript", 8),
    ];
    for (language, minimum) in minimums {
        assert!(
            languages
                .get(language)
                .is_some_and(|count| *count >= minimum),
            "expected at least {minimum} {language} repositories"
        );
    }
    Ok(())
}
