use super::{call_ordinals, extract};
use rhumbly_core::Language;

#[test]
fn script_calls_link_to_import_ordinals() {
    for lang in [Language::TypeScript, Language::JavaScript] {
        assert_eq!(
            call_ordinals(lang, "import { f } from './x';\nf();", "f"),
            [Some(0)]
        );
        assert_eq!(
            call_ordinals(lang, "import { f as g } from './x';\ng();", "g"),
            [Some(0)]
        );
        assert_eq!(
            call_ordinals(lang, "import * as u from './x';\nu.f();\nu?.f();", "f"),
            [Some(0), Some(0)]
        );
        assert_eq!(
            call_ordinals(
                lang,
                "const { f, a: b } = require('./x');\nconst u = require('./u');\nf();\nb();\nu.h();",
                "f",
            ),
            [Some(0)]
        );
        assert_eq!(
            call_ordinals(
                lang,
                "const { f, a: b } = require('./x');\nconst u = require('./u');\nf();\nb();\nu.h();",
                "b",
            ),
            [Some(1)]
        );
        assert_eq!(
            call_ordinals(
                lang,
                "const { f, a: b } = require('./x');\nconst u = require('./u');\nf();\nb();\nu.h();",
                "h",
            ),
            [Some(2)]
        );
        assert_eq!(
            call_ordinals(
                lang,
                "import { f } from './x';\nfunction outer() { function inner() { f(); } }",
                "f",
            ),
            [Some(0)]
        );
    }
    assert_eq!(
        call_ordinals(
            Language::TypeScript,
            "import x = require('./x');\nx.f();",
            "f",
        ),
        [Some(0)]
    );
    assert_eq!(
        call_ordinals(
            Language::TypeScript,
            "import { f } from './x';\nexport function App() { return <div>{f()}</div>; }",
            "f",
        ),
        [Some(0)]
    );
}

#[test]
fn script_exclusions_leave_import_ordinal_and_plain_scope_none() {
    let cases: &[(&str, Language, &str, &str)] = &[
        (
            "parameter shadows import",
            Language::JavaScript,
            "import { f } from './x';\nfunction g(f) { f(); }",
            "f",
        ),
        (
            "local shadows import",
            Language::JavaScript,
            "import { f } from './x';\nfunction g() { const f = () => 1; f(); }",
            "f",
        ),
        (
            "inner function shadows import",
            Language::JavaScript,
            "import { f } from './x';\nfunction g() { function f() {} f(); }",
            "f",
        ),
        (
            "catch variable shadows import",
            Language::JavaScript,
            "import { f } from './x';\ntry {} catch (f) { f(); }",
            "f",
        ),
        (
            "reassigned import",
            Language::JavaScript,
            "import { f } from './x';\nf = other;\nf();",
            "f",
        ),
        (
            "new f()",
            Language::JavaScript,
            "import { f } from './x';\nnew f();",
            "f",
        ),
        (
            "tagged template",
            Language::JavaScript,
            "import { f } from './x';\nf`hello`;",
            "f",
        ),
        (
            "ts decorator",
            Language::TypeScript,
            "import { f } from './x';\n@f()\nclass C {}",
            "f",
        ),
        (
            "deep member u.v.f() in js",
            Language::JavaScript,
            "import * as u from './x';\nu.v.f();",
            "f",
        ),
        (
            "this.f()",
            Language::JavaScript,
            "import { f } from './x';\nclass C { m() { this.f(); } }",
            "f",
        ),
        (
            "inside with",
            Language::JavaScript,
            "import { f } from './x';\nwith (obj) { f(); }",
            "f",
        ),
        (
            "after eval",
            Language::JavaScript,
            "import { f } from './x';\neval('var f = 1');\nf();",
            "f",
        ),
    ];
    for (label, lang, source, name) in cases {
        let extraction = extract(*lang, source);
        for reference in extraction.references.iter().filter(|r| r.name == *name) {
            assert_eq!(reference.import_ordinal, None, "{label}");
            if *label != "inner function shadows import" {
                assert_eq!(reference.plain_scope, None, "{label}");
            }
        }
    }
    let subscript = extract(Language::JavaScript, "import * as u from './x';\nu[f]();");
    assert!(
        subscript
            .references
            .iter()
            .all(|r| r.import_ordinal.is_none())
    );
}

#[test]
fn python_calls_and_exclusions() {
    assert_eq!(
        call_ordinals(Language::Python, "from .x import f as g\ng()\n", "g"),
        [Some(0)]
    );
    assert_eq!(
        call_ordinals(Language::Python, "import a.b as m\nm.f()\n", "f"),
        [Some(0)]
    );
    assert_eq!(
        call_ordinals(Language::Python, "import a.b\na.b.f()\n", "f"),
        [Some(0)]
    );
    assert_eq!(
        call_ordinals(
            Language::Python,
            "import a.b\nimport a.c\na.b.f()\na.c.g()\n",
            "f",
        ),
        [Some(0)]
    );
    assert_eq!(
        call_ordinals(
            Language::Python,
            "import a.b\nimport a.c\na.b.f()\na.c.g()\n",
            "g",
        ),
        [Some(1)]
    );
    assert_eq!(
        call_ordinals(
            Language::Python,
            "def a():\n    from x import f\n    f()\ndef b():\n    from y import f\n    f()\n",
            "f",
        ),
        [Some(1), Some(3)]
    );
    assert_eq!(
        call_ordinals(
            Language::Python,
            "def a():\n    from x import f\ndef b():\n    f()\n",
            "f",
        ),
        [None]
    );
    assert_eq!(
        call_ordinals(
            Language::Python,
            "from x import f\ndef outer():\n    def inner():\n        f()\n",
            "f",
        ),
        [Some(0)]
    );

    let excluded: &[(&str, &str, &str)] = &[
        ("param shadow", "from x import f\ndef g(f):\n    f()\n", "f"),
        (
            "local shadow",
            "from x import f\ndef g():\n    f = 1\n    f()\n",
            "f",
        ),
        (
            "inner def shadow",
            "from x import f\ndef g():\n    def f(): pass\n    f()\n",
            "f",
        ),
        (
            "except shadow",
            "from x import f\ntry:\n    pass\nexcept Exception as f:\n    f()\n",
            "f",
        ),
        ("reassigned", "from x import f\nf = other\nf()\n", "f"),
        (
            "ambiguous try/except",
            "try:\n    from a import f\nexcept ImportError:\n    from b import f\nf()\n",
            "f",
        ),
        (
            "decorator",
            "from x import f\n@f()\ndef g():\n    pass\n",
            "f",
        ),
        (
            "dotted root shadowed",
            "import a.b\ndef g(a):\n    a.b.f()\n",
            "f",
        ),
        (
            "dotted root reassigned",
            "import a.b\na = other\na.b.f()\n",
            "f",
        ),
    ];
    for (label, source, name) in excluded {
        let extraction = extract(Language::Python, source);
        let calls: Vec<_> = extraction
            .references
            .iter()
            .filter(|r| r.name == *name)
            .collect();
        assert!(!calls.is_empty(), "expected call for {label}");
        for reference in calls {
            assert_eq!(reference.import_ordinal, None, "{label}");
        }
    }
}
