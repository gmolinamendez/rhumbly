#![allow(clippy::expect_used)]

use super::*;
use crate::generated::new_language_tests::repository;

#[test]
fn missing_indexers_are_unavailable_before_checkout_lookup() {
    let root = tempfile::tempdir().expect("create root");
    let options = TruthOptions {
        corpus: CorpusOptions::default(),
        allow_network: true,
        trust_tool: true,
        per_repo: 1,
        seed: 42,
    };
    let builder = Builder {
        root: root.path(),
        options: &options,
        git: Git::file_for_tests().expect("discover Git"),
        cache: Cache::open(Some(&root.path().join("cache"))).expect("create cache"),
        path: OsString::new(),
    };
    for language in ["typescript", "javascript", "python", "go"] {
        let repo = repository(language);
        let record = builder.record(&repo, |_| None);
        assert!(record.status == TruthStatus::Unavailable, "{language}");
        assert!(record.tool.is_none() && record.queries.is_none());
        assert!(
            record
                .reason
                .as_deref()
                .is_some_and(|reason| reason.ends_with("not found"))
        );
    }
}
