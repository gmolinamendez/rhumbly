#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{ExtractionStatus, Language, ReceiverKind};

fn assert_receiver_types(language: Language, source: &str, expected: &[(&str, Option<&str>)]) {
    let extraction = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract call sites");
    assert_eq!(extraction.status, ExtractionStatus::Ok, "{language:?}");
    for &(name, receiver_type) in expected {
        let mut calls = extraction
            .references
            .iter()
            .filter(|site| site.name == name);
        let site = calls.next().expect(name);
        assert!(calls.next().is_none(), "duplicate test call {name}");
        assert_eq!(site.receiver, ReceiverKind::Expression, "{name}");
        assert_eq!(site.receiver_type.as_deref(), receiver_type, "{name}");
    }
}

#[test]
fn csharp_records_receiver_types_from_member_and_type_syntax() {
    let source = r"
class Owner {
    private Lib.FieldType<int> field;
    private Lib.PropertyType Property { get; }
    void Run(Lib.ParamType<int>? parameter, dynamic unknown, Lib.ArrayType[] array) {
        parameter.FromParameter();
        Lib.LocalType local = default;
        local.FromLocal();
        var inferred = new Lib.InferredType<int>();
        inferred.FromInitializer();
        var opaque = Build();
        opaque.FromOpaqueInitializer();
        field.FromField();
        this.Property.FromProperty();
        new Lib.NewType<int>().FromCreation();
        unknown.FromDynamic();
        array.FromArray();
        later.BeforeDeclaration();
        Lib.LaterType later = default;
    }
}
";
    assert_receiver_types(
        Language::CSharp,
        source,
        &[
            ("FromParameter", Some("ParamType`1")),
            ("FromLocal", Some("LocalType`0")),
            ("FromInitializer", Some("InferredType`1")),
            ("FromOpaqueInitializer", None),
            ("FromField", Some("FieldType`1")),
            ("FromProperty", Some("PropertyType`0")),
            ("FromCreation", Some("NewType`1")),
            ("FromDynamic", None),
            ("FromArray", None),
            ("BeforeDeclaration", None),
        ],
    );
}

#[test]
fn csharp_records_no_type_for_type_parameters() {
    let source = r"
class Owner<TSelf> {
    TSelf field;
    void Run<TBuilder>(TBuilder builder, Lib.Concrete concrete) where TBuilder : Base {
        builder.FromMethodParameter();
        field.FromTypeParameter();
        concrete.FromConcrete();
    }
}
";
    assert_receiver_types(
        Language::CSharp,
        source,
        &[
            ("FromMethodParameter", None),
            ("FromTypeParameter", None),
            ("FromConcrete", Some("Concrete`0")),
        ],
    );
}

#[test]
fn php_records_receiver_types_from_parameters_assignments_and_properties() {
    let source = r"<?php
class Owner {
    private ?\Lib\PropertyType $property;
    function __construct(private \Lib\PromotedType $promoted) {}
    function run(\Lib\ParamType $parameter, A|B $union, mixed $unknown) {
        $parameter->fromParameter();
        $assigned = new \Lib\AssignedType();
        $assigned->fromAssignment();
        $this->property->fromProperty();
        $this->promoted->fromPromotion();
        (new \Lib\NewType())->fromCreation();
        $union->fromUnion();
        $unknown->fromMixed();
        $later->beforeAssignment();
        $later = new LaterType();
    }
}
";
    assert_receiver_types(
        Language::Php,
        source,
        &[
            ("fromParameter", Some("ParamType")),
            ("fromAssignment", Some("AssignedType")),
            ("fromProperty", Some("PropertyType")),
            ("fromPromotion", Some("PromotedType")),
            ("fromCreation", Some("NewType")),
            ("fromUnion", None),
            ("fromMixed", None),
            ("beforeAssignment", None),
        ],
    );
}

#[test]
fn rust_records_receiver_types_from_bindings_initializers_and_fields() {
    let source = r"
struct Owner {
    field: lib::FieldType<u8>,
}
impl Owner {
    fn run(&self, parameter: &mut lib::ParamType<u8>, tuple: (u8, u8)) {
        parameter.from_parameter();
        let local: lib::LocalType = todo!();
        local.from_annotation();
        let made = FactoryType::build();
        made.from_associated_call();
        let structure = StructType { value: 1 };
        structure.from_literal();
        self.field.from_field();
        let unknown = package::FactoryType::build();
        unknown.from_lowercase_head();
        tuple.from_tuple();
        later.before_declaration();
        let later: LaterType = todo!();
    }
}
";
    assert_receiver_types(
        Language::Rust,
        source,
        &[
            ("from_parameter", Some("ParamType")),
            ("from_annotation", Some("LocalType")),
            ("from_associated_call", Some("FactoryType")),
            ("from_literal", Some("StructType")),
            ("from_field", Some("FieldType")),
            ("from_lowercase_head", None),
            ("from_tuple", None),
            ("before_declaration", None),
        ],
    );
}

#[test]
fn exhausted_type_scan_keeps_the_call_without_a_hint() {
    let source = format!(
        "fn run() {{ let receiver: Service = todo!(); {} receiver.target(); }}",
        "let _ = 0; ".repeat(2_000)
    );
    assert_receiver_types(Language::Rust, &source, &[("target", None)]);
}
