use super::{Link, assert_links, indexed};

/// Both Monolog shapes: a promoted `\DateTimeImmutable` property and a `\DateTimeInterface`
/// parameter, with a repo class `Monolog\DateTimeImmutable` that must not stand in for the
/// global type, and an unrelated `JsonFormatter::format`.
const MONOLOG: &[u8] = br"<?php
namespace Monolog;
class DateTimeImmutable extends \DateTimeImmutable implements \JsonSerializable {}
class LogRecord {
    public function __construct(public readonly \DateTimeImmutable $datetime) {}
}
class NormalizerFormatter {
    protected function formatDate(\DateTimeInterface $date): string {
        return $date->format('c');
    }
    public function normalize(LogRecord $record): string {
        return $record->datetime->format('c');
    }
    public function make(): string {
        $now = new \DateTimeImmutable('now');
        return $now->format('c');
    }
}
class JsonFormatter { public function format(LogRecord $record): string { return ''; } }
";

#[test]
fn php_fully_qualified_global_types_do_not_match_a_namespaced_repo_type() {
    let workspace = indexed(&[("monolog.php", MONOLOG)]);
    for enclosing in [
        "Monolog.NormalizerFormatter.formatDate",
        "Monolog.NormalizerFormatter.normalize",
        "Monolog.NormalizerFormatter.make",
    ] {
        assert_links(workspace.path(), enclosing, "format", 1, &[]);
    }
}

#[test]
fn php_fully_qualified_global_type_matches_a_repo_type_in_the_global_namespace() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Clock { public function format(): string { return ''; } }
class Entry { public function run(\Clock $clock) { return $clock->format(); } }
class Other { public function format(): string { return ''; } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "format",
        2,
        &[Link::receiver_type("Clock.format")],
    );
}

#[test]
fn php_fully_qualified_global_type_ignores_the_same_name_in_a_namespace() {
    let workspace = indexed(&[
        (
            "namespaced.php",
            br"<?php namespace App; class Clock { public function format(): string { return ''; } }",
        ),
        (
            "entry.php",
            br"<?php class Entry { public function run(\Clock $clock) { return $clock->format(); } }",
        ),
    ]);
    assert_links(workspace.path(), "Entry.run", "format", 1, &[]);
}

#[test]
fn php_global_marker_matches_a_type_in_a_braced_global_namespace_block() {
    let workspace = indexed(&[(
        "braced.php",
        br"<?php
namespace App { class Clock { public function format(): string { return ''; } } }
namespace {
    class Clock { public function format(): string { return ''; } }
    class Entry { public function run(\Clock $clock) { return $clock->format(); } }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "format",
        2,
        &[Link::receiver_type("Clock.format")],
    );
}
