//! Own-type calls narrow only when nothing outside the enclosing type could answer them.

use super::{Link, assert_links, indexed};

#[test]
fn unqualified_calls_in_nested_csharp_types_reach_the_outer_type() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Outer {
    void Helper() {}
    class Inner { void Run() { Helper(); Missing(); } }
}
class Other { void Helper() {} void Missing() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Inner.Run",
        "Helper",
        2,
        &[Link::own_type("Outer.Helper")],
    );
    assert_links(
        workspace.path(),
        "Inner.Run",
        "Missing",
        1,
        &[Link::candidate("Other.Missing")],
    );
}

#[test]
fn using_static_keeps_name_candidates_for_unqualified_csharp_calls() {
    let types =
        "static class Helpers { public static void Shout() {} } class Other { void Shout() {} }";
    let plain = format!("class Owner {{ void Run() {{ Shout(); }} }} {types}");
    let imported = format!("using static Helpers; {plain}");
    let workspace = indexed(&[("sample.cs", plain.as_bytes())]);
    assert_links(workspace.path(), "Owner.Run", "Shout", 2, &[]);
    let workspace = indexed(&[("sample.cs", imported.as_bytes())]);
    assert_links(
        workspace.path(),
        "Owner.Run",
        "Shout",
        2,
        &[
            Link::candidate("Helpers.Shout"),
            Link::candidate("Other.Shout"),
        ],
    );
}

#[test]
fn php_traits_and_abstract_classes_keep_name_candidates_for_hook_calls() {
    let hooks = "class Impl { function hook() {} } class Other { function hook() {} }";
    let both = [Link::candidate("Impl.hook"), Link::candidate("Other.hook")];
    for (declaration, enclosing) in [
        (
            "trait Shell { use Nothing; function run() { $this->hook(); } }",
            "Shell.run",
        ),
        (
            "abstract class Shell { function run() { $this->hook(); } }",
            "Shell.run",
        ),
    ] {
        let workspace = indexed(&[(
            "sample.php",
            format!("<?php {declaration} {hooks}").as_bytes(),
        )]);
        assert_links(workspace.path(), enclosing, "hook", 2, &both);
    }
    // A concrete class cannot receive the member from elsewhere, so its call is narrowed out.
    let concrete = format!("<?php class Shell {{ function run() {{ $this->hook(); }} }} {hooks}");
    let workspace = indexed(&[("sample.php", concrete.as_bytes())]);
    assert_links(workspace.path(), "Shell.run", "hook", 2, &[]);
}

#[test]
fn an_uncertain_chain_never_narrows_even_when_a_definer_is_found() {
    let bases = (0..65)
        .map(|index| format!("I{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let service = format!("class Service : {bases} {{ public void Ping() {{}} }}");
    let workspace = indexed(&[
        ("type.cs", service.as_bytes()),
        (
            "calls.cs",
            br"
class Other { public void Ping() {} }
class Entry { void Run(Service service) { service.Ping(); } }
",
        ),
    ]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[
            Link::candidate("Other.Ping"),
            Link::candidate("Service.Ping"),
        ],
    );
}

#[test]
fn extensions_on_a_type_parameter_apply_to_any_receiver() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Service {}
static class Extensions {
    public static void Shout<T>(this T value) {}
    public static void Whisper(this object value) {}
}
class Other { void Shout() {} void Whisper() {} }
class Entry { void Run(Service service) { service.Shout(); service.Whisper(); } }
",
    )]);
    for (name, target) in [
        ("Shout", "Extensions.Shout"),
        ("Whisper", "Extensions.Whisper"),
    ] {
        assert_links(
            workspace.path(),
            "Entry.Run",
            name,
            2,
            &[Link::receiver_type(target)],
        );
    }
}
