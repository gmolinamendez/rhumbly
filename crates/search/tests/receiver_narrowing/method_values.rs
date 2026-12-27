//! C# methods passed as arguments: they reach a method through type evidence, never by name.

use super::{callees, callers, indexed, query};
use rhumbly_core::ReferenceKind;
use rhumbly_search::calls::{CallQuery, CallResults};
use std::path::Path;

const HANDLERS: &str = r#"
public static class Login { public static string Handle() => ""; }
public static class Logout { public static string Handle() => ""; }
public class User { public string Name { get; } public string Handle { get; } }
public class Service { public string Execute() => ""; }
"#;

fn workspace(routes: &str) -> tempfile::TempDir {
    let routes = format!("{HANDLERS}{routes}");
    indexed(&[("sample.cs", routes.as_bytes())])
}

/// Qualified names of the definitions that hold a method value reaching `method`.
fn value_callers(root: &Path, method: &str) -> Vec<String> {
    let results = query(root, method, CallQuery::Callers { depth: 1 }, false);
    let mut names: Vec<_> = callers(&results)
        .iter()
        .filter(|group| {
            group
                .links
                .iter()
                .all(|link| link.site.kind == ReferenceKind::MethodValue)
        })
        .filter_map(|group| Some(group.caller.as_ref()?.qualified_name.clone()))
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn csharp_handler_arguments_reach_their_method() {
    let workspace = workspace(
        r#"
public class Routes {
    static string Own() => "";
    void Static(App app) { app.MapPost("/login", Login.Handle); }
    void Bare(App app) { app.MapGet("/own", Own); }
    void This(App app) { app.MapGet("/own", this.Own); }
    void Local(App app) { string Inner() => ""; app.MapGet("/inner", Inner); }
    void Instance(Pool pool, Service service) { pool.Run(service.Execute); }
}
"#,
    );
    let root = workspace.path();
    assert_eq!(value_callers(root, "Login.Handle"), ["Routes.Static"]);
    assert_eq!(value_callers(root, "Logout.Handle"), [""; 0]);
    assert_eq!(
        value_callers(root, "Routes.Own"),
        ["Routes.Bare", "Routes.This"]
    );
    assert_eq!(value_callers(root, "Inner"), ["Routes.Local"]);
    assert_eq!(value_callers(root, "Service.Execute"), ["Routes.Instance"]);
}

#[test]
fn csharp_arguments_that_name_no_known_method_are_not_references() {
    let workspace = workspace(
        r#"
public class Routes {
    static string Own() => "";
    void Property(User user) { Log(user.Handle); }
    void Unknown(App app) { app.MapGet("/", Elsewhere.Handle); }
    void Untyped(App app) { var value = Load(); app.MapGet("/", value.Handle); }
    void Parameter(string Own) { Log(Own); }
    void Text() { Log(nameof(Login.Handle)); }
}
"#,
    );
    let root = workspace.path();
    assert_eq!(value_callers(root, "Login.Handle"), [""; 0]);
    assert_eq!(value_callers(root, "Logout.Handle"), [""; 0]);
    assert_eq!(value_callers(root, "Routes.Own"), [""; 0]);
    let refs = query(root, "Handle", CallQuery::Refs { qualifier: None }, false);
    assert!(matches!(refs, CallResults::Refs(sites) if sites.is_empty()));
    let results = query(root, "Routes.Property", CallQuery::Callees, false);
    let names: Vec<_> = callees(&results)
        .iter()
        .map(|callee| callee.site.name.as_str())
        .collect();
    assert_eq!(names, ["Log"]);
}

#[test]
fn csharp_property_arguments_do_not_reach_methods_that_share_the_name() {
    let workspace = workspace(
        r#"
public class Order { public decimal Total { get; } }
public static class Extensions { public static decimal Total(this Order order, int count) => count; }
public class Report { public decimal Sum() => 0; }
public class Monthly : Report { public new decimal Sum { get; } }
public class Entry {
    void Extended(Order order) { Log(order.Total); }
    void Hidden(Monthly report) { Log(report.Sum); }
}
"#,
    );
    let root = workspace.path();
    assert_eq!(value_callers(root, "Extensions.Total"), [""; 0]);
    assert_eq!(value_callers(root, "Report.Sum"), [""; 0]);
}
