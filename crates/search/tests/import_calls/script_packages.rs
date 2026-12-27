use crate::support::{Case, Expected, run_cases};

const OTHER_TS: (&str, &str) = ("other.ts", "export function f(): number { return 0; }\n");

#[test]
fn monorepo_packages_bare_subpath_and_precedence_link() {
    run_cases(&[
        Case {
            label: "scoped package bare import uses source field",
            files: &[
                (
                    "packages/pkg/package.json",
                    r#"{ "name": "@scope/pkg", "source": "./src/entry.ts", "main": "./dist/index.js" }"#,
                ),
                (
                    "packages/pkg/src/entry.ts",
                    "export function f(): number { return 1; }\n",
                ),
                OTHER_TS,
                (
                    "apps/web/a.ts",
                    "import { f } from '@scope/pkg';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "apps/web/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "packages/pkg/src/entry.ts",
                target: "f",
            },
        },
        Case {
            label: "scoped package skips .d.ts types and missing dist main, falls back to src/index",
            files: &[
                (
                    "packages/pkg/package.json",
                    r#"{ "name": "@scope/pkg", "types": "./dist/index.d.ts", "main": "./dist/index.js" }"#,
                ),
                (
                    "packages/pkg/dist/index.d.ts",
                    "export declare function f(): number;\n",
                ),
                (
                    "packages/pkg/src/index.ts",
                    "export function f(): number { return 1; }\n",
                ),
                OTHER_TS,
                (
                    "apps/web/a.ts",
                    "import { f } from '@scope/pkg';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "apps/web/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "packages/pkg/src/index.ts",
                target: "f",
            },
        },
        Case {
            label: "scoped package subpath resolves below package and below src/",
            files: &[
                ("packages/pkg/package.json", r#"{ "name": "@scope/pkg" }"#),
                (
                    "packages/pkg/src/sub.ts",
                    "export function f(): number { return 1; }\n",
                ),
                OTHER_TS,
                (
                    "apps/web/a.ts",
                    "import { f } from '@scope/pkg/sub';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "apps/web/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "packages/pkg/src/sub.ts",
                target: "f",
            },
        },
        Case {
            label: "tsconfig paths wins over repository package of same name",
            files: &[
                (
                    "tsconfig.json",
                    r#"{ "compilerOptions": { "paths": { "@scope/pkg": ["./override.ts"] } } }"#,
                ),
                ("override.ts", "export function f(): number { return 1; }\n"),
                ("packages/pkg/package.json", r#"{ "name": "@scope/pkg" }"#),
                (
                    "packages/pkg/src/index.ts",
                    "export function f(): number { return 2; }\n",
                ),
                (
                    "a.ts",
                    "import { f } from '@scope/pkg';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "override.ts",
                target: "f",
            },
        },
    ]);
}

#[test]
fn dependency_only_duplicate_name_and_exports_only_packages_do_not_link() {
    run_cases(&[
        Case {
            label: "package that is only a dependency does not link",
            files: &[
                (
                    "package.json",
                    r#"{ "name": "root", "dependencies": { "@scope/dep": "^1.0.0" } }"#,
                ),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from '@scope/dep';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("other.ts", "f")]),
        },
        Case {
            label: "two packages with one name do not link",
            files: &[
                ("packages/a/package.json", r#"{ "name": "@scope/dup" }"#),
                (
                    "packages/a/src/index.ts",
                    "export function f(): number { return 1; }\n",
                ),
                ("packages/b/package.json", r#"{ "name": "@scope/dup" }"#),
                (
                    "packages/b/src/index.ts",
                    "export function f(): number { return 2; }\n",
                ),
                (
                    "app/a.ts",
                    "import { f } from '@scope/dup';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "app/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[
                ("packages/a/src/index.ts", "f"),
                ("packages/b/src/index.ts", "f"),
            ]),
        },
        Case {
            label: "package with only exports map and no standard entry does not link",
            files: &[
                (
                    "packages/pkg/package.json",
                    r#"{ "name": "@scope/pkg", "exports": { ".": "./custom/entry.ts" } }"#,
                ),
                (
                    "packages/pkg/custom/entry.ts",
                    "export function f(): number { return 1; }\n",
                ),
                OTHER_TS,
                (
                    "apps/web/a.ts",
                    "import { f } from '@scope/pkg';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "apps/web/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[
                ("other.ts", "f"),
                ("packages/pkg/custom/entry.ts", "f"),
            ]),
        },
    ]);
}
