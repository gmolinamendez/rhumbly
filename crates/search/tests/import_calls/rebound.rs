//! An export links only to the declaration that its name still has at run time.

use crate::{
    common::indexed,
    support::{callees, query_report},
};
use rhumbly_search::calls::CallQuery;

/// Resolutions of the call `f()` or `util.f()` in `caller` of the last file.
fn resolutions(files: &[(&str, &str)]) -> Vec<(String, u64, &'static str)> {
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, source)| (*path, source.as_bytes()))
        .collect();
    let workspace = indexed(&files);
    let report = query_report(workspace.path(), "caller", CallQuery::Callees, None);
    callees(&report.results)
        .iter()
        .flat_map(|call| &call.targets)
        .map(|target| {
            let definition = &target.definition;
            (
                definition.path.as_str().to_owned(),
                definition.line,
                target.resolution,
            )
        })
        .collect()
}

fn assert_unlinked(module: (&str, &str), caller: (&str, &str)) {
    let found = resolutions(&[module, caller]);
    assert!(
        found
            .iter()
            .all(|(_, _, resolution)| *resolution == "name_match"),
        "{found:?} for\n{}",
        module.1
    );
}

const TS_NAMED: (&str, &str) = (
    "a.ts",
    "import { f } from './x';\nexport function caller() { return f(); }\n",
);
const TS_SPACE: (&str, &str) = (
    "a.ts",
    "import * as x from './x';\nexport function caller() { return x.f(); }\n",
);
const PY_NAMED: (&str, &str) = ("a.py", "from x import f\ndef caller():\n    return f()\n");
const PY_MODULE: (&str, &str) = ("a.py", "import x\ndef caller():\n    return x.f()\n");

#[test]
fn a_nested_function_never_stands_for_an_export() {
    for source in [
        "export const f = wrap(impl);\nsetup(() => { function f() {} });\n",
        "const f = make();\nexport { f };\nsetup(() => { function f() {} });\n",
        "export class f {}\nsetup(() => { function f() {} });\n",
        "export let f;\nsetup(function () { function f() {} });\n",
    ] {
        assert_unlinked(("x.ts", source), TS_NAMED);
        assert_unlinked(("x.ts", source), TS_SPACE);
    }
    assert_unlinked(
        (
            "x.js",
            "const f = make();\nmodule.exports = { f };\nsetup(() => { function f() {} });\n",
        ),
        (
            "a.js",
            "const { f } = require('./x');\nfunction caller() { return f(); }\n",
        ),
    );
}

#[test]
fn a_reassigned_script_export_does_not_link() {
    for source in [
        "export function f() {}\nf = other;\n",
        "export let f = () => 1;\nexport function set(next) { f = next; }\n",
        "function f() {}\nexport { f };\n[f] = [other];\n",
        "function f() {}\nexport { f };\nfor (f of list) {}\n",
        "export function f() {}\n({ f } = other);\n",
        "export var f = () => 1;\nvar f = 2;\n",
    ] {
        assert_unlinked(("x.ts", source), TS_NAMED);
        assert_unlinked(("x.ts", source), TS_SPACE);
    }
}

#[test]
fn a_rebound_python_function_does_not_link() {
    for rebinding in [
        "f = real\n",
        "f = deco(f)\n",
        "f: object = 1\n",
        "f += 1\n",
        "del f\n",
        "for f in z:\n    pass\n",
        "if True:\n    f = None\n",
        "try:\n    f = g()\nexcept E:\n    pass\n",
        "with open('') as f:\n    pass\n",
        "(f := 1)\n",
        "f, g = 1, 2\n",
        "class f: pass\n",
        "import f\n",
        "def set():\n    global f\n    f = None\n",
        "match v:\n    case f: pass\n",
        "globals()['f'] = g\n",
        "globals().update(f=g)\n",
    ] {
        let source = format!("def f():\n    pass\n{rebinding}");
        assert_unlinked(("x.py", &source), PY_NAMED);
        assert_unlinked(("x.py", &source), PY_MODULE);
    }
}

#[test]
fn a_conditional_python_function_beside_another_binding_does_not_link() {
    for source in [
        "if win:\n    def f():\n        pass\nelse:\n    f = other\n",
        "try:\n    def f():\n        pass\nexcept E:\n    pass\nf = deco(f)\n",
        "if win:\n    def f():\n        pass\ndel f\n",
        "if win:\n    def f():\n        pass\nfor f in z:\n    pass\n",
        "f = g\nif win:\n    def f():\n        pass\n",
        "if win:\n    def f():\n        pass\nelse:\n    def f():\n        pass\n",
    ] {
        assert_unlinked(("x.py", source), PY_NAMED);
        assert_unlinked(("x.py", source), PY_MODULE);
    }
    let alone = "if win:\n    def f():\n        pass\n";
    let found = resolutions(&[("x.py", alone), PY_NAMED]);
    assert_eq!(found, [("x.py".to_owned(), 2, "imported")]);
}

