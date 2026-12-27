//! Receiver hints are recorded only when the evidence is unambiguous.
#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language, SymbolKind};

fn hints(language: Language, source: &str) -> Vec<(String, Option<String>)> {
    hints_within(language, source, &ExtractLimits::default())
}

fn hints_within(
    language: Language,
    source: &str,
    limits: &ExtractLimits,
) -> Vec<(String, Option<String>)> {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), limits)
        .expect("extract call sites");
    assert_eq!(extraction.status, ExtractionStatus::Ok, "{language:?}");
    extraction
        .references
        .into_iter()
        .map(|site| (site.name, site.receiver_type))
        .collect()
}

fn assert_hints(language: Language, source: &str, expected: &[(&str, Option<&str>)]) {
    let actual = hints(language, source);
    for &(name, hint) in expected {
        let found = actual.iter().find(|(site, _)| site == name).expect(name);
        assert_eq!(found.1.as_deref(), hint, "{language:?} {name}");
    }
}

#[test]
fn rust_records_no_hint_for_generic_parameters_or_wrappers() {
    let source = r"
struct Holder<T> { inner: T }
impl<T> Holder<T> {
    fn run(&self, plain: Foo, boxed: Box<Foo>, shared: Arc<Foo>, optional: Option<Foo>, generic: T) {
        plain.Plain();
        boxed.Boxed();
        shared.Shared();
        optional.Optional();
        generic.Generic();
        self.inner.Field();
    }
}
fn free<U: Tr>(value: U) { value.Free(); }
";
    assert_hints(
        Language::Rust,
        source,
        &[
            ("Plain", Some("Foo")),
            ("Boxed", None),
            ("Shared", None),
            ("Optional", None),
            ("Generic", None),
            ("Field", None),
            ("Free", None),
        ],
    );
}

#[test]
fn rebinding_forms_without_a_declared_type_leave_no_hint() {
    assert_hints(
        Language::Rust,
        r"
fn run(item: Foo, other: Foo) {
    for item in items { item.InLoop(); }
    if let Some(other) = maybe { other.InIf(); }
    item.After();
}",
        &[("InLoop", None), ("InIf", None), ("After", Some("Foo"))],
    );
    assert_hints(
        Language::CSharp,
        r"
class Owner {
    void Run(Foo item, Foo pair, Foo error) {
        foreach (var item in items) { item.InLoop(); }
        if (value is Bar pair) { pair.InPattern(); }
        try {} catch (Exception error) { error.InCatch(); }
        item.After();
    }
}",
        &[
            ("InLoop", None),
            ("InPattern", Some("Bar`0")),
            ("InCatch", Some("Exception`0")),
            ("After", Some("Foo`0")),
        ],
    );
    assert_hints(
        Language::Php,
        r"<?php
function run() {
    $item = new Foo();
    foreach ($items as $item) { $item->InLoop(); }
    $other = new Foo();
    [$other, $rest] = pair();
    $other->Destructured();
}",
        &[("InLoop", None), ("Destructured", None)],
    );
}

#[test]
fn php_records_no_hint_when_branches_assign_different_types() {
    let source = r"<?php
function run($flag) {
    if ($flag) { $same = new A(); } else { $same = new a(); }
    $same->Agree();
    if ($flag) { $x = new A(); } else { $x = new B(); }
    $x->Disagree();
    $solo = new A();
    $solo->Solo();
}";
    assert_hints(
        Language::Php,
        source,
        &[
            ("Agree", Some("A")),
            ("Disagree", None),
            ("Solo", Some("A")),
        ],
    );
}

#[test]
fn csharp_lambdas_see_enclosing_members_and_hide_their_own_parameters() {
    let source = r"
class Owner {
    Other field;
    void Run(Foo captured) {
        Foo local = default;
        Action a = () => { captured.Captured(); local.Local(); };
        Func<Foo, int> b = field => field.Parameter();
        Func<Foo, int> c = (Foo typed) => typed.Typed();
        Action d = delegate (Bar anon) { anon.Anonymous(); };
        void Nested(Bar inner) { captured.ThroughLocalFunction(); inner.Inner(); }
        field.Field();
    }
}";
    assert_hints(
        Language::CSharp,
        source,
        &[
            ("Captured", Some("Foo`0")),
            ("Local", Some("Foo`0")),
            ("Parameter", None),
            ("Typed", Some("Foo`0")),
            ("Anonymous", Some("Bar`0")),
            ("ThroughLocalFunction", Some("Foo`0")),
            ("Inner", Some("Bar`0")),
            ("Field", Some("Other`0")),
        ],
    );
}

#[test]
fn aliased_type_names_are_not_recorded() {
    assert_hints(
        Language::CSharp,
        r"
using Real = Lib.Real;
namespace App { using Inner = Lib.Inner;
class Owner { void Run(Real a, Inner b, Plain c) { a.Real(); b.Inner(); c.Plain(); } } }",
        &[("Real", None), ("Inner", None), ("Plain", Some("Plain`0"))],
    );
    assert_hints(
        Language::Php,
        r"<?php
use Lib\Real as Alias;
use Lib\{Grouped as Other};
function run(alias $a, OTHER $b, Plain $c) { $a->Real(); $b->Grouped(); $c->Plain(); }",
        &[("Real", None), ("Grouped", None), ("Plain", Some("Plain"))],
    );
}

#[test]
fn extension_receivers_on_object_or_a_type_parameter_apply_to_every_receiver() {
    let source = "static class E {
        public static void Any<T>(this T value) {}
        public static void Obj(this object value) {}
        public static void Named(this Foo value) {}
        public static void Other<T>(this Foo value) {}
    }";
    let extraction = extractor_for(Language::CSharp)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract");
    let receivers: Vec<_> = extraction
        .symbols
        .iter()
        .filter(|symbol| symbol.kind == SymbolKind::Method)
        .map(|symbol| (symbol.name.as_str(), symbol.extension_receiver.as_deref()))
        .collect();
    assert_eq!(
        receivers,
        [
            ("Any", Some("*")),
            ("Obj", Some("*")),
            ("Named", Some("Foo`0")),
            ("Other", Some("Foo`0")),
        ]
    );
}

#[test]
fn a_shared_scan_budget_ends_hinting_for_the_rest_of_the_file() {
    let calls: String = (0..5_000).map(|_| "foo.Go(); ").collect();
    let source = format!("class Owner {{ void Run(Foo foo) {{ {calls} }} }}");
    // The node budget, not the wall-clock deadline, must end hinting here; slow debug CI runners
    // otherwise hit the default extraction timeout first.
    let limits = ExtractLimits {
        timeout: std::time::Duration::from_secs(120),
        ..ExtractLimits::default()
    };
    let hinted = hints_within(Language::CSharp, &source, &limits);
    assert_eq!(hinted.len(), 5_000);
    assert_eq!(hinted[0].1.as_deref(), Some("Foo`0"));
    assert_eq!(hinted[4_999].1, None);
    let first_missing = hinted.iter().position(|(_, hint)| hint.is_none());
    assert!(
        hinted[first_missing.expect("budget exhausted")..]
            .iter()
            .all(|(_, hint)| hint.is_none())
    );
}
