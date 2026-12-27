#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use std::{path::Path, time::Duration};

use rhumbly_core::SymbolKind;

use common::indexed;
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_LIMIT, DEFAULT_TIMEOUT, SearchError,
    implementations::{
        ImplementationReport, ImplementationRequest, MAX_DEPTH, find_implementations,
    },
};

fn request(query: &str, depth: usize) -> ImplementationRequest {
    ImplementationRequest {
        query: query.to_owned(),
        depth,
        limit: DEFAULT_LIMIT,
        budget_bytes: DEFAULT_BUDGET_BYTES,
        format: BudgetFormat::Json,
        strict: false,
        timeout: DEFAULT_TIMEOUT,
        revision: None,
    }
}

fn find(repo: &Path, query: &str, depth: usize) -> ImplementationReport {
    find_implementations(repo, &request(query, depth)).expect("find implementations")
}

fn results(report: &ImplementationReport) -> Vec<(&str, usize)> {
    report
        .results
        .iter()
        .map(|item| (item.definition.name.as_str(), item.depth))
        .collect()
}

#[test]
fn rust_trait_returns_the_grounded_impl_block() {
    let workspace = indexed(&[(
        "lib.rs",
        b"trait Service {}\nstruct Worker;\nimpl Service for Worker {}\n",
    )]);

    let report = find(workspace.path(), "Service", 1);

    assert_eq!(results(&report), [("Worker", 1)]);
    let definition = &report.results[0].definition;
    assert_eq!(definition.path.as_str(), "lib.rs");
    assert_eq!(definition.kind, SymbolKind::Impl);
    assert_eq!(definition.line, 3);
    assert_eq!(definition.provenance.certainty.as_str(), "candidate");
}

#[test]
fn class_inheritance_respects_the_requested_depth() {
    for (path, source) in [
        (
            "types.cs",
            &b"interface IService {} class Worker : IService {} class SpecialWorker : Worker {}"[..],
        ),
        (
            "types.php",
            &b"<?php interface IService {} class Worker implements IService {} class SpecialWorker extends Worker {}"[..],
        ),
    ] {
        let workspace = indexed(&[(path, source)]);

        let direct = find(workspace.path(), "IService", 1);
        assert_eq!(results(&direct), [("Worker", 1)], "{path}");

        let transitive = find(workspace.path(), "IService", 2);
        assert_eq!(
            results(&transitive),
            [("Worker", 1), ("SpecialWorker", 2)],
            "{path}"
        );

        let subclasses = find(workspace.path(), "Worker", 1);
        assert_eq!(results(&subclasses), [("SpecialWorker", 1)], "{path}");
    }
}

#[test]
fn cycles_exclude_the_query_target_and_return_each_descendant_once() {
    let workspace = indexed(&[(
        "cycle.cs",
        b"class First : Second {} class Second : First {}",
    )]);

    let report = find(workspace.path(), "First", 5);

    assert_eq!(results(&report), [("Second", 1)]);
}

#[test]
fn resolution_distinguishes_ambiguous_missing_and_unimplemented_targets() {
    let workspace = indexed(&[(
        "types.cs",
        b"namespace First { interface Service {} class Worker : Service {} }
          namespace Second { interface Service {} }
          interface Unused {}",
    )]);

    for (query, expected, targets) in [
        ("Service", "ambiguous", 2),
        ("Missing", "unresolved", 0),
        ("Unused", "resolved", 1),
    ] {
        let report = find(workspace.path(), query, 1);
        assert_eq!(report.resolution.as_str(), expected, "{query}");
        assert_eq!(report.targets.len(), targets, "{query}");
        assert!(report.results.is_empty(), "{query}");
    }

    let qualified = find(workspace.path(), "First.Service", 1);
    assert_eq!(results(&qualified), [("Worker", 1)]);
}

