#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use rhumbly_core::Freshness;
use rhumbly_search::SearchError;
use rhumbly_search::application::{ApplicationRequest, application};

#[test]
fn application_filters_published_facts_and_reports_deterministic_order() {
    let source = b"FROM alpine\nEXPOSE 80\n";
    let repo = common::indexed(&[
        ("api/Dockerfile.z", source),
        ("other/Dockerfile", source),
        ("api/Dockerfile.a", source),
    ]);
    let request = ApplicationRequest {
        repo: repo.path().to_owned(),
        query: Some("alpine".into()),
        adapter: Some("rhumbly.infra.docker/1".into()),
        category: Some("container_image".into()),
        path_prefix: Some("api".parse().expect("path prefix")),
        ..ApplicationRequest::default()
    };
    let report = application(&request).expect("application report");
    let paths: Vec<_> = report.facts.iter().map(|fact| fact.path.as_str()).collect();
    assert_eq!(report.freshness, Freshness::Fresh);
    assert_eq!(paths, ["api/Dockerfile.a", "api/Dockerfile.z"]);
    assert!(report.facts.iter().all(|fact| fact.fact.name == "alpine"));
}

#[test]
fn application_stops_at_limit_and_strict_mode_checks_remaining_files() {
    let repo = common::indexed(&[
        ("Dockerfile.a", b"FROM alpine\n"),
        ("Dockerfile.z", b"FROM debian\n"),
    ]);
    std::fs::write(repo.path().join("Dockerfile.z"), "FROM ubuntu\n").expect("edit image");
    let mut request = ApplicationRequest {
        repo: repo.path().to_owned(),
        limit: 1,
        ..ApplicationRequest::default()
    };
    let report = application(&request).expect("non-strict application report");
    assert_eq!(report.examined_files, 1);
    assert!(report.truncated);
    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].fact.name, "alpine");
    request.strict = true;
    assert!(matches!(application(&request), Err(SearchError::Stale(1))));

    request.path_prefix = Some("Dockerfile.a".parse().expect("path prefix"));
    let report = application(&request).expect("strict application at exact limit");
    assert_eq!(report.freshness, Freshness::Fresh);
    assert!(report.truncated);
}

#[test]
fn application_distinguishes_an_unavailable_snapshot_from_an_incomplete_scan() {
    let empty = tempfile::tempdir().expect("unindexed workspace");
    let request = ApplicationRequest {
        repo: empty.path().to_owned(),
        ..ApplicationRequest::default()
    };
    let report = application(&request).expect("unavailable report");
    assert_eq!(report.freshness, Freshness::Unavailable);
    assert!(report.generation.is_none());

    let oversized = vec![b'x'; (1 << 20) + 1];
    let indexed = common::indexed(&[("Dockerfile", &oversized)]);
    let report = application(&ApplicationRequest {
        repo: indexed.path().to_owned(),
        ..request
    })
    .expect("partial report");
    assert_eq!(report.freshness, Freshness::Partial);
    assert!(report.generation.is_some());
    assert!(report.truncated);
}

#[cfg(unix)]
#[test]
fn application_refuses_symlinks_even_when_external_content_matches_snapshot() {
    use std::{fs, os::unix::fs::symlink};

    let source = b"FROM alpine\n";
    let repo = common::indexed(&[("Dockerfile", source)]);
    let outside = tempfile::tempdir().expect("outside directory");
    let external_file = outside.path().join("Dockerfile");
    let indexed_file = repo.path().join("Dockerfile");
    fs::write(&external_file, source).expect("write outside repo");
    fs::remove_file(&indexed_file).expect("remove original");
    symlink(external_file, indexed_file).expect("replace with symlink");
    let report = application(&ApplicationRequest {
        repo: repo.path().to_owned(),
        ..ApplicationRequest::default()
    })
    .expect("non-strict application report");
    assert_eq!(report.freshness, Freshness::Stale);
    assert!(report.facts.is_empty());
}

#[test]
fn application_collects_both_php_adapters_from_one_verified_file() {
    let repo = common::indexed(&[(
        "routes.php",
        b"<?php Route::get('/users', fn () => view('users.index'));",
    )]);
    let mut request = ApplicationRequest {
        repo: repo.path().to_owned(),
        ..ApplicationRequest::default()
    };
    let report = application(&request).expect("application report");
    assert_eq!(report.freshness, Freshness::Fresh);
    assert_eq!(report.examined_files, 1);
    assert_eq!(report.facts.len(), 2);
    assert_eq!(report.facts[0].fact.name, "/users");
    assert_eq!(report.facts[1].fact.name, "users.index");
    assert_eq!(report.facts[0].file_hash, report.facts[1].file_hash);

    request.adapter = Some("rhumbly.framework.laravel/1".into());
    let report = application(&request).expect("Laravel application report");
    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].fact.name, "users.index");
}
