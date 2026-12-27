#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]
//! Laravel container calls name the class of the value they return (FR-03).

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::Language;

fn receiver_type(expression: &str) -> Option<String> {
    let source =
        format!("<?php\nclass Page {{\n  function show($id) {{\n    {expression}\n  }}\n}}\n");
    let extraction = extractor_for(Language::Php)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract call sites");
    extraction
        .references
        .into_iter()
        .find(|site| site.name == "target")
        .expect("target call")
        .receiver_type
}

#[test]
fn a_container_call_with_a_class_constant_names_the_type() {
    for expression in [
        "app(Clock::class)->target();",
        "\\app(\\Lib\\Clock::class)->target();",
        "app(Clock::class, ['zone' => 1])->target();",
        "app()->make(Clock::class)->target();",
        "$this->app->make(Clock::class)->target();",
        "$app->makeWith(Clock::class, [])->target();",
        "App::make(Clock::class)->target();",
        "(app(Clock::class))->target();",
        "$clock = app(Clock::class); $clock->target();",
        "$clock = new Clock; $clock = app(Clock::class); $clock->target();",
    ] {
        assert_eq!(
            receiver_type(expression).as_deref(),
            Some("Clock"),
            "{expression}"
        );
    }
}

#[test]
fn anything_else_in_a_container_call_names_no_type() {
    for expression in [
        "app('clock')->target();",
        "app($id)->target();",
        "app()->target();",
        "app(Clock::NAME)->target();",
        "app(self::class)->target();",
        "app(name: Clock::class)->target();",
        "app(...[Clock::class])->target();",
        "app(new Clock)->target();",
        "resolve(Clock::class)->target();",
        "make(Clock::class)->target();",
        "$factory->make(Clock::class)->target();",
        "$this->factory->make(Clock::class)->target();",
        "app($id)->make(Clock::class)->target();",
        "App::get(Clock::class)->target();",
        "Factory::make(Clock::class)->target();",
        "$clock = app(Clock::class); $clock = app(Watch::class); $clock->target();",
        "$clock = app(Clock::class); $clock = $id; $clock->target();",
    ] {
        assert_eq!(receiver_type(expression), None, "{expression}");
    }
}