#[test]
fn a_reassigned_or_merged_commonjs_export_does_not_link() {
    let caller = (
        "a.js",
        "const { f } = require('./x');\nfunction caller() { return f(); }\n",
    );
    let origin = ("y.js", "function f() {}\nmodule.exports = { f };\n");
    for source in [
        "let { f } = require('./y');\nf = wrap(f);\nmodule.exports = { f };\n",
        "function f() {}\nexports.f = f;\nObject.assign(exports, other);\n",
        "function f() {}\nmodule.exports = { f };\nObject.assign(module.exports, other);\n",
        "function f() {}\nexports.f = f;\nObject.defineProperty(exports, 'f', { value: g });\n",
        "function f() {}\nexports.f = f;\nObject.defineProperty(exports, name, { value: g });\n",
        "function f() {}\neval('f = g');\nmodule.exports = { f };\n",
        "function f() {}\nexports.f = f;\ndelete exports.f;\n",
        "function f() {}\n{ function f() {} }\nmodule.exports = { f };\n",
    ] {
        let found = resolutions(&[origin, ("x.js", source), caller]);
        assert!(
            found
                .iter()
                .all(|(_, _, resolution)| *resolution == "name_match"),
            "{found:?} for\n{source}"
        );
    }
    for plain in [
        "const { f } = require('./y');\nmodule.exports = { f };\n",
        "Object.defineProperty(exports, '__esModule', { value: true });\nconst { f } = require('./y');\nexports.f = f;\n",
    ] {
        let found = resolutions(&[origin, ("x.js", plain), caller]);
        assert_eq!(found, [("y.js".to_owned(), 1, "imported")], "{plain}");
    }
}

#[test]
fn a_package_attribute_is_not_its_submodule() {
    let caller = (
        "a.py",
        "from pkg import util\ndef caller():\n    return util.f()\n",
    );
    let submodule = ("pkg/util.py", "def f():\n    pass\n");
    for attribute in [
        "util = U()\n",
        "class util: pass\n",
        "from other import thing as util\n",
    ] {
        let found = resolutions(&[("pkg/__init__.py", attribute), submodule, caller]);
        assert!(
            found
                .iter()
                .all(|(_, _, resolution)| *resolution == "name_match"),
            "{attribute}: {found:?}"
        );
    }
    let found = resolutions(&[("pkg/__init__.py", "other = 1\n"), submodule, caller]);
    assert_eq!(found, [("pkg/util.py".to_owned(), 1, "imported")]);
}

#[test]
fn a_single_declaration_links_beside_inner_names() {
    for (source, line) in [
        (
            "setup(() => { function f() {} });\nexport function f() {}\n",
            2,
        ),
        (
            "export { f };\nfunction f() {}\nsetup(() => { function f() {} });\n",
            2,
        ),
        ("function g(f) { f = 1; }\nexport const f = () => 1;\n", 2),
        (
            "function f() {}\nfunction g() { let f; f = 1; }\nexport { f };\n",
            1,
        ),
    ] {
        for caller in [TS_NAMED, TS_SPACE] {
            let found = resolutions(&[("x.ts", source), caller]);
            assert_eq!(found, [("x.ts".to_owned(), line, "imported")], "{source}");
        }
    }
    for source in [
        "@deco\ndef f():\n    pass\n",
        "def g(f):\n    f = 1\ndef f():\n    pass\n",
        "class K:\n    f = 1\ndef f():\n    pass\n",
    ] {
        let found = resolutions(&[("x.py", source), PY_NAMED]);
        assert_eq!(found.len(), 1, "{source}: {found:?}");
        assert_eq!(found[0].2, "imported", "{source}");
    }
}

#[test]
fn a_fixture_package_and_a_broken_tsconfig_resolve_nothing() {
    let caller = (
        "src/a.ts",
        "import { f } from 'lib';\nexport function caller() { return f(); }\n",
    );
    let package = r#"{"name":"lib","main":"index.js"}"#;
    let source = "export function f() {}\n";
    let fixture = [
        ("test/fixtures/lib/package.json", package),
        ("test/fixtures/lib/index.ts", source),
        caller,
    ];
    let broken = [
        ("tsconfig.json", "{ broken"),
        ("packages/lib/package.json", package),
        ("packages/lib/index.ts", source),
        caller,
    ];
    for files in [&fixture[..], &broken[..]] {
        let found = resolutions(files);
        assert!(
            found
                .iter()
                .all(|(_, _, resolution)| *resolution == "name_match"),
            "{found:?}"
        );
    }
    let named_test = [
        ("packages/test/package.json", package),
        ("packages/test/index.js", "export function other() {}\n"),
        ("packages/test/index.ts", source),
        caller,
    ];
    let found = resolutions(&named_test);
    assert_eq!(
        found,
        [("packages/test/index.ts".to_owned(), 1, "imported")]
    );
    let found = resolutions(&[broken[1], broken[2], caller]);
    assert_eq!(found, [("packages/lib/index.ts".to_owned(), 1, "imported")]);
}
