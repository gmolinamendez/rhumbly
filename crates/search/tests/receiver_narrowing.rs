#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

#[path = "receiver_narrowing/arity.rs"]
mod arity;
#[path = "receiver_narrowing/chains.rs"]
mod chains;
#[path = "receiver_narrowing/csharp_declared.rs"]
mod csharp_declared;
#[path = "receiver_narrowing/csharp_injected.rs"]
mod csharp_injected;
#[path = "receiver_narrowing/csharp_var.rs"]
mod csharp_var;
#[path = "receiver_narrowing/generic_chains.rs"]
mod generic_chains;
#[path = "receiver_narrowing/hierarchy.rs"]
mod hierarchy;
#[path = "receiver_narrowing/locals.rs"]
mod locals;
#[path = "receiver_narrowing/malformed_paths.rs"]
mod malformed_paths;
#[path = "receiver_narrowing/method_values.rs"]
mod method_values;
#[path = "receiver_narrowing/nullable_chains.rs"]
mod nullable_chains;
#[path = "receiver_narrowing/own_type.rs"]
mod own_type;
#[path = "receiver_narrowing/php_arity.rs"]
mod php_arity;
#[path = "receiver_narrowing/php_global_types.rs"]
mod php_global_types;
#[path = "receiver_narrowing/php_instanceof.rs"]
mod php_instanceof;
#[path = "receiver_narrowing/php_properties.rs"]
mod php_properties;
#[path = "receiver_narrowing/php_qualified.rs"]
mod php_qualified;
#[path = "receiver_narrowing/php_static_calls.rs"]
mod php_static_calls;
#[path = "receiver_narrowing/rust_macros.rs"]
mod rust_macros;
#[path = "receiver_narrowing/rust_traits.rs"]
mod rust_traits;
#[path = "receiver_narrowing/scoped_heads.rs"]
mod scoped_heads;
#[path = "receiver_narrowing/scoped_policy_locals.rs"]
mod scoped_policy_locals;
#[path = "receiver_narrowing/support.rs"]
mod support;
#[path = "receiver_narrowing/type_arity.rs"]
mod type_arity;
#[path = "receiver_narrowing/type_arity_members.rs"]
mod type_arity_members;

use common::indexed;
use rhumbly_search::calls::CallQuery;
use support::{Link, assert_links, callees, callers, query};

#[test]
fn own_type_calls_keep_matching_members_in_both_directions() {
    for (path, source, enclosing, cases) in [
        (
            "sample.rs",
            r"
struct Owner;
impl Owner {
    fn run(&self) { self.ping(); Self::build(); }
    fn ping(&self) {}
    fn build() {}
}
struct Other;
impl Other { fn ping(&self) {} fn build() {} }
",
            "Owner.run",
            [("ping", "Owner.ping"), ("build", "Owner.build")],
        ),
        (
            "sample.cs",
            r"
class Owner {
    void Run() { this.Ping(); Build(); }
    void Ping() {}
    void Build() {}
}
class Other { void Ping() {} void Build() {} }
",
            "Owner.Run",
            [("Ping", "Owner.Ping"), ("Build", "Owner.Build")],
        ),
        (
            "sample.php",
            r"<?php
class Owner {
    function run() { $this->ping(); static::build(); }
    function PING() {}
    static function Build() {}
}
class Other { function Ping() {} static function build() {} }
",
            "Owner.run",
            [("ping", "Owner.PING"), ("build", "Owner.Build")],
        ),
    ] {
        let workspace = indexed(&[(path, source.as_bytes())]);
        for (called_name, target) in cases {
            let link = if path.ends_with(".rs") {
                Link::rust_own_type(target)
            } else {
                Link::own_type(target)
            };
            assert_links(workspace.path(), enclosing, called_name, 2, &[link]);
        }
    }
}

#[test]
fn implicit_this_can_link_to_a_local_function() {
    let workspace = indexed(&[(
        "sample.cs",
        b"class Owner { void Run() { Ping(); void Ping() {} } } class Other { void Ping() {} }",
    )]);
    assert_links(
        workspace.path(),
        "Owner.Run",
        "Ping",
        2,
        &[Link::own_type("Owner.Run.Ping")],
    );
}

