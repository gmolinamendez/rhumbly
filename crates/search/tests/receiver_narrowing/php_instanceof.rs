use super::{Link, assert_links, indexed};

#[test]
fn php_instanceof_narrows_when_the_type_defines_the_method() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Foo { function pay() {} }
class Other { function pay() {} }
function run($value) { if ($value instanceof Foo) { $value->pay(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "run",
        "pay",
        2,
        &[Link::receiver_type("Foo.pay")],
    );
}

#[test]
fn php_instanceof_keeps_name_matches_when_the_type_does_not_define_the_method() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Foo {}
class Other { function pay() {} }
function run($value) { if ($value instanceof Foo) { $value->pay(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "run",
        "pay",
        1,
        &[Link::candidate("Other.pay")],
    );
}

#[test]
fn php_instanceof_of_a_global_type_does_not_select_a_namespaced_class() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
namespace App;
class DateTimeImmutable { function format() {} }
class Other { function format() {} }
function run($value) { if ($value instanceof \DateTimeImmutable) { $value->format(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "App.run",
        "format",
        2,
        &[
            Link::candidate("App.DateTimeImmutable.format"),
            Link::candidate("App.Other.format"),
        ],
    );
}

#[test]
fn php_instanceof_does_not_replace_a_declared_parameter_type() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Foo { function pay() {} }
class Other { function pay() {} }
function run(Foo $value) { if ($value instanceof Other) { $value->pay(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "run",
        "pay",
        2,
        &[Link::receiver_type("Foo.pay")],
    );
}

#[test]
fn php_instanceof_ignores_else_and_a_combined_condition() {
    let else_branch = indexed(&[(
        "sample.php",
        br"<?php
class Foo { function pay() {} }
class Other { function pay() {} }
function run($value) { if ($value instanceof Foo) {} else { $value->pay(); } }
",
    )]);
    assert_links(
        else_branch.path(),
        "run",
        "pay",
        2,
        &[Link::candidate("Foo.pay"), Link::candidate("Other.pay")],
    );
    let combined = indexed(&[(
        "sample.php",
        br"<?php
class Foo { function pay() {} }
class Other { function pay() {} }
function run($value) { if ($value instanceof Foo && $value) { $value->pay(); } }
",
    )]);
    assert_links(
        combined.path(),
        "run",
        "pay",
        2,
        &[Link::candidate("Foo.pay"), Link::candidate("Other.pay")],
    );
}

#[test]
fn php_instanceof_keeps_candidates_for_a_variable_that_is_also_assigned() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Handler { function handle() {} }
class Other { function handle() {} }
class Entry {
    function once() {
        $item = Vendor::make();
        if ($item instanceof Handler) { $item->handle(); }
    }
    function looped($root) {
        $item = $root->first();
        if ($item instanceof Handler) { while ($item) { $item->handle(); $item = $item->next(); } }
    }
}
",
    )]);
    for enclosing in ["Entry.once", "Entry.looped"] {
        assert_links(
            workspace.path(),
            enclosing,
            "handle",
            2,
            &[
                Link::candidate("Handler.handle"),
                Link::candidate("Other.handle"),
            ],
        );
    }
}

#[test]
fn php_instanceof_does_not_hide_the_declared_type_of_an_assigned_value() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Handler { function handle() {} }
class Other { function handle() {} }
class Entry {
    function handler(): Handler { return new Handler(); }
    function run() {
        $item = $this->handler();
        if ($item instanceof Handler) { $item->handle(); }
    }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "handle",
        2,
        &[Link::receiver_chain("Handler.handle")],
    );
}
