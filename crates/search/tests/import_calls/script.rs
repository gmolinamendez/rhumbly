use crate::support::{Case, Expected, run_cases};

const OTHER_TS: (&str, &str) = ("other.ts", "export function f(): number { return 0; }\n");
const OTHER_JS: (&str, &str) = ("other.js", "export function f() { return 0; }\n");

#[test]
fn script_named_namespace_default_and_commonjs_imports_link() {
    run_cases(&[
        Case {
            label: "ts named import links only to imported file",
            files: &[
                ("x.ts", "export function f(): number { return 1; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from './x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.ts",
                target: "f",
            },
        },
        Case {
            label: "ts namespace import links util.f()",
            files: &[
                ("util.ts", "export function f(): number { return 1; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import * as util from './util';\nexport function run() { return util.f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "util.ts",
                target: "f",
            },
        },
        Case {
            label: "ts default import links when export default names f",
            files: &[
                (
                    "x.ts",
                    "export default function f(): number { return 1; }\n",
                ),
                OTHER_TS,
                (
                    "a.ts",
                    "import f from './x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.ts",
                target: "f",
            },
        },
        Case {
            label: "js named, namespace, default and require imports link",
            files: &[
                ("x.js", "export default function f() { return 1; }\n"),
                OTHER_JS,
                (
                    "a.js",
                    "import f from './x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.js",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.js",
                target: "f",
            },
        },
        Case {
            label: "js commonjs require namespace links",
            files: &[
                (
                    "util.js",
                    "function f() { return 1; }\nmodule.exports = { f };\n",
                ),
                OTHER_JS,
                (
                    "a.js",
                    "const util = require('./util');\nfunction run() { return util.f(); }\n",
                ),
            ],
            call_file: "a.js",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "util.js",
                target: "f",
            },
        },
        Case {
            label: "ts overloaded function with single body links",
            files: &[
                (
                    "x.ts",
                    "export function f(x: number): number;\nexport function f(x: string): string;\nexport function f(x: number | string) { return x; }\n",
                ),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from './x';\nexport function run() { return f(1); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.ts",
                target: "f",
            },
        },
    ]);
}

#[test]
fn script_reexports_star_private_shadow_and_resolution_order() {
    run_cases(&[
        Case {
            label: "ts re-export by name",
            files: &[
                ("real.ts", "export function f(): number { return 1; }\n"),
                ("mid.ts", "export { f } from './real';\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from './mid';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "real.ts",
                target: "f",
            },
        },
        Case {
            label: "ts re-export by star through two index files",
            files: &[
                ("b/real.ts", "export function f(): number { return 1; }\n"),
                ("b/index.ts", "export * from './real';\n"),
                ("a/index.ts", "export * from '../b';\n"),
                OTHER_TS,
                (
                    "caller.ts",
                    "import { f } from './a';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "caller.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "b/real.ts",
                target: "f",
            },
        },
        Case {
            label: "private f in x.ts and export * from y.ts links to y.ts",
            files: &[
                ("y.ts", "export function f(): number { return 2; }\n"),
                (
                    "x.ts",
                    "function f(): number { return 1; }\nexport * from './y';\n",
                ),
                (
                    "a.ts",
                    "import { f } from './x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "y.ts",
                target: "f",
            },
        },
        Case {
            label: "./x prefers x.ts over x.js",
            files: &[
                ("x.ts", "export function f(): number { return 1; }\n"),
                ("x.js", "export function f() { return 2; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from './x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.ts",
                target: "f",
            },
        },
        Case {
            label: "./x prefers x.ts over x/index.ts",
            files: &[
                ("x.ts", "export function f(): number { return 1; }\n"),
                ("x/index.ts", "export function f(): number { return 2; }\n"),
                (
                    "a.ts",
                    "import { f } from './x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.ts",
                target: "f",
            },
        },
        Case {
            label: "./x.js resolves to x.ts when only x.ts exists",
            files: &[
                ("x.ts", "export function f(): number { return 1; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from './x.js';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "x.ts",
                target: "f",
            },
        },
        Case {
            label: "./x.mjs resolves to x.mts and diamond star export links",
            files: &[
                ("leaf.mts", "export function f(): number { return 1; }\n"),
                ("left.mts", "export * from './leaf.mjs';\n"),
                ("right.mts", "export * from './leaf.mjs';\n"),
                (
                    "barrel.mts",
                    "export * from './left.mjs';\nexport * from './right.mjs';\n",
                ),
                OTHER_TS,
                (
                    "a.mts",
                    "import { f } from './barrel.mjs';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.mts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "leaf.mts",
                target: "f",
            },
        },
        Case {
            label: "export default identifier and bare dot index import link",
            files: &[
                (
                    "pkg/index.ts",
                    "function f(): number { return 1; }\nexport default f;\n",
                ),
                OTHER_TS,
                (
                    "pkg/a.ts",
                    "import f from '.';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "pkg/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "pkg/index.ts",
                target: "f",
            },
        },
    ]);
}
