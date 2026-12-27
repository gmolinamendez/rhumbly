use crate::{
    common::indexed,
    support::{Case, Expected, check_case_in, run_cases},
};
use std::fs;

const OTHER_TS: (&str, &str) = ("other.ts", "export function f(): number { return 0; }\n");
const OTHER_JS: (&str, &str) = ("other.js", "export function f() { return 0; }\n");

#[test]
fn tsconfig_paths_baseurl_extends_priority_and_jsonc_link() {
    run_cases(&[
        Case {
            label: "tsconfig @/x with baseUrl links",
            files: &[
                (
                    "tsconfig.json",
                    r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] } } }"#,
                ),
                ("src/x.ts", "export function f(): number { return 1; }\n"),
                OTHER_TS,
                (
                    "app/a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "app/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "src/x.ts",
                target: "f",
            },
        },
        Case {
            label: "tsconfig @/x without baseUrl links relative to tsconfig dir",
            files: &[
                (
                    "tsconfig.json",
                    r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#,
                ),
                ("src/x.ts", "export function f(): number { return 1; }\n"),
                OTHER_TS,
                (
                    "app/a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "app/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "src/x.ts",
                target: "f",
            },
        },
        Case {
            label: "tsconfig paths inherited from extended config resolve relative to parent",
            files: &[
                (
                    "configs/base.json",
                    r#"{ "compilerOptions": { "paths": { "@/*": ["../src/*"] } } }"#,
                ),
                (
                    "app/tsconfig.json",
                    r#"{ "extends": "../configs/base.json" }"#,
                ),
                ("src/x.ts", "export function f(): number { return 1; }\n"),
                OTHER_TS,
                (
                    "app/a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "app/a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "src/x.ts",
                target: "f",
            },
        },
        Case {
            label: "exact pattern beats star pattern and longest prefix wins",
            files: &[
                (
                    "tsconfig.json",
                    r#"{
                        // Line comment
                        "compilerOptions": {
                            "paths": {
                                "@/*": ["./fallback/*"],
                                "@/lib/*": ["./longer/*"],
                                "@/lib/x": ["./exact.ts",],
                            },
                        },
                    }"#,
                ),
                ("fallback/lib/x.ts", "export function f() { return 1; }\n"),
                ("longer/x.ts", "export function f() { return 2; }\n"),
                ("exact.ts", "export function f() { return 3; }\n"),
                (
                    "a.ts",
                    "import { f } from '@/lib/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "exact.ts",
                target: "f",
            },
        },
        Case {
            label: "star longest prefix and first existing candidate in list win with jsonc",
            files: &[
                (
                    "tsconfig.json",
                    r#"{
                        /* block comment with // and "quotes" */
                        "compilerOptions": {
                            "paths": {
                                "@/*": ["./short/*"],
                                "@/lib/*": ["./missing/*", "./first/*", "./second/*",],
                            },
                        },
                    }"#,
                ),
                ("short/lib/x.ts", "export function f() { return 1; }\n"),
                ("first/x.ts", "export function f() { return 2; }\n"),
                ("second/x.ts", "export function f() { return 3; }\n"),
                (
                    "a.ts",
                    "import { f } from '@/lib/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "first/x.ts",
                target: "f",
            },
        },
        Case {
            label: "jsconfig.json resolves javascript alias imports",
            files: &[
                (
                    "jsconfig.json",
                    r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#,
                ),
                ("src/x.js", "export function f() { return 1; }\n"),
                OTHER_JS,
                (
                    "a.js",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.js",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "src/x.js",
                target: "f",
            },
        },
    ]);
}

#[test]
fn tsconfig_invalid_outside_cyclic_package_extends_stay_unlinked_without_error() {
    run_cases(&[
        Case {
            label: "alias target outside repository does not link",
            files: &[
                (
                    "tsconfig.json",
                    r#"{ "compilerOptions": { "paths": { "@/*": ["../outside/*"] } } }"#,
                ),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("other.ts", "f")]),
        },
        Case {
            label: "extends of a package is not followed",
            files: &[
                ("packages/cfg/package.json", r#"{ "name": "@scope/cfg" }"#),
                (
                    "packages/cfg/tsconfig.json",
                    r#"{ "compilerOptions": { "paths": { "@/*": ["../../src/*"] } } }"#,
                ),
                (
                    "tsconfig.json",
                    r#"{ "extends": "@scope/cfg/tsconfig.json" }"#,
                ),
                ("src/x.ts", "export function f() { return 1; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("other.ts", "f"), ("src/x.ts", "f")]),
        },
        Case {
            label: "cyclic extends does not link",
            files: &[
                ("tsconfig.json", r#"{ "extends": "./base.json" }"#),
                ("base.json", r#"{ "extends": "./tsconfig.json" }"#),
                ("src/x.ts", "export function f() { return 1; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("other.ts", "f"), ("src/x.ts", "f")]),
        },
        Case {
            label: "invalid json tsconfig does not link",
            files: &[
                ("tsconfig.json", r#"{ "compilerOptions": { bad "#),
                ("src/x.ts", "export function f() { return 1; }\n"),
                OTHER_TS,
                (
                    "a.ts",
                    "import { f } from '@/x';\nexport function run() { return f(); }\n",
                ),
            ],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("other.ts", "f"), ("src/x.ts", "f")]),
        },
    ]);
}

#[test]
fn tsconfig_changed_oversized_and_symlink_do_not_link_and_return_no_error() {
    let valid_tsconfig = r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#;
    let base_files: &[(&str, &[u8])] = &[
        ("tsconfig.json", valid_tsconfig.as_bytes()),
        ("src/x.ts", b"export function f() { return 1; }\n"),
        ("other.ts", OTHER_TS.1.as_bytes()),
        (
            "a.ts",
            b"import { f } from '@/x';\nexport function run() { return f(); }\n",
        ),
    ];
    let unlinked_case = Case {
        label: "unlinked tsconfig case",
        files: &[],
        call_file: "a.ts",
        caller: Some("run"),
        callee: "f",
        expected: Expected::Candidates(&[("other.ts", "f"), ("src/x.ts", "f")]),
    };

    // Changed after index.
    let changed = indexed(base_files);
    fs::write(
        changed.path().join("tsconfig.json"),
        format!("{valid_tsconfig}\n"),
    )
    .expect("modify tsconfig");
    check_case_in(changed.path(), &unlinked_case).expect("changed tsconfig must not link");

    // 2 MiB tsconfig exceeds 1 MiB limit.
    let huge = format!("{valid_tsconfig}{}", " ".repeat(2 * 1024 * 1024));
    let mut oversized_files = base_files.to_vec();
    oversized_files[0] = ("tsconfig.json", huge.as_bytes());
    let oversized = indexed(&oversized_files);
    check_case_in(oversized.path(), &unlinked_case).expect("2 MiB tsconfig must not link");

    // Symlink replacing tsconfig after index.
    #[cfg(unix)]
    {
        let symlinked = indexed(base_files);
        let outside = tempfile::tempdir().expect("outside dir");
        let target = outside.path().join("real.json");
        fs::write(&target, valid_tsconfig).expect("write outside tsconfig");
        let cfg = symlinked.path().join("tsconfig.json");
        fs::remove_file(&cfg).expect("remove tsconfig");
        std::os::unix::fs::symlink(&target, &cfg).expect("symlink tsconfig");
        check_case_in(symlinked.path(), &unlinked_case).expect("symlink tsconfig must not link");
    }
}
