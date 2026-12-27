use crate::support::{Case, Expected, run_cases};

const UNRELATED: (&str, &str) = (
    "other/unrelated.go",
    "package other\nfunc helper() int { return 0 }\n",
);

#[test]
fn go_plain_calls_link_in_same_file_and_package() {
    run_cases(&[
        Case {
            label: "go same file",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc caller() int { return helper() }\nfunc helper() int { return 1 }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "pkg/a.go",
                target: "helper",
            },
        },
        Case {
            label: "go other file of same package",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                ("pkg/b.go", "package pkg\nfunc helper() int { return 1 }\n"),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SamePackage {
                path: "pkg/b.go",
                target: "helper",
            },
        },
        Case {
            label: "go internal _test.go calling production code",
            files: &[
                (
                    "pkg/a_test.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                ("pkg/a.go", "package pkg\nfunc helper() int { return 1 }\n"),
                UNRELATED,
            ],
            call_file: "pkg/a_test.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SamePackage {
                path: "pkg/a.go",
                target: "helper",
            },
        },
        Case {
            label: "go same-file def although another build-tagged file defines it too",
            files: &[
                (
                    "pkg/a_linux.go",
                    "//go:build linux\npackage pkg\nfunc helper() int { return 1 }\nfunc caller() int { return helper() }\n",
                ),
                (
                    "pkg/a_darwin.go",
                    "//go:build darwin\npackage pkg\nfunc helper() int { return 2 }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a_linux.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "pkg/a_linux.go",
                target: "helper",
            },
        },
        Case {
            label: "go same-name method in file does not block same-file function",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\ntype S struct{}\nfunc (s S) helper() int { return 2 }\nfunc (s S) caller() int { return helper() }\nfunc helper() int { return 1 }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("S.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "pkg/a.go",
                target: "helper",
            },
        },
        Case {
            label: "go local in another function does not shadow",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc helper() int { return 1 }\nfunc other() { helper := func() int { return 2 }; _ = helper }\nfunc caller() int { return helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "pkg/a.go",
                target: "helper",
            },
        },
    ]);
}
