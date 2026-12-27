use super::{Link, assert_links, indexed};

#[test]
fn csharp_declared_foreach_out_catch_and_is_narrow_to_that_type() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Each(Clock[] items) { foreach (Clock item in items) item.Format(); }
    void Out() { Take(out Clock item); item.Format(); }
    void Take(out Clock item) { item = null; }
    void Caught() { try {} catch (Clock item) { item.Format(); } }
    void Pattern(object value) { if (value is Clock item) item.Format(); }
}
",
    )]);
    for method in ["Entry.Each", "Entry.Out", "Entry.Caught", "Entry.Pattern"] {
        assert_links(
            workspace.path(),
            method,
            "Format",
            2,
            &[Link::receiver_type("Clock.Format")],
        );
    }
}

#[test]
fn csharp_implicit_foreach_keeps_name_matches() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Each(Clock[] items) { foreach (var item in items) item.Format(); }
    void Out() { Take(out var item); item.Format(); }
    void Take(out Clock item) { item = null; }
}
",
    )]);
    let candidates = [
        Link::candidate("Clock.Format"),
        Link::candidate("Other.Format"),
    ];
    assert_links(workspace.path(), "Entry.Each", "Format", 2, &candidates);
    assert_links(workspace.path(), "Entry.Out", "Format", 2, &candidates);
}

#[test]
fn csharp_foreach_and_out_evidence_is_limited_to_each_binding() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Loops(Clock[] clocks, Other[] others) {
        foreach (Clock item in clocks) item.Format();
        foreach (Other item in others) item.Format();
    }
    void Out() {
        { Take(out Clock item); item.Format(); }
        { Take(out Other item); item.Format(); }
    }
    void Take(out Clock item) { item = null; }
    void Take(out Other item) { item = null; }
}
",
    )]);
    for method in ["Entry.Loops", "Entry.Out"] {
        let results = super::query(workspace.path(), method, super::CallQuery::Callees, false);
        let mut links: Vec<_> = super::callees(&results)
            .iter()
            .filter(|call| call.site.name == "Format")
            .map(|call| {
                assert_eq!(call.total.count, 2, "{method}");
                assert_eq!(call.targets.len(), 1, "{method}");
                Link::from_target(&call.targets[0])
            })
            .collect();
        links.sort_unstable_by_key(|link| link.target);
        assert_eq!(
            links,
            [
                Link::receiver_type("Clock.Format"),
                Link::receiver_type("Other.Format")
            ],
            "{method}"
        );
    }
}

#[test]
fn csharp_foreach_collection_uses_the_outer_binding() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Clock { public Clock[] Items() => null; }
class Catalog { public Clock[] Items() => null; }
class Entry {
    Catalog item;
    void Each() { foreach (Clock item in item.Items()) {} }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Each",
        "Items",
        2,
        &[Link::receiver_type("Catalog.Items")],
    );
}
