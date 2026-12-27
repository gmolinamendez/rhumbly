use super::{Link, assert_links, indexed, support::assert_links_with_limits};
use rhumbly_search::calls::CallLimits;

const OTHER_AND_WORKER: &[Link<'static>] = &[
    Link::candidate("Other.Ping"),
    Link::candidate("Worker.Ping"),
];

#[test]
fn csharp_static_receivers_use_repository_types_and_keep_external_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Service { public static void Ping() {} }
class Other { public static void Ping() {} }
class Entry {
    void Repository() { Service.Ping(); }
    void External() { Framework.Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Repository",
        "Ping",
        2,
        &[Link::receiver_type("Service.Ping")],
    );
    assert_links(
        workspace.path(),
        "Entry.External",
        "Ping",
        2,
        &[
            Link::candidate("Other.Ping"),
            Link::candidate("Service.Ping"),
        ],
    );
}

#[test]
fn csharp_value_bindings_shadow_static_receiver_names() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Service { public static void Ping() {} }
class Worker { public void Ping() {} }
class Entry {
    void Parameter(Worker Service) { Service.Ping(); }
}
class Untyped {
    dynamic Service { get; set; }
    void Property() { Service.Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Parameter",
        "Ping",
        2,
        &[Link::receiver_type("Worker.Ping")],
    );
    assert_links(
        workspace.path(),
        "Untyped.Property",
        "Ping",
        2,
        &[
            Link::candidate("Service.Ping"),
            Link::candidate("Worker.Ping"),
        ],
    );
}

#[test]
fn csharp_property_chains_select_the_final_types_nearest_definer() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Base { public virtual void Ping() {} }
class Worker : Base { public override void Ping() {} }
class Result { public Worker Worker { get; } }
class Entry { void Run(Result result) { result.Worker.Ping(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
}

#[test]
fn csharp_this_getter_return_narrows_a_call_result_receiver() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Entry {
    Worker GetWorker() => new Worker();
    void Run() { this.GetWorker().Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
}

#[test]
fn php_getter_return_narrows_a_call_result_receiver_case_insensitively() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Worker { function Ping() {} }
class Other { function Ping() {} }
class Entry {
    function GetWorker(): Worker { return new Worker(); }
    function Run() { $this->gEtWoRkEr()->Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
}

#[test]
fn conflicting_member_value_types_keep_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
namespace First { class Result { public Worker Worker { get; } } }
namespace Second { class Result { public Other Worker { get; } } }
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Entry { void Run(First.Result result) { result.Worker.Ping(); } }
",
    )]);
    assert_links(workspace.path(), "Entry.Run", "Ping", 2, OTHER_AND_WORKER);
}

#[test]
fn external_chain_steps_keep_candidates_while_direct_external_types_follow_c3() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Result { public Framework.Client Client { get; } }
class Worker { public void Ping() {} }
static class Extensions {
    public static void Ping(this Framework.Client client) {}
}
class Entry {
    void Direct(Framework.Client client) { client.Ping(); }
    void Chained(Result result) { result.Client.Config.Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Direct",
        "Ping",
        2,
        &[Link::receiver_type("Extensions.Ping")],
    );
    assert_links(
        workspace.path(),
        "Entry.Chained",
        "Ping",
        2,
        &[
            Link::candidate("Extensions.Ping"),
            Link::candidate("Worker.Ping"),
        ],
    );
}

#[test]
fn four_chain_members_narrow_and_five_keep_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Worker { public Worker Next { get; } public void Ping() {} }
class Other { public void Ping() {} }
class Entry {
    void AtLimit(Worker worker) { worker.Next.Next.Next.Next.Ping(); }
    void OverLimit(Worker worker) { worker.Next.Next.Next.Next.Next.Ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.AtLimit",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
    assert_links(
        workspace.path(),
        "Entry.OverLimit",
        "Ping",
        2,
        OTHER_AND_WORKER,
    );
}

const CHAIN_CALL: &[u8] = br"
class Worker { public void Ping() {} }
class Other { public void Ping() {} }
class Entry { void Run(Result result) { result.Worker.Ping(); } }
";

#[test]
fn a_partial_member_extraction_keeps_name_candidates() {
    let declaration = "class Result { public Worker Worker { get; } }";
    let excess_bases = (0..65)
        .map(|index| format!("I{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let complete = indexed(&[
        ("member.cs", declaration.as_bytes()),
        ("call.cs", CHAIN_CALL),
    ]);
    let incomplete_lookup =
        format!("class Partial : {excess_bases} {{ public Worker Worker {{ get; }} }}");
    let partial = indexed(&[
        ("member.cs", declaration.as_bytes()),
        ("call.cs", CHAIN_CALL),
        ("partial.cs", incomplete_lookup.as_bytes()),
    ]);
    assert_links(
        complete.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
    assert_links(partial.path(), "Entry.Run", "Ping", 2, OTHER_AND_WORKER);
}

#[test]
fn a_capped_member_lookup_keeps_name_candidates() {
    let workspace = indexed(&[
        ("call.cs", CHAIN_CALL),
        (
            "member.cs",
            br"
class Result { public Worker Worker { get; } }
class Other1 { public Worker Worker { get; } }
class Other2 { public Worker Worker { get; } }
class Other3 { public Worker Worker { get; } }
class Other4 { public Worker Worker { get; } }
class Other5 { public Worker Worker { get; } }
",
        ),
    ]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_chain("Worker.Ping")],
    );
    let reports = assert_links_with_limits(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        OTHER_AND_WORKER,
        CallLimits {
            count_cap: 4,
            ..CallLimits::default()
        },
    );
    for report in reports {
        assert!(!report.truncation_reasons.contains("candidate_cap"));
    }
}

#[test]
fn csharp_external_final_value_uses_c3_extension_rules() {
    let workspace = indexed(&[(
        "source.cs",
        br"
class Result { public Framework.Client Client { get; } }
static class Extensions { public static void Ping(this Framework.Client client) {} }
class Other { public void Ping() {} }
class Entry { public void Run(Result result) { result.Client.Ping(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Ping",
        2,
        &[Link::receiver_chain("Extensions.Ping")],
    );
}
