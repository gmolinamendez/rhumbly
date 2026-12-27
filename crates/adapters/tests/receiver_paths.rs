#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, ExtractionStatus, Language};

#[test]
fn csharp_static_heads_require_an_unbound_identifier() {
    let extraction = extract(
        Language::CSharp,
        r"
dynamic @Source = Load();
Source.TopLevelLocal();
Factory.TopLevelStatic();
class Entry {
    dynamic @Factory;
    void Run(dynamic @Source) {
        Source.Parameter();
        Factory.Field();
        Other.Unbound();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("TopLevelLocal", None),
            ("TopLevelStatic", Some("@type:Factory`0")),
            ("Parameter", None),
            ("Field", None),
            ("Unbound", Some("@type:Other`0")),
        ],
    );
}

#[test]
fn csharp_static_heads_defer_inherited_bindings_and_suppress_partial_scopes() {
    let extraction = extract(
        Language::CSharp,
        r"
class Base { protected ILogger Logger { get; } }
class Derived : Base {
    void Run() { Logger.Inherited(); Logger.Member.Chained(); Service.Known(); }
    class Nested { void Run() { Logger.OuterBase(); } }
}
partial class Partial : Base {
    void Run() { Service.OtherPart(); }
    class Nested { void Run() { Service.OuterPartial(); } }
}
record Positional(ILogger Existing) { void Run() { Logger.Record(); } }
class Plain { void Run() { Logger.Unbound(); } }
static class Service {}
",
    );
    assert_paths(
        &extraction,
        &[
            ("Inherited", Some("@scoped:Logger`0")),
            ("Chained", Some("@scoped:Logger`0.Member")),
            ("Known", Some("@scoped:Service`0")),
            ("OuterBase", Some("@scoped:Logger`0")),
            ("OtherPart", None),
            ("OuterPartial", None),
            ("Record", None),
            ("Unbound", Some("@type:Logger`0")),
        ],
    );
}

#[test]
fn csharp_static_imports_suppress_guesses_across_the_file() {
    let extraction = extract(
        Language::CSharp,
        r"
namespace Imports { using static Services.Members; }
namespace Calls {
    class Entry { void Run() { Logger.Imported(); Service.Known(); } }
    static class Service {}
}
",
    );
    assert_paths(&extraction, &[("Imported", None), ("Known", None)]);
}

#[test]
fn csharp_paths_preserve_member_kinds_and_drop_unsupported_expressions() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Source x, Source[] array) {
        x.Prop.Get(1).Q?.Conditional();
        x.Prop.More.Deep.High.Last.TooLong();
        x.Prop.Get<int>().Generic<string>();
        Policy<int>.Handle<string>().GenericStatic();
        x!.Prop!.Forgiven();
        ((Source)x.Prop).Cast();
        array[0].Array();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("Conditional", Some("Source`0.Prop.Get().Q")),
            ("TooLong", None),
            ("Generic", Some("Source`0.Prop.Get()")),
            ("GenericStatic", Some("@type:Policy`1.Handle()")),
            ("Forgiven", Some("Source`0.Prop")),
            ("Cast", None),
            ("Array", None),
        ],
    );
}

#[test]
fn php_static_factories_preserve_path_calls_and_hint_the_result_chain() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    function run() {
        Factory::make()->runResult();
        Factory::$formatter?->formatResult();
        $this->{$property}->unknown();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("make", None),
            ("runResult", Some("@type:Factory.make()")),
            ("formatResult", Some("@type:Factory.formatter")),
            ("unknown", None),
        ],
    );
    let factory = extraction
        .references
        .iter()
        .find(|site| site.name == "make")
        .expect("factory call");
    assert_eq!(factory.qualifier.as_deref(), Some("Factory"));
}

