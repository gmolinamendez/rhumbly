use super::{assert_rows, extract};
use rhumbly_core::Language;

#[test]
fn python_module_level_imports_and_defs() {
    let cases: &[(&str, &[super::Row<'_>], bool)] = &[
        (
            "from .x import f as g\n",
            &[(Some("g"), Some("g"), "f", Some(".x"))],
            true,
        ),
        (
            "from . import x\n",
            &[(Some("x"), Some("x"), "x", Some("."))],
            true,
        ),
        ("from x import *\n", &[], false),
        (
            "import a.b as m\n",
            &[(Some("m"), Some("m"), "*", Some("a.b"))],
            true,
        ),
        (
            "import a.b\n",
            &[(Some("a.b"), None, "*", Some("a.b"))],
            true,
        ),
        (
            "import m\n",
            &[(Some("m"), Some("m"), "*", Some("m"))],
            true,
        ),
        (
            "def f():\n    pass\nclass C:\n    def method(self):\n        pass\n",
            &[(None, Some("f"), "f", None), (None, Some("C"), "C", None)],
            true,
        ),
    ];
    for (source, expected, complete) in cases {
        assert_rows(Language::Python, source, expected, *complete);
    }
}

#[test]
fn python_function_imports_and_conditional_rebindings() {
    assert_rows(
        Language::Python,
        "def run():\n    from .x import f as g\n    import a.b as m\n    import a.b\n    def inner():\n        pass\n",
        &[
            (None, Some("run"), "run", None),
            (Some("g"), None, "f", Some(".x")),
            (Some("m"), None, "*", Some("a.b")),
            (Some("a.b"), None, "*", Some("a.b")),
        ],
        true,
    );
    assert_rows(
        Language::Python,
        "try:\n    from a import f\nexcept ImportError:\n    from b import f\n",
        &[
            (Some("f"), Some("f"), "f", Some("a")),
            (Some("f"), Some("f"), "f", Some("b")),
        ],
        true,
    );
    assert_rows(
        Language::Python,
        "if cond:\n    from a import f\nelse:\n    from b import f\n",
        &[
            (Some("f"), Some("f"), "f", Some("a")),
            (Some("f"), Some("f"), "f", Some("b")),
        ],
        true,
    );
}

#[test]
fn python_invalid_syntax_oversized_and_cap() {
    let long_mod = "a".repeat(1025);
    let long_import = format!("from {long_mod} import f\n");
    // The bound name is known, but nothing can link to it.
    assert_rows(
        Language::Python,
        &long_import,
        &[(None, Some("f"), "f", None)],
        false,
    );
    assert_rows(Language::Python, "from a import\n", &[], false);

    let mut many = String::new();
    for i in 0..5_000 {
        many.push_str(&format!("from m{i} import f{i}\n"));
    }
    let extraction = extract(Language::Python, &many);
    assert_eq!(extraction.import_names.len(), 4_096);
    assert!(!extraction.import_names_complete);
}

#[test]
fn python_overload_decorators_emit_no_export_row() {
    let source = concat!(
        "from typing import overload\n",
        "import typing\n",
        "import typing as t\n",
        "import typing_extensions\n",
        "\n",
        "@overload\n",
        "def f(x: int) -> int: ...\n",
        "@typing.overload\n",
        "def f(x: str) -> str: ...\n",
        "@t.overload\n",
        "def f(x: bytes) -> bytes: ...\n",
        "@typing_extensions.overload\n",
        "def f(x: float) -> float: ...\n",
        "def f(x):\n",
        "    return x\n",
    );
    let extraction = extract(Language::Python, source);
    assert!(extraction.import_names_complete);
    let f_exports: Vec<_> = extraction
        .import_names
        .iter()
        .filter(|row| row.exported.as_deref() == Some("f"))
        .collect();
    assert_eq!(
        f_exports.len(),
        1,
        "expected only implementation export row"
    );
    assert_eq!(f_exports[0].module, None);
    let impl_def = extraction
        .symbols
        .iter()
        .rfind(|sym| sym.name == "f")
        .expect("implementation symbol");
    assert_eq!(f_exports[0].range, impl_def.name_range);

    let conditional =
        "if flag:\n    def g():\n        return 1\nelse:\n    def g():\n        return 2\n";
    let cond_extraction = extract(Language::Python, conditional);
    let g_exports: Vec<_> = cond_extraction
        .import_names
        .iter()
        .filter(|row| row.exported.as_deref() == Some("g"))
        .collect();
    assert_eq!(g_exports.len(), 2, "conditional defs emit two export rows");
}
