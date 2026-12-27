use super::{check, extract};
use proptest::prelude::*;
use rhumbly_adapters::application::AppLimits;

#[test]
fn blade_ignores_opaque_regions_and_reads_literal_directives_and_components() {
    let source = r#"é {{-- @include('wrong1') --}}
<!-- <x-wrong2 /> --> @verbatim @extends('wrong3') @endverbatim
@php $value = "@include('wrong4')"; @endphp
<?php $value = "@include('wrong5')"; ?>
@@include('wrong6') @include($dynamic) @include("users.$dynamic")
@include('wrong7' . $suffix) @props(['wrong8'] + $dynamic + ['wrong9'])
@extends('layouts.app') @includeIf('users.show', fn() => ['nested' => ')'])
<x-forms.label /> @props(['id', 'label' => fn() => ['nested' => ']']])
"#;
    check(
        "resources/views/components/forms/input.blade.php",
        source,
        &[
            ("view", "components.forms.input", None, "inferred"),
            ("blade_component", "x-forms.input", None, "inferred"),
            ("view_reference", "layouts.app", Some("extends"), "explicit"),
            ("view_reference", "users.show", Some("include"), "explicit"),
            (
                "view_reference",
                "x-forms.label",
                Some("component"),
                "explicit",
            ),
            (
                "view_parameter",
                "components.forms.input.id",
                None,
                "explicit",
            ),
            (
                "view_parameter",
                "components.forms.input.label",
                None,
                "explicit",
            ),
        ],
    );
    let output = extract("other.blade.php", source.as_bytes(), AppLimits::default());
    let include = output
        .facts
        .iter()
        .find(|fact| fact.name == "users.show")
        .expect("literal include");
    assert_eq!(
        include.byte_range.start(),
        source.find("@includeIf").expect("directive") as u64
    );
}

#[test]
fn nested_projects_and_conditional_includes_are_supported() {
    check(
        "apps/shop/resources/views/cart/index.blade.php",
        "@includeWhen($user, 'cart.user', ['a' => 1]) @includeUnless('literal', 'cart.guest') @includeWhen('alone')",
        &[
            ("view", "cart.index", None, "inferred"),
            ("view_reference", "cart.user", Some("include"), "explicit"),
            ("view_reference", "cart.guest", Some("include"), "explicit"),
        ],
    );
}

#[test]
fn slots_are_not_components_and_unclosed_constructs_mark_the_result_incomplete() {
    check(
        "page.blade.php",
        "<x-slot name=\"title\"> <x-slot:footer> <x-slots />",
        &[("view_reference", "x-slots", Some("component"), "explicit")],
    );
    check(
        "page.blade.php",
        "dev@php.net dev@verbatim dev@include('hidden') @include('footer')",
        &[("view_reference", "footer", Some("include"), "explicit")],
    );
    for source in [
        "{{-- open @include('hidden')",
        "@verbatim @include('hidden')",
        "@php $x = 1; @include('hidden')",
        "@include('hidden'",
    ] {
        let output = extract("page.blade.php", source.as_bytes(), AppLimits::default());
        assert!(output.truncated && output.facts.is_empty(), "{source}");
    }
    let output = extract("page.blade.php", b"<?php $x = 1;", AppLimits::default());
    assert!(!output.truncated);
}

#[test]
fn empty_blade_template_uses_the_whole_empty_file_as_evidence() {
    let output = extract("resources/views/blank.blade.php", b"", AppLimits::default());
    assert!(!output.truncated);
    assert_eq!(output.facts.len(), 1);
    let view = &output.facts[0];
    assert_eq!(view.category.as_str(), "view");
    assert_eq!(view.name, "blank");
    assert_eq!(view.certainty.as_str(), "inferred");
    assert_eq!((view.byte_range.start(), view.byte_range.end()), (0, 0));
}

#[test]
fn blade_marks_budget_exhaustion() {
    use std::time::Duration;
    let source = b"@include('one', f([[]])) @extends('two')";
    for limits in [
        AppLimits {
            max_input_bytes: 4,
            ..AppLimits::default()
        },
        AppLimits {
            max_facts: 1,
            ..AppLimits::default()
        },
        AppLimits {
            max_depth: 1,
            ..AppLimits::default()
        },
        AppLimits {
            timeout: Duration::ZERO,
            ..AppLimits::default()
        },
    ] {
        let output = extract("page.blade.php", source, limits);
        assert!(output.truncated, "{limits:?}");
        assert!(output.facts.len() <= limits.max_facts);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, rng_seed: proptest::test_runner::RngSeed::Fixed(41), ..ProptestConfig::default() })]

    #[test]
    fn blade_ranges_stay_inside_arbitrary_byte_source(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let mut source = bytes;
        source.extend_from_slice(b"@include('footer') <x-label />");
        let output = extract("resources/views/page.blade.php", &source, AppLimits::default());
        for fact in output.facts {
            prop_assert!(fact.byte_range.start() < fact.byte_range.end());
            prop_assert!(fact.byte_range.end() <= source.len() as u64);
        }
    }
}
