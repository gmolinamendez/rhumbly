use super::{Link, assert_links, indexed};
use rhumbly_search::calls::CallLimits;

#[test]
fn php_uses_only_the_minimum_and_preserves_unpacking() {
    let workspace = indexed(&[(
        "sample.php",
        b"<?php
function ping($required, $optional = 0) {}
function spread($required, ...$rest) {}
function missing() { ping(); }
function defaulted() { ping(1); }
function extra() { ping(1, 2, 3); }
function unpack($args) { ping(...$args); }
function variadic() { spread(1); }
function variadic_missing() { spread(); }",
    )]);

    for (caller, name, keep) in [
        ("missing", "ping", false),
        ("defaulted", "ping", true),
        ("extra", "ping", true),
        ("unpack", "ping", true),
        ("variadic", "spread", true),
        ("variadic_missing", "spread", false),
    ] {
        let link = [Link::same_file(name)];
        let expected = if keep { &link[..] } else { &[] };
        assert_links(workspace.path(), caller, name, 1, expected);
    }
}

#[test]
fn php_magic_dispatch_is_scoped_to_the_receiver_hierarchy() {
    let workspace = indexed(&[(
        "sample.php",
        b"<?php
class InstanceMagic {
    function __CaLl($name, $args) {}
}
class StaticMagic {
    static function __CALLSTATIC($name, $args) {}
}
class Child extends InstanceMagic {
    function ping($required) {}
}
class StaticChild extends StaticMagic {
    static function pong($required) {}
    static function runStatic() { self::pong(); }
}
class Plain { function ping($required) {} }
function inherited(Child $child) { $child->ping(); }
function unrelated(Plain $plain) { $plain->ping(); }",
    )]);

    assert_links(
        workspace.path(),
        "inherited",
        "ping",
        2,
        &[Link::receiver_type("Child.ping")],
    );
    assert_links(
        workspace.path(),
        "StaticChild.runStatic",
        "pong",
        1,
        &[Link::own_type("StaticChild.pong")],
    );
    assert_links(workspace.path(), "unrelated", "ping", 2, &[]);
}

#[test]
fn php_keeps_candidates_when_the_magic_dispatch_lookup_cannot_complete() {
    let workspace = indexed(&[(
        "sample.php",
        b"<?php
class Child extends External { function ping($required) {} }
function run(Child $child) { $child->ping(); }",
    )]);

    assert_links(
        workspace.path(),
        "run",
        "ping",
        1,
        &[Link::receiver_type("Child.ping")],
    );
}

#[test]
fn php_keeps_candidates_when_the_receiver_uses_a_trait_with_magic_dispatch() {
    let workspace = indexed(&[(
        "sample.php",
        b"<?php
trait TraitWithCall { function __call($name, $args) {} }
class Target {
    use TraitWithCall;
    function ping($required) {}
}
function run(Target $receiver) { $receiver->ping(); }",
    )]);

    assert_links(
        workspace.path(),
        "run",
        "ping",
        1,
        &[Link::receiver_type("Target.ping")],
    );
}

#[test]
fn php_static_receiver_applies_magic_guard_in_both_directions() {
    let workspace = indexed(&[(
        "sample.php",
        b"<?php
class Magic { static function __callStatic($name, $args) {} }
class MagicTarget extends Magic { static function keep($required) {} }
class Plain { static function drop($required) {} }
function kept() { MagicTarget::keep(); }
function dropped() { Plain::drop(); }",
    )]);
    assert_links(
        workspace.path(),
        "kept",
        "keep",
        1,
        &[Link::receiver_type("MagicTarget.keep")],
    );
    assert_links(workspace.path(), "dropped", "drop", 1, &[]);
}

#[test]
fn php_keeps_targets_when_the_magic_definer_scan_hits_its_cap() {
    let workspace = indexed(&[(
        "sample.php",
        b"<?php
class A { function __call($name, $args) {} }
class B { function __call($name, $args) {} }
class C { function __call($name, $args) {} }
class Plain { function ping($required) {} }
function run(Plain $receiver) { $receiver->ping(); }",
    )]);
    let reports = super::support::assert_links_with_limits(
        workspace.path(),
        "run",
        "ping",
        1,
        &[Link::receiver_type("Plain.ping")],
        CallLimits {
            count_cap: 1,
            ..CallLimits::default()
        },
    );
    assert!(
        reports
            .iter()
            .all(|report| report.truncation_reasons.contains("candidate_cap"))
    );
}
