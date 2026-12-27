use super::{Link, assert_links, indexed};

#[test]
fn csharp_explicit_type_arguments_preserve_method_and_static_type_chain_steps() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public void Ping<T>() {} }
class Other { public void Ping<T>() {} }
class Factory { public Worker Make<T>() => new Worker(); }
class Policy<T> { public static Worker Make<E>() => new Worker(); }
interface IEntry {}
class Entry : IEntry {
    void Instance(Factory factory) { factory.Make<int>().Ping<int>(); }
    void Scoped() { Policy<int>.Make<string>().Ping<int>(); }
}
class Plain {
    void Static() { Policy<int>.Make<string>().Ping<int>(); }
}
",
    )]);
    for enclosing in ["Entry.Instance", "Entry.Scoped", "Plain.Static"] {
        assert_links(
            workspace.path(),
            enclosing,
            "Ping",
            2,
            &[Link::receiver_chain("Worker.Ping")],
        );
    }
}

#[test]
fn csharp_generic_and_non_generic_overloads_with_different_returns_keep_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Factory {
    public Worker Make<T>() => new Worker();
    public Other Make() => new Other();
}
class Entry {
    void Run(Factory factory) { factory.Make<int>().Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[
            Link::candidate("Other.Ping"),
            Link::candidate("Worker.Ping"),
        ],
    );
}

#[test]
fn csharp_type_parameter_and_sentinel_results_keep_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Factory {
    public T Make<T>() => default;
    public dynamic Load<T>() => null;
}
class Entry {
    void Generic(Factory factory) { factory.Make<Worker>().Ping(); }
    void Sentinel(Factory factory) { factory.Load<Worker>().Ping(); }
}
",
    )]);
    for enclosing in ["Entry.Generic", "Entry.Sentinel"] {
        assert_links(
            workspace.path(),
            enclosing,
            "Ping",
            2,
            &[
                Link::candidate("Other.Ping"),
                Link::candidate("Worker.Ping"),
            ],
        );
    }
}

#[test]
fn csharp_null_forgiving_receivers_keep_direct_and_chain_narrowing() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Factory { public Worker Worker { get; } }
class Entry {
    Worker? _source;
    void Direct() { _source!.Ping(); }
    void Chained(Factory? factory) { factory!.Worker!.Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Direct",
        "Ping",
        2,
        &[Link::receiver_type("Worker.Ping")],
    );
    assert_links(
        workspace.path(),
        "Entry.Chained",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
}
