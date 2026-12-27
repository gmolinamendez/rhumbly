#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use rhumbly_core::{Certainty, Freshness};
use rhumbly_index::{WalkLimits, index};
use rhumbly_search::{KnowledgeRequest, SearchError, knowledge};
use tempfile::{TempDir, tempdir};

fn indexed(files: &[(&str, &str)]) -> TempDir {
    let repo = tempdir().expect("create workspace");
    for (path, contents) in files {
        let path = repo.path().join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
        fs::write(path, contents).expect("write fixture");
    }
    index(repo.path(), &WalkLimits::default()).expect("publish fixture");
    repo
}

#[test]
fn citations_link_only_to_grounded_candidates_in_the_published_generation() {
    let repo = indexed(&[
        ("docs/overview.md", "# Cache\nUse `refresh_cache`.\n"),
        ("src/lib.rs", "pub fn refresh_cache() {}\n"),
    ]);
    fs::write(repo.path().join("new.rs"), "pub fn refresh_cache() {}\n").expect("unindexed file");
    let query = |include_citations| KnowledgeRequest {
        path_prefix: Some("docs".parse().expect("prefix")),
        include_citations,
        ..KnowledgeRequest::default()
    };
    let run = |path: &Path, enabled| knowledge(path, &query(enabled)).expect("search");
    assert_eq!(run(repo.path(), false).results.len(), 1);

    let response = run(repo.path(), true);
    let citation = response
        .results
        .iter()
        .find(|result| !result.targets.is_empty())
        .expect("linked citation");
    assert_eq!(citation.targets.len(), 1);
    assert_eq!(citation.targets[0].certainty, Certainty::Candidate);
    assert_eq!(citation.targets[0].path.as_str(), "src/lib.rs");

    fs::write(
        repo.path().join("src/lib.rs"),
        "pub fn renamed_cache() {}\n",
    )
    .expect("edit target");
    let response = run(repo.path(), true);
    assert!(
        response
            .results
            .iter()
            .all(|result| result.targets.is_empty())
    );
    assert_ne!(response.freshness, Freshness::Fresh);
}

#[test]
fn strict_knowledge_validates_matching_files_beyond_the_result_limit() {
    let repo = indexed(&[("a.md", "# First\n"), ("z.md", "# Last\n")]);
    fs::write(repo.path().join("z.md"), "# Edited\n").expect("edit");
    let request = KnowledgeRequest {
        limit: 1,
        strict: true,
        ..KnowledgeRequest::default()
    };
    assert!(matches!(
        knowledge(repo.path(), &request),
        Err(SearchError::Stale(_))
    ));
}

#[cfg(unix)]
#[test]
fn knowledge_refuses_an_outside_symlink_even_when_its_bytes_match() {
    use std::os::unix::fs::symlink;

    let repo = indexed(&[("guide.md", "# Internal\n")]);
    let outside = tempdir().expect("outside directory");
    let target = outside.path().join("guide.md");
    fs::write(&target, "# Internal\n").expect("outside file");
    fs::remove_file(repo.path().join("guide.md")).expect("remove indexed file");
    symlink(target, repo.path().join("guide.md")).expect("replace with outside symlink");

    let response = knowledge(repo.path(), &KnowledgeRequest::default()).expect("search");
    assert!(response.results.is_empty());
    assert_ne!(response.freshness, Freshness::Fresh);
}

#[test]
fn knowledge_filters_by_query_kind_and_path_component_before_limiting() {
    let repo = indexed(&[
        ("docs-other/a.md", "# Cache adjacent\n"),
        ("docs/z.md", "# Cache later\n"),
        ("docs/a.md", "# Guide\n`Cache`\n## Cache first\n"),
    ]);
    let request = KnowledgeRequest {
        query: Some("Cache".to_owned()),
        kind: Some("heading".parse().expect("knowledge kind")),
        path_prefix: Some("docs".parse().expect("prefix")),
        include_citations: true,
        limit: 1,
        ..KnowledgeRequest::default()
    };
    let response = knowledge(repo.path(), &request).expect("search");
    assert_eq!(response.results.len(), 1);
    assert_eq!(response.results[0].path.as_str(), "docs/a.md");
    assert_eq!(response.results[0].item.qualified_name, "Cache first");
}
