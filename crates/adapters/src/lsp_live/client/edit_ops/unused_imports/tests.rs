#![allow(clippy::expect_used)]

use super::*;
use std::time::Duration;

fn synthesized(language: Language, source: &str, line: u32) -> bool {
    let tree = parse(
        language,
        source.as_bytes(),
        Instant::now(),
        Duration::from_secs(5),
    )
    .expect("parse fixture");
    let line_text = source.lines().nth(line as usize).expect("line");
    let diagnostic = json!({
        "range": {"start": {"line": line, "character": 0},
                  "end": {"line": line, "character": line_text.len()}},
        "tags": [1]
    });
    deletion(tree.root_node(), source, language, &diagnostic).is_some()
}

#[test]
fn plain_unused_imports_get_a_synthesized_deletion() {
    assert!(synthesized(
        Language::Rust,
        "use std::fmt::Debug;\nfn main() {}\n",
        0
    ));
    assert!(synthesized(
        Language::Go,
        "package p\n\nimport \"strings\"\n\nfunc F() {}\n",
        2
    ));
}

#[test]
fn re_exports_and_side_effect_imports_are_never_deleted() {
    assert!(!synthesized(
        Language::Rust,
        "pub use std::fmt::Debug;\nfn main() {}\n",
        0
    ));
    assert!(!synthesized(
        Language::Go,
        "package p\n\nimport _ \"embed\"\n\nfunc F() {}\n",
        2
    ));
    assert!(!synthesized(
        Language::Go,
        "package p\n\nimport . \"strings\"\n\nfunc F() {}\n",
        2
    ));
    assert!(!synthesized(
        Language::Python,
        "from .core import Engine\n",
        0
    ));
    assert!(!synthesized(Language::Python, "from . import core\n", 0));
    assert!(synthesized(
        Language::Python,
        "from pathlib import Path\n",
        0
    ));
    let init = rhumbly_core::RelativePath::new("pkg/__init__.py").expect("path");
    assert!(supported(&init, Some("quickfix")));
}

#[test]
fn csharp_unused_usings_get_a_deletion_but_global_usings_do_not() {
    let source = "using System.Text;\nglobal using System.Linq;\nclass P {}\n";
    assert!(synthesized(Language::CSharp, source, 0));
    assert!(!synthesized(Language::CSharp, source, 1));
}

#[test]
fn php_unused_imports_get_a_deletion_only_for_standalone_statements() {
    let standalone = "<?php\n\nuse DateTimeImmutable as Unused;\n\nfunction f() {}\n";
    assert!(synthesized(Language::Php, standalone, 2));
    for shared in ["use App\\{First, Second};", "use App\\First, App\\Second;"] {
        let source = format!("<?php\n\n{shared}\n\nfunction f() {{}}\n");
        assert!(!synthesized(Language::Php, &source, 2), "{shared}");
    }
    let trait_use = "<?php\nclass A {\n    use SharedTrait;\n}\n";
    assert!(!synthesized(Language::Php, trait_use, 2));
}