#[test]
fn a_method_source_id_excludes_unrelated_same_named_methods() {
    for (path, source) in [
        (
            "types.rs",
            "trait Service { fn run(&self); }
             struct Worker;
             impl Service for Worker { fn run(&self) {} }
             impl Worker { fn run(&self) {} }",
        ),
        (
            "types.cs",
            "interface IService { void run(); }
             class Worker : IService { public void run() {} }
             class Other { public void run() {} }",
        ),
        (
            "types.php",
            "<?php interface IService { public function run(); }
             class Worker implements IService { public function run() {} }
             class Other { public function run() {} }",
        ),
    ] {
        let repo = indexed(&[(path, source.as_bytes())]);
        let offset = source.find("run(").expect("target method name");

        let report = find(repo.path(), &format!("@{path}:{offset}"), 1);

        assert_eq!(results(&report), [("run", 1)], "{path}");
        assert_eq!(report.results[0].definition.kind, SymbolKind::Method);
        assert_eq!(
            report.results[0].definition.line,
            if path == "types.rs" { 3 } else { 2 }
        );
    }
}

#[test]
fn excessive_depth_is_rejected_and_an_expired_deadline_reports_incomplete() {
    let repo = indexed(&[("lib.rs", b"trait Service {}")]);
    let mut request = request("Service", MAX_DEPTH + 1);

    assert!(matches!(
        find_implementations(repo.path(), &request),
        Err(SearchError::InvalidImplementationDepth)
    ));

    request.depth = 1;
    request.timeout = Duration::ZERO;
    let report = find_implementations(repo.path(), &request).expect("bounded report");
    assert_eq!(report.resolution.as_str(), "incomplete");
    assert!(report.results.is_empty());
    assert_eq!(
        report.truncation.reason.map(|reason| reason.as_str()),
        Some("query_timeout")
    );
}

/// A file over the extraction size limit, so its language has incomplete coverage.
fn oversized(source: &str) -> Vec<u8> {
    let mut bytes = source.as_bytes().to_vec();
    bytes.resize((4 << 20) + 1, b'\n');
    bytes
}

#[test]
fn an_unread_file_of_another_language_does_not_hide_php_subclasses() {
    let bundle = oversized("function bundled() {}");
    let workspace = indexed(&[("bundle.js", &bundle), ("controllers.php", CONTROLLERS)]);

    let report = find(workspace.path(), "Controller", 1);

    assert_eq!(
        results(&report),
        [("PostController", 1), ("UserController", 1)]
    );
    assert_eq!(report.resolution.as_str(), "resolved");
    assert_eq!(report.freshness.as_str(), "fresh");
    let mut strict = request("Controller", 1);
    strict.strict = true;
    assert!(find_implementations(workspace.path(), &strict).is_ok());
}

#[test]
fn an_unread_file_of_the_same_language_keeps_the_known_subclasses() {
    let unread = oversized("<?php class HiddenController extends Controller {}");
    let workspace = indexed(&[("controllers.php", CONTROLLERS), ("hidden.php", &unread)]);

    let report = find(workspace.path(), "Controller", 1);

    assert_eq!(
        results(&report),
        [("PostController", 1), ("UserController", 1)]
    );
    assert_eq!(report.resolution.as_str(), "incomplete");
    assert_eq!(report.freshness.as_str(), "partial");
    let mut strict = request("Controller", 1);
    strict.strict = true;
    assert!(matches!(
        find_implementations(workspace.path(), &strict),
        Err(SearchError::MissingExtractions(1))
    ));
}

#[test]
fn a_missing_target_stays_incomplete_while_any_file_is_unread() {
    let bundle = oversized("class Hidden {}");
    let workspace = indexed(&[("bundle.js", &bundle), ("controllers.php", CONTROLLERS)]);

    let report = find(workspace.path(), "Hidden", 1);

    assert_eq!(report.resolution.as_str(), "incomplete");
}

const CONTROLLERS: &[u8] = b"<?php
class Controller {}
class PostController extends Controller {}
class UserController extends Controller {}
";

#[test]
fn a_php_import_alias_does_not_make_a_subclass_of_another_class_of_that_name() {
    let workspace = indexed(&[
        (
            "admin.php",
            b"<?php namespace App; use Vendor\\User as Authenticatable; class Admin extends Authenticatable {}",
        ),
        ("legacy.php", b"<?php namespace Legacy; class User {}"),
    ]);

    assert!(results(&find(workspace.path(), "Legacy.User", 1)).is_empty());
}
