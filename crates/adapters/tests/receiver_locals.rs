#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "receiver_locals/csharp.rs"]
mod csharp;
#[path = "receiver_locals/php.rs"]
mod php;
#[path = "receiver_locals/php_rebinding.rs"]
mod php_rebinding;
#[path = "receiver_locals/support.rs"]
mod support;
