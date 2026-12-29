#![allow(clippy::expect_used)]

use super::classify;
use crate::{
    deadline::Deadline,
    impact::{
        Hunk, ImpactReport, SymbolChange,
        symbols::{Source, read},
    },
};
use rhumbly_core::{ContentHash, Language, RelativePath, Revision};
use rhumbly_workspace::git::line_hunks;
use std::time::Duration;

fn changes(
    language: Language,
    before: &str,
    after: &str,
    include_hunks: bool,
) -> Vec<SymbolChange> {
    let before = before.as_bytes();
    let after = after.as_bytes();
    let path = RelativePath::new("fixture").expect("fixture path");
    let mut report = ImpactReport::new(
        Revision::new("0".repeat(40)).expect("fixture revision"),
        16_384,
    )
    .expect("fixture report");
    let deadline = Deadline::after(Duration::from_secs(10));
    let mut declarations = |bytes: &[u8]| {
        let source = Source {
            path: &path,
            revision: "fixture",
            bytes,
            hash: ContentHash::new(*blake3::hash(bytes).as_bytes()),
            crlf_checkout: false,
        };
        read(&source, language, None, deadline, &mut report).expect("extract declarations")
    };
    let (old, new) = (declarations(before), declarations(after));
    let hunks: Vec<_> = if include_hunks {
        line_hunks(before, after, false)
            .map(|hunk| {
                let (before, after) = hunk.expect("fixture hunk range");
                Hunk {
                    before: before.into(),
                    after: after.into(),
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    classify(&old, &new, &hunks, before, after)
        .map(|change| change.fact())
        .collect()
}

#[test]
fn overloads_preserve_identical_declarations_when_their_order_changes() {
    let old = "class C { int F(int x) => 1; int F(string x) => 2; }";
    let new = "class C { int F(string x) => 2; int F(int x) => 3; }";
    let changes = changes(Language::CSharp, old, new, true);
    assert_eq!(changes.len(), 1);
    let change = &changes[0];
    let range = change.definition.provenance.byte_range;
    assert_eq!(change.kind.as_str(), "modified");
    assert_eq!(
        &new[range.start as usize..range.end as usize],
        "int F(int x) => 3;"
    );
}

#[test]
fn nested_edit_reports_innermost_declaration_and_containing_type() {
    let old = "class Outer { class Inner { int F() => 1; } }";
    let new = "class Outer { class Inner { int F() => 2; } }";
    let changes = changes(Language::CSharp, old, new, true);
    assert_eq!(changes.len(), 1);
    let change = &changes[0];
    assert_eq!(change.definition.qualified_name, "Outer.Inner.F");
    assert_eq!(
        change
            .context
            .as_ref()
            .map(|context| context.qualified_name.as_str()),
        Some("Outer.Inner")
    );
}

#[test]
fn rust_impl_method_retains_type_context() {
    let old = "struct Host; impl Host { fn check(&self) -> bool { false } }";
    let new = "struct Host; impl Host { fn check(&self) -> bool { true } }";
    let changes = changes(Language::Rust, old, new, true);
    let method = changes
        .iter()
        .find(|change| change.definition.name == "check")
        .expect("changed method");
    assert_eq!(method.kind.as_str(), "modified");
    assert_eq!(
        method.context.as_ref().map(|context| context.name.as_str()),
        Some("Host")
    );
}

#[test]
fn identical_method_bytes_in_different_types_remain_an_addition_and_deletion() {
    let old = "class A { void M() {} } class B {}";
    let new = "class A {} class B { void M() {} }";
    let changes = changes(Language::CSharp, old, new, true);
    let methods: Vec<_> = changes
        .iter()
        .filter(|change| change.definition.name == "M")
        .map(|change| {
            (
                change.kind.as_str(),
                change.definition.qualified_name.as_str(),
            )
        })
        .collect();
    assert_eq!(methods, [("added", "B.M"), ("deleted", "A.M")]);
}

#[test]
fn shared_line_only_marks_the_declaration_with_different_bytes() {
    for include_hunks in [true, false] {
        let changes = changes(
            Language::Rust,
            "fn a(){} fn b(){}",
            "fn a(){a()} fn b(){}",
            include_hunks,
        );
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.kind.as_str(), "modified");
        assert_eq!(change.definition.name, "a");
    }
}

#[test]
fn rust_contract_changes_distinguish_fields_visibility_and_implementation() {
    use crate::impact::ContractChange::*;
    let old = "pub struct Data { pub size: u32 }
        pub(crate) fn widen() {}
        trait Read { fn get(&self) -> u32; }
        pub enum Value { One(u32) }
        pub fn body() -> i32 { 1 }";
    let new = "pub struct Data { pub size: u64 }
        pub fn widen() {}
        trait Read { fn get(&self) -> u64; }
        pub enum Value { One(u64) }
        pub fn body() -> i32 { 2 }";
    let changes = changes(Language::Rust, old, new, true);
    for (name, kind) in [
        ("Data.size", SignatureChanged),
        ("widen", VisibilityChanged),
        ("Read.get", SignatureChanged),
        ("Value", SignatureChanged),
        ("body", BodyOnly),
    ] {
        assert!(
            changes.iter().any(|change| {
                change.definition.qualified_name == name && change.contract_change == Some(kind)
            }),
            "{name}"
        );
    }
}

#[test]
fn interface_headers_and_members_are_independent_contracts() {
    use crate::impact::ContractChange::*;
    for (language, old, new) in [
        (
            Language::CSharp,
            "interface Reader : IBase { int Read(); void Gone(); }",
            "interface Reader : IOther { long Read(); void Added(); }",
        ),
        (
            Language::Php,
            "<?php interface Reader extends IBase { function Read(): int; function Gone(): void; }",
            "<?php interface Reader extends IOther { function Read(): float; function Added(): void; }",
        ),
    ] {
        let changes = changes(language, old, new, true);
        for (name, kind) in [
            ("Reader", SignatureChanged),
            ("Read", SignatureChanged),
            ("Gone", ContractRemoved),
            ("Added", ContractAdded),
        ] {
            assert!(
                changes.iter().any(|change| {
                    change.definition.name == name && change.contract_change == Some(kind)
                }),
                "{language:?} {name}"
            );
        }
    }
}
