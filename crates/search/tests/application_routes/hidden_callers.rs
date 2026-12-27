//! Uses that could hide a second caller. `B.Map` has one plain caller passing `/a`; each case adds
//! a use passing something else, so the joined URL must not be stated.

use super::{common, report, routes};
use rhumbly_core::Certainty;

fn direct(class: &str, other: &str) -> Vec<(String, Certainty)> {
    let declaration = format!(
        "{class} B {{ internal static void Map(RouteGroupBuilder g) {{ g.MapGet(\"/x\", () => 1); }} }}"
    );
    let repo = common::indexed(&[
        (
            "A.cs",
            br#"static class A { static void Go(WebApplication app) { B.Map(app.MapGroup("/a")); } }"#,
        ),
        ("B.cs", declaration.as_bytes()),
        ("C.cs", other.as_bytes()),
    ]);
    let found = report(repo.path(), Some("B.cs"), None, 20);
    routes(&found)
        .into_iter()
        .map(|(name, certainty)| (name.to_owned(), certainty))
        .collect()
}

#[test]
fn a_use_that_may_pass_another_group_blocks_the_join() {
    for other in [
        "class C { void Go(X b) { Action<RouteGroupBuilder> f = B.Map; f(b); } }",
        "class C { void Go() { var all = new[] { B.Map }; } }",
        "class C { void Go(X b) { global::N.B.Map(b); } }",
        "class C { void Go(X b) { B.Map(g: b); } }",
        "class C { void Go(X b) { B.Map\u{a0}(b); } }",
        "using S = N.B; class C { void Go(X b) { S.Map(b); } }",
        "namespace N { using static N.B; class C { void Go(X b) { Map(b); } } }",
        "global using static N.B; class C { void Go(X b) { Map(b); } }",
    ] {
        assert_eq!(
            direct("static class", other),
            [("/x".to_owned(), Certainty::Unresolved)],
            "{other}"
        );
    }
}

#[test]
fn a_type_that_may_derive_from_the_owner_blocks_the_join() {
    for other in [
        "class D : B { } class C { void Go(X b) { D.Map(b); } }",
        "partial class D { void Go(X b) { Map(b); } }",
    ] {
        assert_eq!(
            direct("class", other),
            [("/x".to_owned(), Certainty::Unresolved)],
            "{other}"
        );
    }
}

#[test]
fn unrelated_uses_of_the_name_do_not_block_the_join() {
    for other in [
        "class C { void Go(Mapper mapper) { mapper.Map(1); mapper.Map<Dto>(2); } }",
        "class C { void Map(int value) { Map(1); } }",
        "class C { string Map { get; } void Go() { void Map(int v) { } Map(1); } }",
    ] {
        assert_eq!(
            direct("static class", other),
            [("/a/x".to_owned(), Certainty::Inferred)],
            "{other}"
        );
    }
}

#[test]
fn generic_and_offset_extension_calls_supply_their_group() {
    let repo = common::indexed(&[
        (
            "A.cs",
            br#"static class A { static void Go(WebApplication app) {
                app.MapGroup("/v1").MapCrud<User>();
                app.MapAuth(app.MapGroup("/v2"));
            } }"#,
        ),
        (
            "B.cs",
            br#"static class B {
                public static void MapCrud<T>(this IEndpointRouteBuilder e) { e.MapGroup("/crud").MapGet("/x", () => 1); }
                public static void MapAuth(this WebApplication a, IEndpointRouteBuilder api) => api.MapGroup("/auth").MapGet("/me", () => 1);
            }"#,
        ),
    ]);
    assert_eq!(
        routes(&report(repo.path(), None, None, 20)),
        [
            ("/v1/crud/x", Certainty::Inferred),
            ("/v2/auth/me", Certainty::Inferred),
        ]
    );
}

#[test]
fn a_hidden_prefix_makes_a_url_query_partial() {
    let repo = common::indexed(&[
        (
            "A.cs",
            br#"static class A { static void Go(WebApplication app) { B.Map(app.MapGroup("/v1")); } }"#,
        ),
        (
            "B.cs",
            br#"static class B { internal static void Map(RouteGroupBuilder g) { g.MapGet("/x", () => 1); } }"#,
        ),
    ]);
    std::fs::write(repo.path().join("A.cs"), b"// changed").expect("edit caller");
    let found = report(repo.path(), Some("B.cs"), Some("/v1/x"), 20);
    assert_eq!(found.facts.len(), 0);
    assert_eq!(found.freshness, rhumbly_core::Freshness::Partial);
    assert!(!found.partial_reasons.is_empty());
}

