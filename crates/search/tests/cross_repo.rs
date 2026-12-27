#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use rhumbly_core::Freshness;
use rhumbly_search::{cross_repo, cross_repo::CrossRepoRequest};

#[test]
fn explicit_local_path_resolves_while_same_name_registry_dependency_stays_unlinked() {
    let repo = common::indexed(&[
        (
            "package.json",
            br#"{"name":"app","dependencies":{"shared":"file:./shared","registry":"^1.2.0"}}"#,
        ),
        (
            "shared/package.json",
            br#"{"name":"shared","version":"1.2.3"}"#,
        ),
        (
            "registry/package.json",
            br#"{"name":"registry","version":"1.2.3"}"#,
        ),
    ]);

    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        ..CrossRepoRequest::default()
    })
    .expect("resolve dependencies");

    let root_dependency = |name| {
        report
            .facts
            .iter()
            .find(|grounded| grounded.path.as_str() == "package.json" && grounded.fact.name == name)
            .expect("root dependency")
    };
    assert_eq!(
        root_dependency("shared")
            .target
            .as_ref()
            .map(|path| path.as_str()),
        Some("shared/package.json")
    );
    assert!(root_dependency("registry").target.is_none());
}

#[test]
fn only_unresolved_returns_the_missing_local_reference() {
    let repo = common::indexed(&[
        (
            "package.json",
            br#"{"name":"app","dependencies":{"shared":"file:./shared","missing":"file:./missing","registry":"^1.2.0"}}"#,
        ),
        (
            "shared/package.json",
            br#"{"name":"shared","version":"1.2.3"}"#,
        ),
    ]);

    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        only_unresolved: true,
        ..CrossRepoRequest::default()
    })
    .expect("resolve dependencies");

    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].fact.name, "missing");
    assert!(report.facts[0].target.is_none());
}

#[test]
fn unchanged_dependency_does_not_link_to_a_stale_local_manifest() {
    let repo = common::indexed(&[
        (
            "package.json",
            br#"{"name":"app","dependencies":{"shared":"file:./shared"}}"#,
        ),
        (
            "shared/package.json",
            br#"{"name":"shared","version":"1.2.3"}"#,
        ),
    ]);
    std::fs::write(
        repo.path().join("shared/package.json"),
        br#"{"name":"replaced","version":"2.0.0"}"#,
    )
    .expect("change target manifest");

    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        query: Some("shared".to_owned()),
        ..CrossRepoRequest::default()
    })
    .expect("resolve dependencies");

    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.freshness, Freshness::Stale);
    assert_eq!(report.facts[0].fact.name, "shared");
    assert!(report.facts[0].target.is_none());
}

#[test]
fn explicit_cargo_path_requires_the_expected_package_identity() {
    let repo = common::indexed(&[
        (
            "Cargo.toml",
            b"[package]\nname = 'app'\n[dependencies]\nshared = { path = './vendor' }\n",
        ),
        ("vendor/Cargo.toml", b"[package]\nname = 'different'\n"),
    ]);

    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        only_unresolved: true,
        ..CrossRepoRequest::default()
    })
    .expect("resolve dependencies");

    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].fact.name, "shared");
    assert!(report.facts[0].target.is_none());
}

#[cfg(unix)]
#[test]
fn local_reference_cannot_link_through_a_replaced_symlink_parent() {
    let repo = common::indexed(&[
        (
            "package.json",
            br#"{"name":"app","dependencies":{"shared":"file:./shared"}}"#,
        ),
        ("shared/package.json", br#"{"name":"shared"}"#),
    ]);
    let outside = tempfile::tempdir_in(repo.path().parent().expect("workspace parent"))
        .expect("outside directory on the same filesystem");
    let local = repo.path().join("shared");
    let moved = outside.path().join("shared");
    std::fs::rename(&local, &moved).expect("move the originally indexed directory");
    std::os::unix::fs::symlink(&moved, &local).expect("replace indexed parent with symlink");

    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        query: Some("shared".to_owned()),
        ..CrossRepoRequest::default()
    })
    .expect("resolve dependencies");

    assert_eq!(report.facts.len(), 1);
    assert_eq!(report.facts[0].fact.name, "shared");
    assert!(report.facts[0].target.is_none());
}

#[test]
fn dotnet_project_reference_resolves_relative_to_its_source_project() {
    let repo = common::indexed(&[
        (
            "app/App.csproj",
            br#"<Project><ItemGroup><ProjectReference Include="..\lib\Library.csproj"/></ItemGroup></Project>"#,
        ),
        (
            "lib/Library.csproj",
            br#"<Project><PropertyGroup><PackageId>Library</PackageId></PropertyGroup></Project>"#,
        ),
    ]);
    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        ecosystem: Some(rhumbly_search::cross_repo::Ecosystem::Dotnet),
        path_prefix: Some("app".parse().expect("path filter")),
        ..CrossRepoRequest::default()
    })
    .expect("resolve project reference");

    let targets: Vec<_> = report
        .facts
        .iter()
        .filter_map(|fact| fact.target.as_ref())
        .map(|path| path.as_str())
        .collect();
    assert_eq!(targets, ["lib/Library.csproj"]);
}

#[test]
fn published_service_manifest_preserves_explicit_contract_evidence() {
    let repo = common::indexed(&[(
        "rhumbly-services.json",
        br#"{"services":[{"name":"billing","contracts":[{"kind":"openapi","path":"api.yaml"}]}]}"#,
    )]);
    let report = cross_repo(&CrossRepoRequest {
        repo: repo.path().to_owned(),
        ecosystem: Some(rhumbly_search::cross_repo::Ecosystem::Contract),
        ..CrossRepoRequest::default()
    })
    .expect("query service manifest");

    assert_eq!(report.freshness, Freshness::Fresh);
    assert!(report.facts.iter().any(|item| {
        item.fact.name == "billing" && item.fact.contract_kind.as_deref() == Some("openapi")
    }));
}
