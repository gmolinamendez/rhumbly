//! Forms that can rebind a PHP variable without a visible assignment disqualify its binding, for
//! locals bound to a path and for `$x = new T` alike.

use super::support::{assert_hints, assert_paths, extract};
use rhumbly_core::Language;

#[test]
fn by_reference_foreach_variables_record_nothing() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run($items) {
        $value = $this->first();
        foreach ($items as &$value) {}
        $value->afterValue();
        $key = $this->first();
        foreach ($items as $key => &$other) {}
        $other->afterOther();
        $mapped = $this->first();
        foreach ($items as $mapped => &$entry) {}
        $mapped->afterKey();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("afterValue", None),
            ("afterOther", None),
            ("afterKey", None),
        ],
    );
}

#[test]
fn a_bare_argument_between_assignment_and_use_records_nothing() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run() {
        $before = $this->first();
        $this->fill($before);
        $before->afterCall();
        $kept = $this->first();
        $kept->direct();
        $this->consume($kept);
        $argument = $this->first();
        $this->consume($argument->member);
        $argument->member();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("afterCall", None),
            ("direct", Some("Entry.first()")),
            ("member", Some("Entry.first()")),
        ],
    );
}

#[test]
fn dynamic_variable_forms_anywhere_in_the_function_record_nothing() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function dollars($name) { $a = $this->first(); $$name = 1; $a->viaDollars(); }
    function extracted($data) { $b = $this->first(); extract($data); $b->viaExtract(); }
    function parsed($text) { $c = $this->first(); parse_str($text); $c->viaParse(); }
    function included() { $d = $this->first(); include 'other.php'; $d->viaInclude(); }
    function required() { $e = $this->first(); require_once 'other.php'; $e->viaRequire(); }
    function evaluated($code) { $f = $this->first(); eval($code); $f->viaEval(); }
    function plain() { $g = $this->first(); $g->control(); }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("viaDollars", None),
            ("viaExtract", None),
            ("viaParse", None),
            ("viaInclude", None),
            ("viaRequire", None),
            ("viaEval", None),
            ("control", Some("Entry.first()")),
        ],
    );
}

#[test]
fn new_object_locals_follow_the_same_rebinding_rules() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function reference($items) { $a = new Worker(); foreach ($items as &$a) {} $a->viaRef(); }
    function keyed($items) { $b = new Worker(); foreach ($items as $k => &$b) {} $b->viaKeyedRef(); }
    function argument() { $c = new Worker(); $this->fill($c); $c->afterCall(); }
    function parameter(Worker $d) { $this->fill($d); $d->afterParameterCall(); }
    function dollars($name) { $e = new Worker(); $$name = 1; $e->viaDollars(); }
    function extracted($data) { $f = new Worker(); extract($data); $f->viaExtract(); }
    function evaluated($code) { $g = new Worker(); eval($code); $g->viaEval(); }
    function included() { $h = new Worker(); require 'other.php'; $h->viaRequire(); }
    function plain() { $i = new Worker(); $i->control(); $this->fill($i); }
}
",
    );
    assert_hints(
        &extraction,
        &[
            ("viaRef", None),
            ("viaKeyedRef", None),
            ("afterCall", None),
            ("afterParameterCall", None),
            ("viaDollars", None),
            ("viaExtract", None),
            ("viaEval", None),
            ("viaRequire", None),
            ("control", Some("Worker")),
        ],
    );
}
