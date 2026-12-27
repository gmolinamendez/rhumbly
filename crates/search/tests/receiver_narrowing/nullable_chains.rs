use super::{Link, assert_links, indexed};

const DECLARED_INDEXER: &[u8] = br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Basket { public Worker this[int index] => new Worker(); }
class Entry {
    void Normal(Basket basket) { basket[0].Ping(); }
    void Conditional(Basket basket) { basket?[0]?.Ping(); }
}
";

#[test]
fn csharp_declared_indexers_narrow_calls() {
    let workspace = indexed(&[("sample.cs", DECLARED_INDEXER)]);
    assert_links(
        workspace.path(),
        "Entry.Normal",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
}

#[test]
fn csharp_declared_indexers_narrow_null_conditional_calls() {
    let workspace = indexed(&[("sample.cs", DECLARED_INDEXER)]);
    assert_links(
        workspace.path(),
        "Entry.Conditional",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
}

#[test]
fn csharp_array_indexing_keeps_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Entry { void Run(Worker[] workers) { workers[0].Ping(); } }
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
fn null_conditional_property_chains_narrow_in_csharp_and_php() {
    for (path, source) in [
        (
            "sample.cs",
            r"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Result { public Worker Worker { get; } }
class Entry { void Run(Result result) { result?.Worker?.Ping(); } }
",
        ),
        (
            "sample.php",
            r"<?php
class Worker { function Ping() {} }
class Other { function Ping() {} }
class Result { public ?Worker $worker; }
class Entry { function Run(Result $result) { $result?->worker?->Ping(); } }
",
        ),
    ] {
        let workspace = indexed(&[(path, source.as_bytes())]);
        assert_links(
            workspace.path(),
            "Entry.Run",
            "Ping",
            2,
            &[Link::receiver_chain("Worker.Ping")],
        );
    }
}
