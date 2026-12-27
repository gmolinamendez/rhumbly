#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;
#[path = "application_routes/hidden_callers.rs"]
mod hidden_callers;

use rhumbly_core::Certainty;
use rhumbly_search::application::{ApplicationRequest, ApplicationResponse, application};
use std::path::Path;

const CALLER: &[u8] = br#"
public static class A { public static void Go(WebApplication app) {
    var plain = app.MapGroup("/plain"); plain.MapGet("/", () => 1);
    var filter = app.MapGroup("/filter").AddEndpointFilter<MyFilter>(); filter.MapGet("/", () => 1);
    var shared = app.MapGroup("/shared"); shared.MapOther(); B.Map(shared);
} }
"#;
const ROUTES: &[u8] = br#"
public static class B {
    public static void MapOther(this RouteGroupBuilder parent) {
        var g = parent.MapGroup("/ext"); g.MapGet("/", () => 1);
    }
    public static void Map(RouteGroupBuilder parent) { parent.MapGet("/direct", () => 1); }
}
"#;

fn report(
    repo: &Path,
    path: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> ApplicationResponse {
    application(&ApplicationRequest {
        repo: repo.to_owned(),
        path_prefix: path.map(|path| path.parse().expect("path filter")),
        query: query.map(str::to_owned),
        category: Some("route".into()),
        limit,
        ..ApplicationRequest::default()
    })
    .expect("route report")
}

fn routes(report: &ApplicationResponse) -> Vec<(&str, Certainty)> {
    let mut routes: Vec<_> = report
        .facts
        .iter()
        .map(|hit| (hit.fact.name.as_str(), hit.fact.certainty))
        .collect();
    routes.sort_by_key(|(name, _)| *name);
    routes
}

#[test]
fn composes_convention_static_and_extension_prefixes() {
    let repo = common::indexed(&[("A.cs", CALLER), ("B.cs", ROUTES)]);
    assert_eq!(
        routes(&report(repo.path(), None, None, 20)),
        [
            ("/filter/", Certainty::Inferred),
            ("/plain/", Certainty::Inferred),
            ("/shared/direct", Certainty::Inferred),
            ("/shared/ext/", Certainty::Inferred),
        ]
    );
}

#[test]
fn scoped_query_with_limit_preserves_cross_file_prefix_evidence() {
    let repo = common::indexed(&[("A.cs", CALLER), ("B.cs", ROUTES)]);
    let found = report(repo.path(), Some("B.cs"), Some("/shared/direct"), 1);
    assert_eq!(routes(&found), [("/shared/direct", Certainty::Inferred)]);
    let json = serde_json::to_value(&found).expect("JSON application report");
    let route = &json["facts"][0];
    assert_eq!(route["path"], "B.cs");
    let source = &route["prefix_source"];
    assert_eq!(source["path"], "A.cs");
    let unfiltered = report(repo.path(), Some("A.cs"), None, 20);
    assert_eq!(
        source["file_hash"],
        unfiltered.facts[0].file_hash.to_string()
    );
    let range = &source["byte_range"];
    let start = range["start"].as_u64().expect("range start") as usize;
    let end = range["end"].as_u64().expect("range end") as usize;
    assert!(
        std::str::from_utf8(&CALLER[start..end])
            .expect("prefix evidence")
            .contains("\"/shared\"")
    );
}

#[test]
fn conflicting_or_unknown_callers_leave_extension_unresolved() {
    for caller in [
        br#"class C { void Go(WebApplication app) { var x = app.MapGroup("/other"); x.MapOther(); } }"#.as_slice(),
        br#"x.MapOther();"#,
    ] {
        let repo = common::indexed(&[("A.cs", CALLER), ("B.cs", ROUTES), ("C.cs", caller)]);
        assert_eq!(routes(&report(repo.path(), Some("B.cs"), None, 20)), [
            ("/", Certainty::Unresolved),
            ("/shared/direct", Certainty::Inferred),
        ]);
    }
}

#[test]
fn duplicate_static_helpers_leave_prefix_unresolved() {
    let repo = common::indexed(&[("A.cs", CALLER), ("B.cs", ROUTES), ("C.cs", ROUTES)]);
    let found = report(repo.path(), None, Some("direct"), 20);
    assert_eq!(routes(&found), [("/direct", Certainty::Unresolved); 2]);
}

#[test]
fn nested_forwarding_accepts_the_application_as_a_root() {
    let repo = common::indexed(&[
        ("A.cs", br#"class A { void Go(WebApplication app) { B.Middle(app); } }"#),
        ("B.cs", br#"class B { public static void Middle(IEndpointRouteBuilder app) { C.End(app); } }"#),
        ("C.cs", br#"class C { public static void End(IEndpointRouteBuilder app) { app.MapGet("/literal", () => 1); } }"#),
    ]);
    assert_eq!(
        routes(&report(repo.path(), Some("C.cs"), None, 20)),
        [("/literal", Certainty::Inferred)]
    );
}

#[test]
fn recursive_forwarding_terminates_with_unresolved_prefix() {
    let repo = common::indexed(&[
        ("A.cs", br#"class A { public static void Go(RouteGroupBuilder parent) { B.Go(parent); } }"#),
        ("B.cs", br#"class B { public static void Go(RouteGroupBuilder parent) { A.Go(parent); parent.MapGet("/end", () => 1); } }"#),
    ]);
    assert_eq!(
        routes(&report(repo.path(), None, None, 20)),
        [("/end", Certainty::Unresolved)]
    );
}

#[test]
fn stale_caller_leaves_prefix_unresolved_with_a_partial_reason() {
    let repo = common::indexed(&[("A.cs", CALLER), ("B.cs", ROUTES)]);
    std::fs::write(repo.path().join("A.cs"), b"// modified since indexing").expect("edit caller");
    let found = report(repo.path(), Some("B.cs"), Some("direct"), 20);
    assert_eq!(routes(&found), [("/direct", Certainty::Unresolved)]);
    assert!(!found.partial_reasons.is_empty());
    let json = serde_json::to_value(&found).expect("JSON application report");
    assert!(json["facts"][0].get("prefix_source").is_none());
}

#[test]
fn chained_extensions_that_return_their_builder_keep_the_group() {
    let repo = common::indexed(&[
        (
            "A.cs",
            br#"static class A { static void Go(WebApplication app) { app.MapGroup("/api").MapOne().MapTwo().MapThree(); } }"#,
        ),
        (
            "B.cs",
            br#"static class B {
                static RouteGroupBuilder MapOne(this RouteGroupBuilder g) { g.MapGet("/one", () => 1); return g; }
                static RouteGroupBuilder MapTwo(this RouteGroupBuilder g) { g.MapGet("/two", () => 1); return g.MapGroup("/inner"); }
                static RouteGroupBuilder MapThree(this RouteGroupBuilder g) { g.MapGet("/three", () => 1); return g; }
            }"#,
        ),
    ]);
    assert_eq!(
        routes(&report(repo.path(), None, None, 20)),
        [
            ("/api/one", Certainty::Inferred),
            ("/api/two", Certainty::Inferred),
            ("/three", Certainty::Unresolved),
        ]
    );
}

#[test]
fn a_helper_passed_as_a_value_may_have_unseen_callers() {
    let repo = common::indexed(&[
        ("A.cs", CALLER),
        ("B.cs", ROUTES),
        ("C.cs", b"class C { void Go() { Register(B.Map); } }"),
    ]);
    assert_eq!(
        routes(&report(repo.path(), None, Some("direct"), 20)),
        [("/direct", Certainty::Unresolved)]
    );
}

#[test]
fn a_member_named_app_is_the_application_only_by_its_type() {
    let repo = common::indexed(&[(
        "A.cs",
        br#"
class Group { readonly RouteGroupBuilder app; void Go() { app.MapGet("/group", () => 1); } }
class Site { readonly WebApplication app; void Go() { app.MapGet("/site", () => 1); } }
"#,
    )]);
    assert_eq!(
        routes(&report(repo.path(), None, None, 20)),
        [
            ("/group", Certainty::Unresolved),
            ("/site", Certainty::Explicit),
        ]
    );
}

#[test]
fn long_methods_do_not_exhaust_the_lookup() {
    let earlier =
        "Prepare(new Options { Name = \"value\", Other = Compute(1, 2, 3) });\n".repeat(200);
    let caller = format!(
        "static class A {{ static void Go(WebApplication app) {{ var g = app.MapGroup(\"/api\");\n{earlier}B.Map(g); }} }}"
    );
    let repo = common::indexed(&[("A.cs", caller.as_bytes()), ("B.cs", ROUTES)]);
    assert_eq!(
        routes(&report(repo.path(), None, Some("direct"), 20)),
        [("/api/direct", Certainty::Inferred)]
    );
}