#[test]
fn own_type_calls_find_inherited_members_and_keep_rust_name_matches() {
    for (path, source, expected) in [
        (
            "sample.rs",
            "struct Owner; impl Owner { fn run(&self) { self.ping(); } }
             struct Base; impl Base { fn ping(&self) {} } struct Other; impl Other { fn ping(&self) {} }",
            vec![Link::candidate("Base.ping"), Link::candidate("Other.ping")],
        ),
        (
            "sample.cs",
            "class Owner : Base { void run() { ping(); } }
             class Base { protected void ping() {} } class Other { void ping() {} }",
            vec![Link::own_type("Base.ping")],
        ),
        (
            "sample.php",
            "<?php class Owner extends Base { function run() { $this->ping(); } }
             class Base { function ping() {} } class Other { function ping() {} }",
            vec![Link::own_type("Base.ping")],
        ),
    ] {
        let workspace = indexed(&[(path, source.as_bytes())]);
        assert_links(
            workspace.path(),
            "Owner.run",
            "ping",
            2,
            &expected,
        );
    }
}

#[test]
fn parent_calls_exclude_members_of_the_enclosing_type() {
    for (path, source) in [
        (
            "sample.cs",
            "class Owner : Base { void run() { base.ping(); base.ownOnly(); } protected override void ping() {} void ownOnly() {} }
             class Base { protected virtual void ping() {} } class Other { void ping() {} }",
        ),
        (
            "sample.php",
            "<?php class Owner extends Base { function run() { parent::ping(); parent::ownOnly(); } static function ping() {} static function ownOnly() {} }
             class Base { static function ping() {} } class Other { static function ping() {} }",
        ),
    ] {
        let workspace = indexed(&[(path, source.as_bytes())]);
        assert_links(workspace.path(), "Owner.run", "ping", 3, &[Link::own_type("Base.ping")]);
        assert_links(workspace.path(), "Owner.run", "ownOnly", 1, &[]);
    }
}

#[test]
fn external_receivers_keep_rust_candidates_and_leave_other_calls_unresolved() {
    for (path, source, enclosing) in [
        (
            "sample.rs",
            r"
struct Service;
impl Service { fn ping(&self) {} }
struct Other;
impl Other { fn ping(&self) {} }
fn run(worker: &Service) { worker.ping(); }
fn fallback(worker: &External) { worker.ping(); }
",
            "run",
        ),
        (
            "sample.cs",
            r"
class Service { public void ping() {} }
class Other { public void ping() {} }
class Owner {
    void run(Service worker) { worker.ping(); }
    void fallback(External worker) { worker.ping(); }
}
",
            "Owner.run",
        ),
        (
            "sample.php",
            r"<?php
class Service { function ping() {} }
class Other { function ping() {} }
function run(sErViCe $worker) { $worker->ping(); }
function fallback(External $worker) { $worker->ping(); }
",
            "run",
        ),
    ] {
        let workspace = indexed(&[(path, source.as_bytes())]);
        let typed = if path.ends_with(".rs") {
            Link::rust_receiver_type("Service.ping")
        } else {
            Link::receiver_type("Service.ping")
        };
        assert_links(workspace.path(), enclosing, "ping", 2, &[typed]);
        let fallback = if path.ends_with(".cs") {
            "Owner.fallback"
        } else {
            "fallback"
        };
        let expected_external = if path.ends_with(".rs") {
            vec![
                Link::candidate("Other.ping"),
                Link::candidate("Service.ping"),
            ]
        } else {
            Vec::new()
        };
        assert_links(workspace.path(), fallback, "ping", 2, &expected_external);
        let results = query(
            workspace.path(),
            "Other.ping",
            CallQuery::Callers { depth: 1 },
            false,
        );
        let groups = callers(&results);
        assert_eq!(groups.len(), usize::from(path.ends_with(".rs")), "{path}");
        if let Some(group) = groups.first() {
            let caller = group.caller.as_ref().expect("enclosing definition");
            assert_eq!(caller.qualified_name.as_str(), fallback, "{path}");
        }
    }
}
