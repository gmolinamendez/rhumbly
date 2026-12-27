use crate::support::{Case, Expected, run_cases};

const UNRELATED_TS: (&str, &str) = (
    "unrelated.ts",
    "export function helper(): number { return 0; }\n",
);
const UNRELATED_JS: (&str, &str) = ("unrelated.js", "export function helper() { return 0; }\n");

#[test]
fn script_plain_calls_stay_candidates_when_unproven() {
    run_cases(&[
        Case {
            label: "js shadowed by parameter",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction caller(helper) { return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "js shadowed by destructured parameter",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction caller({ helper }) { return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "js shadowed by local var",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction caller() { if (true) { var helper = () => 2; } return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "js shadowed by loop variable",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction caller(xs) { for (const helper of xs) { helper(); } }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "js shadowed by catch variable",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction caller() { try {} catch (helper) { helper(); } }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "ts shadowed by import",
            files: &[
                (
                    "a.ts",
                    "import { helper } from './unrelated';\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_TS,
            ],
            call_file: "a.ts",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Imported {
                path: "unrelated.ts",
                target: "helper",
            },
        },
        Case {
            label: "ts shadowed by import alias",
            files: &[
                (
                    "a.ts",
                    "import { other as helper } from './unrelated';\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_TS,
            ],
            call_file: "a.ts",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("unrelated.ts", "helper")]),
        },
        Case {
            label: "js reassigned function",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nhelper = () => 2;\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "js only a method has the name",
            files: &[
                (
                    "a.js",
                    "class S { helper() { return 1; } }\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "S.helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "js two definitions in file",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction outer() { function helper() { return 2; } return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("outer"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("a.js", "helper"),
                ("a.js", "outer.helper"),
                ("unrelated.js", "helper"),
            ]),
        },
        Case {
            label: "js nested function called out of scope",
            files: &[
                (
                    "a.js",
                    "function outer() { function helper() { return 1; } return helper; }\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.js", "outer.helper"), ("unrelated.js", "helper")]),
        },
        Case {
            label: "ts class instantiation stays candidate",
            files: &[
                (
                    "a.ts",
                    "class Foo {}\nfunction caller() { return new Foo(); }\n",
                ),
                ("unrelated.ts", "export class Foo {}\n"),
            ],
            call_file: "a.ts",
            caller: Some("caller"),
            callee: "Foo",
            expected: Expected::Candidates(&[("a.ts", "Foo"), ("unrelated.ts", "Foo")]),
        },
    ]);
}
