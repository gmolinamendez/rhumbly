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

#[test]
fn scripting_definitions_preserve_kinds_containers_and_source_names() {
    use SymbolKind::{Class, Function, Method};
    for (language, source) in [
        (
            Language::TypeScript,
            "class Worker extends Base implements Contract { run() {} }\nconst dispatch = () => {};",
        ),
        (
            Language::JavaScript,
            "class Worker extends Base { run() {} }\nconst dispatch = () => {};",
        ),
        (
            Language::Python,
            "class Worker(pkg.Base[str], metaclass=Meta):\n    def run(self): pass\n\ndef dispatch(): pass\n",
        ),
    ] {
        let extraction = extract(language, source);
        let definitions: Vec<_> = extraction
            .symbols
            .iter()
            .map(|symbol| {
                assert_eq!(anchored(source, symbol.name_range), symbol.name);
                (
                    symbol.kind,
                    symbol.name.as_str(),
                    symbol.container.as_deref(),
                    symbol.parent,
                )
            })
            .collect();
        assert_eq!(
            definitions,
            [
                (Class, "Worker", None, None),
                (Method, "run", Some("Worker"), Some(0)),
                (Function, "dispatch", None, None),
            ],
            "{language:?}"
        );
        let bases = &extraction.symbols[0].bases;
        assert_eq!(
            bases,
            if language == Language::TypeScript {
                &["Base", "Contract"][..]
            } else {
                &["Base"][..]
            }
        );
    }
}

#[test]
fn scripting_receiver_hints_require_written_type_or_constructor_evidence() {
    for (language, source) in [
        (
            Language::TypeScript,
            "function run(client: Client, unknown) { client.send(1); unknown[dynamic](2); }",
        ),
        (
            Language::JavaScript,
            "function run(unknown) { const client = new Client(); client.send(1); unknown[dynamic](2); }",
        ),
        (
            Language::Python,
            "def run(client: Client, unknown):\n    client.send(1)\n    unknown[dynamic](2)\n",
        ),
    ] {
        let extraction = extract(language, source);
        let call = extraction
            .references
            .iter()
            .find(|call| call.name == "send")
            .expect("member call");
        assert_eq!(anchored(source, call.name_range), "send");
        assert_eq!(anchored(source, call.range), "client.send(1)");
        assert_eq!(
            call.receiver_type.as_deref(),
            Some("Client"),
            "{language:?}"
        );
        assert_eq!(call.argument_count, Some(1));
        assert_eq!(call.enclosing, Some(0));
        assert_eq!(extraction.dynamic_calls, 1);
        assert!(
            extraction
                .references
                .iter()
                .all(|call| call.name != "dynamic")
        );
    }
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
fn python_test_markers_use_declaration_names_and_pytest_decorators() {
    let source =
        "def test_check(): pass\n\n@pytest.mark.slow\ndef marked(): pass\n\ndef helper(): pass\n";
    assert_marked_names(Language::Python, source, &["test_check", "marked"]);
}

#[test]
fn typescript_extracts_declarations_with_written_names() {
    use SymbolKind::{Class, Enum, Field, Function, Interface, TypeAlias};

    let source = "interface Contract {}\nabstract class Worker implements Contract { state: State; }\ntype Id = string;\nenum State { Ready }\nfunction* generate() {}\n";
    let extraction = extract(Language::TypeScript, source);
    let definitions: Vec<_> = extraction
        .symbols
        .iter()
        .map(|symbol| (symbol.kind, anchored(source, symbol.name_range)))
        .collect();
    assert_eq!(
        definitions,
        [
            (Interface, "Contract"),
            (Class, "Worker"),
            (Field, "state"),
            (TypeAlias, "Id"),
            (Enum, "State"),
            (Function, "generate"),
        ]
    );
    assert_eq!(extraction.symbols[2].value_type.as_deref(), Some("State"));
}

#[test]
fn python_methods_account_for_defaults_and_variadic_parameters() {
    let source = "class Client:\n    @classmethod\n    def open(owner, name: str, timeout=1, *args) -> Client:\n        pass\n";
    let extraction = extract(Language::Python, source);
    let method = &extraction.symbols[1];
    assert_eq!(method.kind, SymbolKind::Method);
    assert_eq!(anchored(source, method.name_range), "open");
    assert_eq!(method.param_min, Some(1));
    assert_eq!(method.param_max, None);
    assert_eq!(method.value_type.as_deref(), Some("Client"));
}

#[test]
fn typescript_receiver_hint_uses_the_awaited_promise_result() {
    let source = "async function create(): Promise<Client> { return new Client(); }\nasync function run() { const client = await create(); client.send(); }";
    let extraction = extract(Language::TypeScript, source);
    let send = extraction
        .references
        .iter()
        .find(|call| call.name == "send")
        .expect("member call");
    assert_eq!(send.receiver_type.as_deref(), Some("Client"));
}

#[test]
fn python_receiver_hint_uses_constructor_assignment_to_self_attribute() {
    let source = "class Worker:\n    def __init__(self):\n        self.client = Client()\n\n    def run(self):\n        self.client.send()\n";
    let extraction = extract(Language::Python, source);
    let send = extraction
        .references
        .iter()
        .find(|call| call.name == "send")
        .expect("member call");
    assert_eq!(send.receiver_type.as_deref(), Some("Client"));
}

#[test]
fn scripting_test_markers_require_direct_runner_calls() {
    let source = "function registered() { it('checks something', () => {}); }\nfunction qualified() { suite.it('checks something', () => {}); }\nfunction literal() { return 'test(ignored)'; }\n";
    for language in [Language::TypeScript, Language::JavaScript] {
        assert_marked_names(language, source, &["registered"]);
    }
}

#[test]
fn python_static_methods_keep_explicit_self_named_parameters() {
    let source = "class Worker:\n    @staticmethod\n    def run(self):\n        self.send()\n";
    let extraction = extract(Language::Python, source);
    let method = &extraction.symbols[1];
    let call = &extraction.references[0];
    assert_eq!((method.param_min, method.param_max), (Some(1), Some(1)));
    assert_ne!(call.receiver, rhumbly_core::ReceiverKind::SelfLike);
}