#[test]
fn value_types_come_from_supported_declared_types_only() {
    let csharp = extract(
        Language::CSharp,
        r"
using Alias = Obj.Actual;
class Entry<T> {
    Obj.Worker<Obj.Argument>? field;
    Obj.Worker Property { get; }
    ref Obj.Worker Reference() => throw null;
    Task<Obj.Worker> AsyncWrapper() => null;
    T Generic() => default;
    Obj.Worker[] Array() => null;
    Alias Aliased() => null;
}
",
    );
    assert_values(
        &csharp,
        &[
            ("field", Some("Worker`1")),
            ("Property", Some("Worker`0")),
            ("Reference", Some("Worker`0")),
            ("AsyncWrapper", Some("@await:Worker`0")),
            ("Generic", None),
            ("Array", None),
            ("Aliased", None),
        ],
    );
    let php = extract(
        Language::Php,
        r"<?php
class Entry {
    public ?\Library\Worker $field;
    /** @var Worker */
    public $Unwritten;
    public function __construct(public readonly ?\Library\Worker $promoted, public Worker|Other $either) {}
    function Nullable(): ?\Library\Worker { return null; }
    function Union(): Worker|Other {}
    function SelfType(): self {}
}
",
    );
    assert_values(
        &php,
        &[
            ("field", Some("Worker")),
            ("Nullable", Some("Worker")),
            ("promoted", Some("Worker")),
            ("either", None),
            ("Unwritten", None),
            ("Union", None),
            ("SelfType", None),
        ],
    );
    let rust = extract(
        Language::Rust,
        "struct Entry { field: Worker } impl Entry { fn run() -> Self {} }",
    );
    assert_values(&rust, &[("field", None), ("run", None)]);
}

#[test]
fn csharp_positional_record_properties_keep_their_declared_value_types() {
    let extraction = extract(
        Language::CSharp,
        r"
record class Entry(Services.Service Service);
record struct Location(Region Region);
record Variadic(params Service[] Services);
",
    );
    assert_values(
        &extraction,
        &[
            ("Service", Some("Service`0")),
            ("Region", Some("Region`0")),
            ("Services", None),
        ],
    );
}

#[test]
fn php_qualified_promoted_reference_parameter_records_its_property_type() {
    let extraction = extract(
        Language::Php,
        r"<?php
class Entry {
    public function __construct(public ?\Foo\Bar &$worker) {}
    public function run() { $this->worker->ping(); }
}
",
    );
    assert_values(&extraction, &[("worker", Some("Bar"))]);
    let call = extraction
        .references
        .iter()
        .find(|site| site.name == "ping")
        .expect("property call");
    assert_eq!(call.receiver_type.as_deref(), Some("Bar"));
}

#[test]
fn php_static_calls_record_the_full_class_name_of_their_own_namespace() {
    let extraction = extract(
        Language::Php,
        r"<?php
namespace First {
    use Vendor\Post;
    use function Vendor\Tag;
    Post::one();
    Tag::two();
    self::three();
    $class::four();
    Vendor\helper();
}
namespace {
    Post::five();
    \Deep\Post::six();
}
",
    );
    for (name, class) in [
        ("one", Some(r"Vendor\Post")),
        ("two", Some(r"First\Tag")),
        ("three", None),
        ("four", None),
        ("helper", None),
        ("five", Some("Post")),
        ("six", Some(r"Deep\Post")),
    ] {
        let site = extraction
            .references
            .iter()
            .find(|site| site.name == name)
            .expect(name);
        assert_eq!(site.receiver_class.as_deref(), class, "{name}");
    }
}

#[test]
fn php_names_that_could_not_all_be_read_record_no_class() {
    let long = "a".repeat(2_000);
    let source = format!("<?php\nuse Vendor\\{long};\nPost::find();\n");

    let extraction = extract(Language::Php, &source);

    let site = extraction
        .references
        .iter()
        .find(|site| site.name == "find")
        .expect("static call");
    assert_eq!(site.receiver_class, None);
}

fn extract(language: Language, source: &str) -> Extraction {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("fixture extraction");
    assert_eq!(extraction.status, ExtractionStatus::Ok);
    extraction
}

fn assert_paths(extraction: &Extraction, expected: &[(&str, Option<&str>)]) {
    for &(name, path) in expected {
        let site = extraction
            .references
            .iter()
            .find(|site| site.name == name)
            .expect(name);
        assert_eq!(site.receiver_path.as_deref(), path, "{name}");
        assert_eq!(site.receiver_type, None, "{name}");
    }
}

fn assert_values(extraction: &Extraction, expected: &[(&str, Option<&str>)]) {
    for &(name, value) in expected {
        let member = extraction
            .symbols
            .iter()
            .find(|member| member.name == name)
            .expect(name);
        assert_eq!(member.value_type.as_deref(), value, "{name}");
    }
}
