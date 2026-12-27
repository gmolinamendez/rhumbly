use super::{Link, assert_links, indexed};

#[test]
fn php_untyped_property_assigned_from_a_constructor_parameter_narrows() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Clock { function format() {} }
class Entry {
    private $clock;
    function __construct(Clock $clock) { $this->clock = $clock; }
    function run() { $this->clock->format(); }
    function through(Entry $owner) { $owner->clock->format(); }
}
class Other { function format() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "format",
        2,
        &[Link::receiver_chain("Clock.format")],
    );
    assert_links(
        workspace.path(),
        "Entry.through",
        "format",
        2,
        &[Link::receiver_chain("Clock.format")],
    );
}

#[test]
fn php_untyped_property_assigned_from_new_narrows() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Clock { function format() {} }
class Entry {
    private $clock;
    function __construct() { $this->clock = new Clock(); }
    function run() { $this->clock->format(); }
}
class Other { function format() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "format",
        2,
        &[Link::receiver_chain("Clock.format")],
    );
}

#[test]
fn php_constructor_property_keeps_a_global_namespace_marker() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
namespace App;
class DateTimeImmutable { function format() {} }
class Entry {
    private $clock;
    function __construct(\DateTimeImmutable $clock) { $this->clock = $clock; }
    function run() { $this->clock->format(); }
}
",
    )]);
    assert_links(workspace.path(), "Entry.run", "format", 1, &[]);
}

#[test]
fn php_constructor_property_keeps_name_matches_when_the_assignment_is_not_singular() {
    let candidates = [
        Link::candidate("Clock.format"),
        Link::candidate("Other.format"),
    ];
    let bodies = [
        "function __construct(Clock $clock) { $this->clock = $clock; }
         function replace(Clock $clock) { $this->clock = $clock; }",
        "function __construct(Clock $clock, $flag) { if ($flag) { $this->clock = $clock; } }",
        "function __construct(Clock $clock) { $this->clock ??= $clock; }",
        "function __construct(Clock $clock) { $this->clock =& $clock; }",
    ];
    for body in bodies {
        let source = format!(
            "<?php
class Clock {{ function format() {{}} }}
class Entry {{
    private $clock;
    {body}
    function run() {{ $this->clock->format(); }}
}}
class Other {{ function format() {{}} }}
"
        );
        let workspace = indexed(&[("sample.php", source.as_bytes())]);
        assert_links(workspace.path(), "Entry.run", "format", 2, &candidates);
    }
}

#[test]
fn php_constructor_property_keeps_name_matches_for_traits_defaults_unions_and_aliases() {
    let candidates = [
        Link::candidate("Clock.format"),
        Link::candidate("Other.format"),
    ];
    let cases = [
        br"<?php
trait Holds { public function set(Clock $clock) { $this->clock = $clock; } }
class Clock { function format() {} }
class Entry {
    use Holds;
    private $clock;
    function __construct(Clock $clock) { $this->clock = $clock; }
    function run() { $this->clock->format(); }
}
class Other { function format() {} }
"
        .as_slice(),
        br"<?php
class Clock { function format() {} }
class Entry {
    private $clock = null;
    function __construct(Clock $clock) { $this->clock = $clock; }
    function run() { $this->clock->format(); }
}
class Other { function format() {} }
"
        .as_slice(),
        br"<?php
class Clock { function format() {} }
class Timer {}
class Entry {
    private $clock;
    function __construct(Clock|Timer $clock) { $this->clock = $clock; }
    function run() { $this->clock->format(); }
}
class Other { function format() {} }
"
        .as_slice(),
        br"<?php
use Clock as Alias;
class Clock { function format() {} }
class Entry {
    private $clock;
    function __construct(Alias $clock) { $this->clock = $clock; }
    function run() { $this->clock->format(); }
}
class Other { function format() {} }
"
        .as_slice(),
    ];
    for source in cases {
        let workspace = indexed(&[("sample.php", source)]);
        assert_links(workspace.path(), "Entry.run", "format", 2, &candidates);
    }
}
