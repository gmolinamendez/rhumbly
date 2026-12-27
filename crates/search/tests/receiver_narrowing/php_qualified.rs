use super::{Link, assert_links, indexed, support::assert_links_with_limits};
use rhumbly_search::calls::CallLimits;

#[test]
fn php_fully_qualified_date_parameter_excludes_unrelated_formatter() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class NormalizerFormatter {
    protected function formatDate(\DateTimeInterface $date): string {
        return $date->format($this->dateFormat);
    }
}
class JsonFormatter { public function format(LogRecord $record): string { return ''; } }
",
    )]);
    assert_links(
        workspace.path(),
        "NormalizerFormatter.formatDate",
        "format",
        1,
        &[],
    );
}

#[test]
fn php_promoted_readonly_date_property_narrows_past_an_external_interface() {
    let source = br"<?php
class LogRecord implements \ArrayAccess {
    public function __construct(public readonly \DateTimeImmutable $datetime) {}
}
class GoogleCloudLoggingFormatter {
    public function normalizeRecord(LogRecord $record): string {
        return $record->datetime->format(DateTimeInterface::RFC3339_EXTENDED);
    }
}
class JsonFormatter { public function format(LogRecord $record): string { return ''; } }
";
    for interfaces in [
        b"<?php".as_slice(),
        b"<?php interface ArrayAccess {}".as_slice(),
    ] {
        let workspace = indexed(&[("sample.php", source), ("interfaces.php", interfaces)]);
        assert_links(
            workspace.path(),
            "GoogleCloudLoggingFormatter.normalizeRecord",
            "format",
            1,
            &[],
        );
    }
}

#[test]
fn php_inherited_property_keeps_name_candidates_with_an_external_ancestor() {
    let source = br"<?php
class ParentRecord extends \Vendor\ExternalRecord {
    public function __construct(public readonly \DateTimeImmutable $datetime) {}
}
class LogRecord extends ParentRecord {}
class GoogleCloudLoggingFormatter {
    public function normalizeRecord(LogRecord $record): string {
        return $record->datetime->format(DateTimeInterface::RFC3339_EXTENDED);
    }
}
class JsonFormatter { public function format(LogRecord $record): string { return ''; } }
";
    let candidates = [Link::candidate("JsonFormatter.format")];
    for (ancestor, expected) in [
        (b"<?php".as_slice(), candidates.as_slice()),
        (
            b"<?php namespace Vendor; class ExternalRecord {}".as_slice(),
            &[][..],
        ),
    ] {
        let workspace = indexed(&[("sample.php", source), ("ancestor.php", ancestor)]);
        assert_links(
            workspace.path(),
            "GoogleCloudLoggingFormatter.normalizeRecord",
            "format",
            1,
            expected,
        );
    }
}

#[test]
fn php_direct_property_keeps_name_candidates_when_evidence_is_incomplete_or_conflicting() {
    let source = br"<?php
class Record extends \Vendor\ExternalRecord {
    public function __construct(public readonly \DateTimeImmutable $datetime) {}
}
class Entry { function run(Record $record) { $record->datetime->format(''); } }
class Formatter { function format() {} }
";
    let excess_interfaces = (0..65)
        .map(|index| format!("I{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let partial_ancestor =
        format!("<?php namespace Vendor; class ExternalRecord implements {excess_interfaces} {{}}");
    let partial_property = format!(
        r"<?php class Unrelated implements {excess_interfaces} {{ public \DateTimeImmutable $datetime; }}"
    );
    let capped_properties = (0..5)
        .map(|index| format!(r"class Unrelated{index} {{ public \DateTimeImmutable $datetime; }}"))
        .collect::<Vec<_>>()
        .join(" ");
    let capped_properties = format!("<?php {capped_properties}");
    let candidates = [Link::candidate("Formatter.format")];
    let default_limits = CallLimits::default();
    for (extra_source, limits, expected) in [
        ("<?php", default_limits, &[][..]),
        (&partial_ancestor, default_limits, candidates.as_slice()),
        (&partial_property, default_limits, candidates.as_slice()),
        (
            &capped_properties,
            CallLimits {
                count_cap: 4,
                ..default_limits
            },
            candidates.as_slice(),
        ),
        (
            r"<?php namespace Other; class Record { public \DateTime $datetime; }",
            default_limits,
            candidates.as_slice(),
        ),
    ] {
        let workspace = indexed(&[
            ("sample.php", source),
            ("extra.php", extra_source.as_bytes()),
        ]);
        assert_links_with_limits(workspace.path(), "Entry.run", "format", 1, expected, limits);
    }
}

#[test]
fn php_qualified_receiver_uses_the_last_segment_and_unions_keep_name_candidates() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Worker { function ping() {} }
class Other { function ping() {} }
class Entry {
    function qualified(?\Vendor\Worker $worker) { $worker->ping(); }
    function union(\Vendor\Worker|Other $worker) { $worker->ping(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.qualified",
        "ping",
        2,
        &[Link::receiver_type("Worker.ping")],
    );
    assert_links(
        workspace.path(),
        "Entry.union",
        "ping",
        2,
        &[
            Link::candidate("Other.ping"),
            Link::candidate("Worker.ping"),
        ],
    );
}
