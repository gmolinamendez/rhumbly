use super::{Link, assert_links, indexed};

#[test]
fn csharp_var_cast_and_as_narrow_to_the_named_type() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Cast(object value) { var clock = (Clock)value; clock.Format(); }
    void As(object value) { var clock = value as Clock; clock.Format(); }
    void Wrapped(object value) { var clock = ((Clock)value)!; clock.Format(); }
    void Nullable(object value) { var clock = (Clock?)value; clock.Format(); }
}
",
    )]);
    for method in ["Entry.Cast", "Entry.As", "Entry.Wrapped", "Entry.Nullable"] {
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
fn csharp_var_generic_cast_keeps_the_arity_suffix() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Box<T> { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Run(object value) { var box = (Box<int>)value; box.Format(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Format",
        2,
        &[Link::receiver_type("Box.Format")],
    );
}

#[test]
fn csharp_var_cast_keeps_name_matches_when_the_type_is_not_usable() {
    let candidates = [
        Link::candidate("Clock.Format"),
        Link::candidate("Other.Format"),
    ];
    let cases = [
        (
            "alias.cs",
            r"
using Alias = Clock;
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Run(object value) { var clock = (Alias)value; clock.Format(); }
}
",
        ),
        (
            "dynamic.cs",
            r"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Run(object value) { var clock = (dynamic)value; clock.Format(); }
}
",
        ),
        (
            "array.cs",
            r"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Run(object value) { var clock = (Clock[])value; clock.Format(); }
}
",
        ),
        (
            "parameter.cs",
            r"
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Entry {
    void Run<T>(object value) { var item = (T)value; item.Format(); }
}
",
        ),
    ];
    for (file, source) in cases {
        let workspace = indexed(&[(file, source.as_bytes())]);
        assert_links(workspace.path(), "Entry.Run", "Format", 2, &candidates);
    }
}

const AWAITED_RECEIVERS: &str = r"
using System.Threading.Tasks;
class Clock { public void Format() {} }
class Other { public void Format() {} }
class Service {
    public Task<Clock> LoadAsync() => null;
    public System.Threading.Tasks.ValueTask<Clock> ValueAsync() => default;
    public Task UnknownAsync() => null;
}
";

#[test]
fn awaited_framework_results_narrow_receivers_to_the_written_result() {
    for (body, expected) in [
        (
            "var result = await new Service().LoadAsync(); result.Format();",
            Link::receiver_chain("Clock.Format"),
        ),
        (
            "(await service.ValueAsync()).Format();",
            Link::receiver_chain("Clock.Format"),
        ),
        (
            "(await pending).Format();",
            Link::receiver_type("Clock.Format"),
        ),
        (
            "var result = await pending; result.Format();",
            Link::receiver_type("Clock.Format"),
        ),
    ] {
        assert_awaited_receiver(body, &[expected]);
    }
}

#[test]
fn unknown_or_rebound_awaited_results_keep_name_candidates() {
    let candidates = [
        Link::candidate("Clock.Format"),
        Link::candidate("Other.Format"),
    ];
    for body in [
        "var result = await service.UnknownAsync(); result.Format();",
        "var result = await service.LoadAsync(); result = null; result.Format();",
    ] {
        assert_awaited_receiver(body, &candidates);
    }
}

fn assert_awaited_receiver(body: &str, expected: &[Link<'_>]) {
    let source = format!(
        "{AWAITED_RECEIVERS} class Entry {{
            async Task Run(Service service, System.Threading.Tasks.Task<Clock> pending) {{ {body} }}
        }}"
    );
    let workspace = indexed(&[("sample.cs", source.as_bytes())]);
    assert_links(workspace.path(), "Entry.Run", "Format", 2, expected);
}
