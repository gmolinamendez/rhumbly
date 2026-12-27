use super::{assert_rows, extract};
use rhumbly_core::Language;

const SCRIPT_LANGS: [Language; 2] = [Language::TypeScript, Language::JavaScript];

#[test]
fn esm_imports_and_reexports() {
    let cases: &[(&str, &[super::Row<'_>])] = &[
        (
            "import { f } from './x';",
            &[(Some("f"), None, "f", Some("./x"))],
        ),
        (
            "import { f as g } from './x';",
            &[(Some("g"), None, "f", Some("./x"))],
        ),
        (
            "import d from './x';",
            &[(Some("d"), None, "default", Some("./x"))],
        ),
        (
            "import * as u from './x';",
            &[(Some("u"), None, "*", Some("./x"))],
        ),
        (
            "import d, { f, a as b } from './x';",
            &[
                (Some("d"), None, "default", Some("./x")),
                (Some("f"), None, "f", Some("./x")),
                (Some("b"), None, "a", Some("./x")),
            ],
        ),
        (
            "export { f as g } from './x';",
            &[(None, Some("g"), "f", Some("./x"))],
        ),
        (
            "export * from './x';",
            &[(None, Some("*"), "*", Some("./x"))],
        ),
        (
            "export * as u from './x';",
            &[(None, Some("u"), "*", Some("./x"))],
        ),
    ];
    for lang in SCRIPT_LANGS {
        for (source, expected) in cases {
            assert_rows(lang, source, expected, true);
        }
    }
}

#[test]
fn esm_local_and_default_exports() {
    let cases: &[(&str, &[super::Row<'_>])] = &[
        (
            "export function f() {}\nexport const g = () => {};\nexport class C {}",
            &[
                (None, Some("f"), "f", None),
                (None, Some("g"), "g", None),
                (None, Some("C"), "C", None),
            ],
        ),
        (
            "function f() {}\nexport { f as g };",
            &[(None, Some("g"), "f", None)],
        ),
        (
            "import { orig as f } from './x';\nexport { f as g };",
            &[
                (Some("f"), None, "orig", Some("./x")),
                (None, Some("g"), "orig", Some("./x")),
            ],
        ),
        (
            "import * as u from './x';\nexport { u as ns };",
            &[
                (Some("u"), None, "*", Some("./x")),
                (None, Some("ns"), "*", Some("./x")),
            ],
        ),
        (
            "export default function f() {}",
            &[(None, Some("default"), "f", None)],
        ),
        (
            "function f() {}\nexport default f;",
            &[(None, Some("default"), "f", None)],
        ),
        ("export default 1 + 2;", &[]),
        ("export default function() {}", &[]),
        ("export default () => 1;", &[]),
    ];
    for lang in SCRIPT_LANGS {
        for (source, expected) in cases {
            assert_rows(lang, source, expected, true);
        }
    }
}

#[test]
fn commonjs_require_and_exports() {
    let cases: &[(&str, &[super::Row<'_>], bool)] = &[
        (
            "const { f, a: b } = require('./x');",
            &[
                (Some("f"), None, "f", Some("./x")),
                (Some("b"), None, "a", Some("./x")),
            ],
            true,
        ),
        (
            "const u = require('./x');",
            &[(Some("u"), None, "*", Some("./x"))],
            true,
        ),
        (
            "function f() {}\nexports.f = f;",
            &[(None, Some("f"), "f", None)],
            true,
        ),
        (
            "function f() {}\nmodule.exports.f = f;",
            &[(None, Some("f"), "f", None)],
            true,
        ),
        (
            "function f() {}\nfunction h() {}\nmodule.exports = { f, g: h };",
            &[(None, Some("f"), "f", None), (None, Some("g"), "h", None)],
            true,
        ),
        (
            "const { orig: f } = require('./x');\nconst u = require('./u');\nexports.f = f;\nmodule.exports = { u, alias: f };",
            &[
                (Some("f"), None, "orig", Some("./x")),
                (Some("u"), None, "*", Some("./u")),
                (None, Some("f"), "orig", Some("./x")),
                (None, Some("u"), "*", Some("./u")),
                (None, Some("alias"), "orig", Some("./x")),
            ],
            true,
        ),
        ("exports.f = () => {};", &[], true),
        (
            "function g() { const { x } = require('./y'); }\nconst [z] = require('./z');\nfunction f() {}\nmodule.exports = { f };",
            &[(None, Some("f"), "f", None)],
            true,
        ),
        ("exports.a = exports.b = f;", &[], false),
        ("module.exports = { ...f };", &[], false),
        ("module.exports = { [f]: f };", &[], false),
        ("module.exports = f;", &[], false),
        ("exports['f'] = f;", &[], false),
        ("if (ok) { exports.f = f; }", &[], false),
        (
            "module.exports = { f, g: () => 1, h() {} };",
            &[(None, Some("f"), "f", None)],
            true,
        ),
        (
            "exports.f = f;\nexports.f = () => {};",
            &[(None, Some("f"), "f", None)],
            false,
        ),
    ];
    for lang in SCRIPT_LANGS {
        for (source, expected, complete) in cases {
            assert_rows(lang, source, expected, *complete);
        }
    }
}

#[test]
fn typescript_type_only_import_require_and_tsx() {
    assert_rows(
        Language::TypeScript,
        "import type { T } from './t';\nexport type { T } from './t';\nimport { type U, f } from './x';\nexport { type U, f };\nexport interface I {}\nexport type Alias = number;",
        &[
            (Some("f"), None, "f", Some("./x")),
            (None, Some("f"), "f", Some("./x")),
        ],
        true,
    );
    assert_rows(
        Language::TypeScript,
        "import x = require('./x');",
        &[(Some("x"), None, "*", Some("./x"))],
        true,
    );
    assert_rows(
        Language::TypeScript,
        "import { f } from './x';\nexport function App() { return <div />; }",
        &[
            (Some("f"), None, "f", Some("./x")),
            (None, Some("App"), "App", None),
        ],
        true,
    );
}

#[test]
fn invalid_specifiers_string_exports_syntax_errors_and_caps() {
    let long_mod = "a".repeat(1025);
    let long_import = format!("import {{ f }} from './{long_mod}';");
    for lang in SCRIPT_LANGS {
        assert_rows(
            lang,
            "import { ok } from './good';\nimport x from '';",
            &[(Some("ok"), None, "ok", Some("./good"))],
            false,
        );
        assert_rows(lang, "function f() {}\nexport { f as \"g\" };", &[], false);
        assert_rows(lang, "import { from './x';", &[], false);
        assert_rows(lang, &long_import, &[], false);
        assert_rows(lang, "import { f } from './a\0b';", &[], false);
    }

    let mut many = String::new();
    for i in 0..5_000 {
        many.push_str(&format!("import {{ f{i} }} from './m{i}';\n"));
    }
    let extraction = extract(Language::TypeScript, &many);
    assert_eq!(extraction.import_names.len(), 4_096);
    assert!(!extraction.import_names_complete);
}
