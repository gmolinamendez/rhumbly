use crate::support::{Case, Expected, run_cases};

#[test]
fn csharp_plain_calls_stay_unchanged() {
    run_cases(&[
        Case {
            label: "csharp member call keeps own_type resolver",
            files: &[
                (
                    "A.cs",
                    "class S {\n    int Helper() => 1;\n    int Caller() => Helper();\n}\n",
                ),
                ("Unrelated.cs", "class Other { int Helper() => 0; }\n"),
            ],
            call_file: "A.cs",
            caller: Some("S.Caller"),
            callee: "Helper",
            expected: Expected::OwnType {
                path: "A.cs",
                target: "S.Helper",
            },
        },
        Case {
            label: "csharp local function keeps own_type resolver",
            files: &[
                (
                    "A.cs",
                    "class S {\n    int Caller() {\n        int Helper() => 1;\n        return Helper();\n    }\n}\n",
                ),
                ("Unrelated.cs", "class Other { int Helper() => 0; }\n"),
            ],
            call_file: "A.cs",
            caller: Some("S.Caller"),
            callee: "Helper",
            expected: Expected::OwnType {
                path: "A.cs",
                target: "S.Caller.Helper",
            },
        },
    ]);
}
