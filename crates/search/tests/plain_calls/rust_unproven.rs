use crate::support::{Case, Expected, run_cases};

const UNRELATED: (&str, &str) = ("unrelated.rs", "pub fn helper() -> i32 { 0 }\n");

#[test]
fn rust_plain_calls_stay_candidates_when_unproven() {
    run_cases(&[
        Case {
            label: "rust shadowed by parameter",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller(helper: fn() -> i32) -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust shadowed by destructured parameter",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller((helper, _): (fn() -> i32, i32)) -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust shadowed by local",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller() -> i32 { let helper = || 2; helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust shadowed by loop variable",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller(fs: &[fn() -> i32]) { for helper in fs { let _ = helper(); } }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust shadowed by explicit use import",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nmod m { use crate::unrelated::helper; fn caller() -> i32 { helper() } }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("m.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust shadowed by use alias",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nmod m { use crate::unrelated::other as helper; fn caller() -> i32 { helper() } }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("m.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust only a method has the name",
            files: &[
                (
                    "a.rs",
                    "struct S;\nimpl S { fn helper(&self) -> i32 { 1 } }\nfn caller() -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "S.helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust two definitions in file",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nmod inner { fn helper() -> i32 { 2 } fn caller() -> i32 { helper() } }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("inner.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("a.rs", "helper"),
                ("a.rs", "inner.helper"),
                ("unrelated.rs", "helper"),
            ]),
        },
        Case {
            label: "rust nested function called out of scope",
            files: &[
                (
                    "a.rs",
                    "fn outer() { fn helper() -> i32 { 1 } let _ = helper; }\nfn caller() -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "outer.helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust inner module without use super star",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nmod inner { fn caller() -> i32 { helper() } }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("inner.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust block glob hides outer function in block and nested block",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller() -> i32 { use crate::unrelated::*; { helper() } }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust block glob inside use list hides outer function",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller() -> i32 { use crate::{other, unrelated::*}; helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
        Case {
            label: "rust inner mod use super star with other glob inside list",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nmod tests {\n    use super::*;\n    use crate::{unrelated::*};\n    fn caller() -> i32 { helper() }\n}\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("tests.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.rs", "helper"), ("unrelated.rs", "helper")]),
        },
    ]);
}
