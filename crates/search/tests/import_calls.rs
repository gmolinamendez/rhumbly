#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "import_calls/bounds.rs"]
mod bounds;
#[path = "common/mod.rs"]
mod common;
#[path = "import_calls/go.rs"]
mod go;
#[path = "import_calls/go_negative.rs"]
mod go_negative;
#[path = "import_calls/integration.rs"]
mod integration;
#[path = "import_calls/python.rs"]
mod python;
#[path = "import_calls/python_overload.rs"]
mod python_overload;
#[path = "import_calls/rebound.rs"]
mod rebound;
#[path = "import_calls/script.rs"]
mod script;
#[path = "import_calls/script_negative.rs"]
mod script_negative;
#[path = "import_calls/script_packages.rs"]
mod script_packages;
#[path = "import_calls/script_tsconfig.rs"]
mod script_tsconfig;
#[path = "import_calls/support.rs"]
mod support;
