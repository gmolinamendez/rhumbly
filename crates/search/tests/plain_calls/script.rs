use crate::support::{Case, Expected, run_cases};

const UNRELATED_TS: (&str, &str) = (
    "unrelated.ts",
    "export function helper(): number { return 0; }\n",
);
const UNRELATED_JS: (&str, &str) = ("unrelated.js", "export function helper() { return 0; }\n");

#[test]
fn script_plain_calls_link_in_same_file() {
    run_cases(&[
        Case {
            label: "ts exported async function called before def",
            files: &[
                (
                    "a.ts",
                    "export async function caller() { return helper(); }\nexport async function helper() { return 1; }\n",
                ),
                UNRELATED_TS,
            ],
            call_file: "a.ts",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.ts",
                target: "helper",
            },
        },
        Case {
            label: "ts overloaded function links to implementation",
            files: &[
                (
                    "a.ts",
                    "function helper(x: number): number;\nfunction helper(x: string): string;\nfunction helper(x: number | string) { return x; }\nfunction caller() { return helper(1); }\n",
                ),
                UNRELATED_TS,
            ],
            call_file: "a.ts",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.ts",
                target: "helper",
            },
        },
        Case {
            label: "ts top-level const arrow function",
            files: &[
                (
                    "a.ts",
                    "const helper = () => 1;\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_TS,
            ],
            call_file: "a.ts",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.ts",
                target: "helper",
            },
        },
        Case {
            label: "js call from top-level statement",
            files: &[
                ("a.js", "function helper() { return 1; }\nhelper();\n"),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: None,
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.js",
                target: "helper",
            },
        },
        Case {
            label: "ts call from method with same-name method in file",
            files: &[
                (
                    "a.ts",
                    "function helper() { return 1; }\nclass S {\n  helper() { return 2; }\n  caller() { return helper(); }\n}\n",
                ),
                UNRELATED_TS,
            ],
            call_file: "a.ts",
            caller: Some("S.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.ts",
                target: "helper",
            },
        },
        Case {
            label: "js nested function called in its own scope",
            files: &[
                (
                    "a.js",
                    "function caller() {\n  function helper() { return 1; }\n  return helper();\n}\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.js",
                target: "caller.helper",
            },
        },
        Case {
            label: "js local in another function does not shadow",
            files: &[
                (
                    "a.js",
                    "function helper() { return 1; }\nfunction other() { const helper = () => 2; return helper; }\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED_JS,
            ],
            call_file: "a.js",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.js",
                target: "helper",
            },
        },
    ]);
}
