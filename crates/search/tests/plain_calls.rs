#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "common/mod.rs"]
mod common;
#[path = "plain_calls/csharp.rs"]
mod csharp;
#[path = "plain_calls/go.rs"]
mod go;
#[path = "plain_calls/go_unproven.rs"]
mod go_unproven;
#[path = "plain_calls/php.rs"]
mod php;
#[path = "plain_calls/python.rs"]
mod python;
#[path = "plain_calls/rust.rs"]
mod rust;
#[path = "plain_calls/rust_unproven.rs"]
mod rust_unproven;
#[path = "plain_calls/script.rs"]
mod script;
#[path = "plain_calls/script_unproven.rs"]
mod script_unproven;
#[path = "plain_calls/support.rs"]
mod support;
