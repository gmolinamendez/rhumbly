use super::support::{assert_hints, assert_paths, extract};
use rhumbly_core::Language;

#[test]
fn global_namespace_types_keep_a_marker_and_longer_names_do_not() {
    let extraction = extract(
        Language::Php,
        r"<?php
namespace App;
class Entry {
    public function __construct(public readonly \DateTimeImmutable $created) {}
    public function run(\DateTimeInterface $date, ?\Vendor\Clock $clock, ?\Zone $zone) {
        $date->format();
        $clock->tick();
        $zone->shift();
        (new \DateTime())->modify();
    }
}
",
    );
    assert_hints(
        &extraction,
        &[
            ("format", Some("\\DateTimeInterface")),
            ("tick", Some("Clock")),
            ("shift", Some("\\Zone")),
            ("modify", Some("\\DateTime")),
        ],
    );
    let property = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "created")
        .expect("promoted property");
    assert_eq!(property.value_type.as_deref(), Some("\\DateTimeImmutable"));
}

#[test]
fn base_names_carry_no_global_marker() {
    let extraction = extract(
        Language::Php,
        r"<?php class Entry extends \Base implements \Contract {}",
    );
    let bases: Vec<_> = extraction
        .symbols
        .iter()
        .flat_map(|symbol| &symbol.bases)
        .map(String::as_str)
        .collect();
    assert_eq!(bases, ["Base", "Contract"]);
}

#[test]
fn locals_assigned_once_from_a_path_extend_it() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run() {
        $handler = $this->getHandler();
        $handler->handle();
        $inner = $this->logger()->sink;
        $inner->write()->flush();
        $static = Factory::create();
        $static->ready();
        $outer = $this->first();
        $second = $outer->next();
        $second->done();
        if ($handler) {
            $nested = $this->nested();
            $nested->inside();
        }
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("handle", Some("Entry.getHandler()")),
            ("flush", Some("Entry.logger().sink.write()")),
            ("ready", Some("@type:Factory.create()")),
            ("done", Some("Entry.first().next()")),
            ("inside", Some("Entry.nested()")),
        ],
    );
}

#[test]
fn nullsafe_chains_and_try_blocks_are_followed() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run() {
        $maybe = $this->a()?->b();
        $maybe?->go();
        try {
            $guarded = $this->guard();
            $guarded->inTry();
        } catch (\Exception $error) {}
        $escaped = $this->escape();
        try { $escaped->afterwards(); } finally {}
    }
    function leaky() {
        try { $inside = $this->guard(); } catch (\Exception $error) {}
        $inside->outside();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("go", Some("Entry.a().b()")),
            ("inTry", Some("Entry.guard()")),
            ("afterwards", Some("Entry.escape()")),
            ("outside", None),
        ],
    );
}

#[test]
fn locals_that_are_conditional_compound_or_by_reference_record_nothing() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    private $property;
    function run($parameter, $flag) {
        $again = $this->first();
        $again = $this->second();
        $again->twice();
        if ($flag) { $conditional = $this->first(); }
        $conditional->maybe();
        $alias = &$this->property;
        $alias->reference();
        $compound = $this->first();
        $compound ??= $this->second();
        $compound->coalesced();
        $parameter = $this->first();
        $parameter->reassigned();
        $ternary = $flag ? $this->first() : $this->second();
        $ternary->either();
        $chained = $outer = $this->first();
        $chained->nested();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("twice", None),
            ("maybe", None),
            ("reference", None),
            ("coalesced", None),
            ("reassigned", None),
            ("either", None),
            ("nested", None),
        ],
    );
}

#[test]
fn closure_captures_and_late_assignments_record_nothing() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run() {
        $late->early();
        $late = $this->first();
        foreach ($this->items() as $looped) { $looped->each(); }
    }
    function captured() {
        $held = $this->first();
        $callback = function () use (&$held) { $held = $this->second(); };
        $held->closure();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[("early", None), ("each", None), ("closure", None)],
    );
}

#[test]
fn local_paths_stay_within_the_member_cap() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run() {
        $exact = $this->a()->b();
        $exact->c()->exact();
        $over = $this->a()->b();
        $over->c()->d()->e()->over();
        $written = $this->a()->b()->c()->d()->e();
        $written->written();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("exact", Some("Entry.a().b().c()")),
            ("over", None),
            ("written", None),
        ],
    );
}
