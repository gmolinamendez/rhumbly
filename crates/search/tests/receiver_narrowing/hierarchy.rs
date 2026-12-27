use super::{Link, assert_links, callees, indexed, query};
use rhumbly_search::calls::CallQuery;

#[test]
fn typed_receivers_select_nearest_definers() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
namespace Example;
class Root { public virtual void Ping() {} public void Pong() {} }
class Middle : Root { public override void Ping() {} }
class Leaf : Middle {}
class Other { public void Ping() {} public void Pong() {} }
class Entry {
    void Run(Leaf leaf) { leaf.Ping(); leaf.Pong(); }
}
",
    )]);
    for (name, count, target) in [("Ping", 3, "Middle.Ping"), ("Pong", 2, "Root.Pong")] {
        assert_links(
            workspace.path(),
            "Entry.Run",
            name,
            count,
            &[Link::receiver_type(&format!("Example.{target}"))],
        );
    }
}

#[test]
fn extensions_match_external_and_inherited_receiver_types() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Base {}
class Child : Base {}
class Other { public void Ping() {} }
static class ExternalExtensions {
    public static void Ping(this Framework.List<int> receiver) {}
}
static class BaseExtensions {
    public static void Ping(this Base receiver) {}
}
class Entry {
    void External(Framework.List<int> receiver) { receiver.Ping(); }
    void Inherited(Child receiver) { receiver.Ping(); }
}
",
    )]);
    for (method, target) in [
        ("Entry.External", "ExternalExtensions.Ping"),
        ("Entry.Inherited", "BaseExtensions.Ping"),
    ] {
        assert_links(
            workspace.path(),
            method,
            "Ping",
            3,
            &[Link::receiver_type(target)],
        );
    }
}

#[test]
fn php_trait_members_participate_in_the_case_insensitive_chain() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
trait Behavior { function ping() {} }
class Service { use bEhAvIoR; }
class Other { function ping() {} }
function run(sErViCe $service) { $service->ping(); }
",
    )]);
    assert_links(
        workspace.path(),
        "run",
        "ping",
        2,
        &[Link::receiver_type("Behavior.ping")],
    );
}

#[test]
fn incomplete_chains_keep_name_candidates_where_complete_chains_abstain() {
    let truncated_bases = (0..65)
        .map(|index| format!("I{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let truncated = format!("class Service : {truncated_bases} {{}}");
    for (declaration, expected) in [
        (
            "class Service : External {}",
            &[Link::candidate("Other.Ping")][..],
        ),
        (truncated.as_str(), &[Link::candidate("Other.Ping")][..]),
        ("class Service {}", &[][..]),
    ] {
        let workspace = indexed(&[
            ("type.cs", declaration.as_bytes()),
            (
                "calls.cs",
                br"
class Other { public void Ping() {} }
class Entry { void Run(Service service) { service.Ping(); } }
",
            ),
        ]);
        assert_links(workspace.path(), "Entry.Run", "Ping", 1, expected);
    }
}

#[test]
fn equally_near_types_with_the_same_last_segment_keep_all_definers() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
namespace First { class Service { public void Ping() {} } }
namespace Second { class Service { public void Ping() {} } }
class Other { public void Ping() {} }
class Entry { void Run(First.Service service) { service.Ping(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        3,
        &[
            Link::receiver_type("First.Service.Ping"),
            Link::receiver_type("Second.Service.Ping"),
        ],
    );
}

#[test]
fn own_type_calls_to_members_inherited_from_outside_the_repo_are_narrowed_out() {
    for (path, source, enclosing, name) in [
        (
            "sample.cs",
            "class Owner : Framework.Controller { void Run() { Ok(); this.Ok(); } }
             class Other { void Ok() {} }",
            "Owner.Run",
            "Ok",
        ),
        (
            "sample.php",
            "<?php class Owner extends Framework\\Controller { function run() { $this->ok(); parent::ok(); } }
             class Other { function ok() {} }",
            "Owner.run",
            "ok",
        ),
    ] {
        let workspace = indexed(&[(path, source.as_bytes())]);
        let results = query(
            workspace.path(),
            enclosing,
            CallQuery::Callees,
            false,
        );
        let sites: Vec<_> = callees(&results)
            .iter()
            .filter(|call| call.site.name == name)
            .collect();
        assert_eq!(sites.len(), 2, "{path}");
        assert!(
            sites.iter().all(|call| !call.unresolved
                && call.targets.is_empty()
                && call.targets_excluded_narrowing == call.total.count),
            "{path}"
        );
    }
}

#[test]
fn own_type_calls_link_extension_methods_declared_for_the_chain() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Base {}
class Owner : Base { void Run() { this.Shout(); } }
static class Extensions { public static void Shout(this Base value) {} }
static class Unrelated { public static void Shout(this Elsewhere value) {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Owner.Run",
        "Shout",
        2,
        &[Link::own_type("Extensions.Shout")],
    );
}

#[test]
fn external_receivers_may_inherit_extensions_declared_on_other_external_types() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Repo {}
static class Extensions {
    public static void Check(this Framework.LambdaExpression value) {}
    public static void Check(this Repo value) {}
}
class Entry { void Run(Framework.Expression expression) { expression.Check(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Check",
        2,
        &[Link::receiver_type("Extensions.Check")],
    );
}
