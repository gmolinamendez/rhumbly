#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, TestMarkers, extractor_for};
use rhumbly_core::{ByteRange, Extraction, ExtractionStatus, Language, SymbolKind};

fn extract(language: Language, source: &str) -> Extraction {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract fixture");
    assert_eq!(extraction.status, ExtractionStatus::Ok, "{extraction:#?}");
    extraction
}

fn anchored(source: &str, range: ByteRange) -> &str {
    let start = usize::try_from(range.start()).expect("start byte");
    let end = usize::try_from(range.end()).expect("end byte");
    &source[start..end]
}
fn assert_marked_names(language: Language, source: &str, expected: &[&str]) {
    let extraction = extract(language, source);
    let markers = TestMarkers::parse(language, source.as_bytes(), &ExtractLimits::default())
        .expect("parse markers");
    let marked: Vec<_> = extraction
        .symbols
        .iter()
        .filter(|symbol| markers.has(symbol.range))
        .map(|symbol| symbol.name.as_str())
        .collect();
    assert_eq!(marked, expected, "{language:?}");
}

#[test]
fn go_definitions_ground_method_names_and_embedded_types() {
    let source = "package service
type Worker struct {
    *Base
    Named Ignored
}
type Contract interface {
    Parent
    Execute()
}
func (worker *Worker) Execute(first, second int, rest ...string) {}
";
    let extraction = extract(Language::Go, source);
    for (name, kind, bases) in [
        ("Worker", SymbolKind::Struct, &["Base"][..]),
        ("Contract", SymbolKind::Interface, &["Parent"][..]),
    ] {
        let symbol = extraction
            .symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .expect("type declaration");
        assert_eq!(symbol.kind, kind);
        assert_eq!(symbol.bases, bases);
        assert_eq!(anchored(source, symbol.name_range), name);
    }
    let method = extraction
        .symbols
        .iter()
        .find(|symbol| symbol.name == "Execute" && symbol.param_min == Some(2))
        .expect("receiver method");
    assert_eq!(method.kind, SymbolKind::Method);
    assert_eq!(method.param_max, None);
    assert_eq!(anchored(source, method.name_range), "Execute");
    assert_eq!(
        method
            .container
            .as_deref()
            .and_then(|name| name.rsplit('.').next()),
        Some("Worker")
    );
}

#[test]
fn go_test_markers_follow_runner_declarations() {
    let source = "package service
import \"testing\"
func TestSend(t *testing.T) {}
func BenchmarkSend(b *testing.B) {}
func FuzzSend(f *testing.F) {}
func ExampleSend() {}
func helper() {}
func Testhelper() {}
";
    assert_marked_names(
        Language::Go,
        source,
        &["TestSend", "BenchmarkSend", "FuzzSend", "ExampleSend"],
    );
}

#[test]
fn go_grouped_definitions_exclude_locals() {
    let source = "package service
const (
    First, Second = 1, 2
)
var (
    Third, Fourth int
)
type Alias = int
type Count int
func run() { const local = 1; var hidden int }
";
    let extraction = extract(Language::Go, source);
    let definitions: Vec<_> = extraction
        .symbols
        .iter()
        .map(|symbol| (anchored(source, symbol.name_range), symbol.kind))
        .collect();
    assert_eq!(
        definitions,
        [
            ("First", SymbolKind::Constant),
            ("Second", SymbolKind::Constant),
            ("Third", SymbolKind::Static),
            ("Fourth", SymbolKind::Static),
            ("Alias", SymbolKind::TypeAlias),
            ("Count", SymbolKind::TypeAlias),
            ("run", SymbolKind::Function),
        ]
    );
}

#[test]
fn go_receiver_hints_respect_binding_scope_and_argument_expansion() {
    let source = "package service
type Worker struct{}
type Other struct{}
func (w *Worker) run(a, b *Other, values []int, external pkg.Worker) {
    w.Send(1)
    b.Send(1)
    var typed Worker
    typed.Send(1)
    item := &Worker{}
    item.Send(1)
    { item := Other{}; item.Send(1, 2) }
    item.Send(values...)
    { var item = factory(); item.Send(factory()) }
    item.Send(1)
    shared.Send(1)
    external.Send(1)
}
var shared Worker
";
    let extraction = extract(Language::Go, source);
    let calls: Vec<_> = extraction
        .references
        .iter()
        .filter(|call| call.name == "Send")
        .map(|call| (call.receiver_type.as_deref(), call.argument_count))
        .collect();
    assert_eq!(
        calls,
        [
            (Some("Worker"), Some(1)),
            (Some("Other"), Some(1)),
            (Some("Worker"), Some(1)),
            (Some("Worker"), Some(1)),
            (Some("Other"), Some(2)),
            (Some("Worker"), None),
            (None, None),
            (Some("Worker"), Some(1)),
            (Some("Worker"), Some(1)),
            (None, Some(1)),
        ]
    );
}

#[test]
fn go_extraction_enforces_input_and_timeout_limits() {
    use rhumbly_adapters::AdapterError;
    use std::time::Duration;

    let source = b"package service\nfunc work() {}\n";
    let extractor = extractor_for(Language::Go);
    let mut limits = ExtractLimits {
        max_input_bytes: source.len() - 1,
        ..ExtractLimits::default()
    };
    assert!(matches!(
        extractor.extract(source, &limits),
        Err(AdapterError::InputTooLarge)
    ));
    limits.max_input_bytes = source.len();
    assert!(extractor.extract(source, &limits).is_ok());
    limits.timeout = Duration::ZERO;
    assert!(matches!(
        extractor.extract(source, &limits),
        Err(AdapterError::Timeout)
    ));
}

#[test]
fn go_generic_call_keeps_its_spelled_name() {
    let source = "package service\nfunc Send[T any](value T) {}\nfunc run() { Send[int](1) }\n";
    let extraction = extract(Language::Go, source);
    assert_eq!(extraction.references.len(), 1);
    let call = &extraction.references[0];
    assert_eq!(call.name, "Send");
    assert_eq!(anchored(source, call.name_range), "Send");
    assert_eq!(call.argument_count, Some(1));
}