#[test]
fn a_method_called_through_its_base_or_interface_is_not_joined() {
    let implementation = |bases: &str, modifier: &str| {
        format!(
            r#"public class Contacts{bases} {{ public {modifier} void Map(IEndpointRouteBuilder g) {{
                g.MapGroup("/contacts").MapGet("/x", () => 1); }} }}"#
        )
    };
    for (base, implementation) in [
        (
            r#"public abstract class Module {
                public void Register(WebApplication app) => Map(app.MapGroup("/api"));
                public abstract void Map(IEndpointRouteBuilder g); }"#,
            implementation(" : Module", "override"),
        ),
        (
            r#"public interface IModule {
                void Register(WebApplication app) => Map(app.MapGroup("/api"));
                void Map(IEndpointRouteBuilder g); }"#,
            implementation(" : IModule", ""),
        ),
        ("", implementation(" : ExternalModule", "override")),
    ] {
        let repo = common::indexed(&[
            ("Base.cs", base.as_bytes()),
            ("Contacts.cs", implementation.as_bytes()),
        ]);
        assert_eq!(
            routes(&report(repo.path(), None, None, 20)),
            [("/x", Certainty::Unresolved)],
            "{base}"
        );
    }
}

#[test]
fn a_group_variable_that_is_assigned_again_is_not_joined() {
    for change in [
        "(g, var n) = (app.MapGroup(\"/b\"), 1);",
        "Replace(ref g);",
        "g = app.MapGroup(\"/b\");",
    ] {
        let source = format!(
            "class A {{ void Go(WebApplication app) {{ var g = app.MapGroup(\"/a\"); {change} g.MapGet(\"/x\", () => 1); }} }}"
        );
        let repo = common::indexed(&[("A.cs", source.as_bytes())]);
        assert_eq!(
            routes(&report(repo.path(), None, None, 20)),
            [("/x", Certainty::Unresolved)],
            "{change}"
        );
    }
}

#[test]
fn an_oversized_joined_url_stays_unresolved() {
    let long = "a".repeat(3000);
    let caller = format!(
        "static class A {{ static void Go(WebApplication app) {{ B.Map(app.MapGroup(\"/{long}\")); }} }}"
    );
    let callee = format!(
        "static class B {{ internal static void Map(RouteGroupBuilder g) {{ g.MapGet(\"/{long}\", () => 1); }} }}"
    );
    let repo = common::indexed(&[("A.cs", caller.as_bytes()), ("B.cs", callee.as_bytes())]);
    let found = report(repo.path(), None, None, 20);
    let literal = format!("/{long}");
    assert_eq!(routes(&found), [(literal.as_str(), Certainty::Unresolved)]);
}

#[test]
fn an_oversized_file_blocks_only_the_methods_it_mentions() {
    for (mention, expected) in [
        ("class C { }", ("/a/x", Certainty::Inferred)),
        ("class C { global::N.D d; }", ("/a/x", Certainty::Inferred)),
        ("global using static N.B;", ("/x", Certainty::Unresolved)),
        (
            "class C { void Go(X b) { B.Map(b); } }",
            ("/x", Certainty::Unresolved),
        ),
    ] {
        let source = format!("{mention}\n{}", "// generated\n".repeat(90_000));
        assert_eq!(
            direct("static class", &source),
            [(expected.0.to_owned(), expected.1)],
            "{mention}"
        );
    }
}

#[test]
fn a_global_using_after_a_byte_order_mark_is_read() {
    let repo = common::indexed(&[
        ("GlobalUsings.cs", "\u{feff}global using static N.B;".as_bytes()),
        (
            "A.cs",
            br#"static class A { static void Go(WebApplication app) { N.B.Map(app.MapGroup("/a")); } }"#,
        ),
        (
            "B.cs",
            br#"namespace N; static class B { internal static void Map(RouteGroupBuilder g) { g.MapGet("/x", () => 1); } }"#,
        ),
        (
            "C.cs",
            br#"class C { void Go(WebApplication app) { Map(app.MapGroup("/b")); } }"#,
        ),
    ]);
    assert_eq!(
        routes(&report(repo.path(), None, None, 20)),
        [("/x", Certainty::Unresolved)]
    );
}
