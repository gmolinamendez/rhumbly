use super::{Link, assert_links, indexed};

#[test]
fn csharp_scoped_heads_narrow_only_when_enclosing_hierarchies_are_complete_and_unshadowed() {
    let narrowed = [scoped_link()];
    let candidates = [
        Link::candidate("Other.Ping"),
        Link::candidate("Service.Ping"),
    ];
    for (source, extra, enclosing, expected) in [
        (
            "class Entry : Base { void Run() { @Service.Ping(); } }",
            "class Base {}",
            "Entry.Run",
            narrowed.as_slice(),
        ),
        (
            "class Entry : Base { class Nested { void Run() { Service.Ping(); } } }",
            "class Base { protected dynamic @Service { get; } }",
            "Entry.Nested.Run",
            candidates.as_slice(),
        ),
        (
            "class Entry : Base { void Run() { Service.Ping(); } }",
            "class Base { protected event System.Action Service { add {} remove {} } }",
            "Entry.Run",
            candidates.as_slice(),
        ),
        (
            "class Entry : ExternalBase { void Run() { Service.Ping(); } }",
            "",
            "Entry.Run",
            candidates.as_slice(),
        ),
    ] {
        let definitions = format!(
            "{extra}
            class Service {{ public static void Ping() {{}} }}
            class Other {{ public static void Ping() {{}} }}"
        );
        let workspace = indexed(&[
            ("call.cs", source.as_bytes()),
            ("definitions.cs", definitions.as_bytes()),
        ]);
        assert_links(workspace.path(), enclosing, "Ping", 2, expected);
    }
}

#[test]
fn csharp_inherited_positional_record_properties_shadow_scoped_heads() {
    let workspace = indexed(&[
        (
            "call.cs",
            br"
record Entry : Base {
    Entry() : base(new Worker()) {}
    void Run() { Service.Ping(); }
}",
        ),
        (
            "definitions.cs",
            br"
record Base(Worker Service);
class Worker { public void Ping() {} }
class Service { public static void Ping() {} }
class Other { public static void Ping() {} }
",
        ),
    ]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        3,
        &[
            Link::candidate("Other.Ping"),
            Link::candidate("Service.Ping"),
            Link::candidate("Worker.Ping"),
        ],
    );
}

#[test]
fn csharp_partial_scopes_keep_name_candidates_regardless_of_other_parts() {
    // B1(b) suppresses the static head without examining other partial declarations.
    let candidates = [
        Link::candidate("Other.Ping"),
        Link::candidate("Service.Ping"),
    ];
    let nested_candidates = [
        Link::candidate("Entry.Service.Ping"),
        Link::candidate("Other.Ping"),
        Link::candidate("Service.Ping"),
    ];
    for (other_member, expected) in [
        ("dynamic Service { get; }", candidates.as_slice()),
        (
            "class Service { public static void Ping() {} }",
            nested_candidates.as_slice(),
        ),
        ("int OtherMember;", candidates.as_slice()),
    ] {
        let definitions = format!(
            "partial class Entry {{ {other_member} }}
            class Service {{ public static void Ping() {{}} }}
            class Other {{ public static void Ping() {{}} }}"
        );
        let workspace = indexed(&[
            (
                "call.cs",
                br"partial class Entry { void Run() { Service.Ping(); } }",
            ),
            ("definitions.cs", definitions.as_bytes()),
        ]);
        assert_links(
            workspace.path(),
            "Entry.Run",
            "Ping",
            expected.len(),
            expected,
        );
    }
}

#[test]
fn csharp_scoped_heads_keep_name_candidates_when_shadow_lookup_is_capped() {
    use super::support::assert_links_with_limits;
    use rhumbly_search::calls::CallLimits;

    let workspace = indexed(&[(
        "sample.cs",
        br"
class Entry : Base { void Run() { Service.Ping(); } }
class Base {}
class Service { public static void Ping() {} }
class Other { public static void Ping() {} }
class First { int Service; }
class Second { int Service; }
class Third { int Service; }
class Fourth { int Service; }
class Fifth { int Service; }
",
    )]);
    assert_links(workspace.path(), "Entry.Run", "Ping", 2, &[scoped_link()]);
    assert_links_with_limits(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[
            Link::candidate("Other.Ping"),
            Link::candidate("Service.Ping"),
        ],
        CallLimits {
            count_cap: 4,
            ..CallLimits::default()
        },
    );
}

#[test]
fn csharp_scoped_heads_keep_name_candidates_when_enclosing_types_exceed_the_walk_limit() {
    let definitions = br"
class Base {}
class Service { public static void Ping() {} }
class Other { public static void Ping() {} }
";
    let narrowed = [scoped_link()];
    let candidates = [
        Link::candidate("Other.Ping"),
        Link::candidate("Service.Ping"),
    ];
    for (outer_types, expected) in [(7, narrowed.as_slice()), (8, candidates.as_slice())] {
        let names: Vec<_> = (0..outer_types)
            .map(|index| format!("Outer{index}"))
            .collect();
        let openings = names
            .iter()
            .map(|name| format!("class {name} {{ "))
            .collect::<String>();
        let closings = " }".repeat(outer_types);
        let source = format!(
            "{openings}class Entry : Base {{ void Run() {{ Service.Ping(); }} }}{closings}"
        );
        let enclosing = format!("{}.Entry.Run", names.join("."));
        let workspace = indexed(&[
            ("call.cs", source.as_bytes()),
            ("definitions.cs", definitions),
        ]);
        assert_links(workspace.path(), &enclosing, "Ping", 2, expected);
    }
}

fn scoped_link() -> Link<'static> {
    Link {
        resolver: "rhumbly.receivertype/4",
        ..Link::receiver_type("Service.Ping")
    }
}
