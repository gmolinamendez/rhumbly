use crate::support::{Case, Expected, run_cases};

const UNRELATED: (&str, &str) = (
    "other/unrelated.go",
    "package other\nfunc helper() int { return 0 }\n",
);

#[test]
fn go_plain_calls_stay_candidates_when_unproven() {
    run_cases(&[
        Case {
            label: "go shadowed by parameter",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc helper() int { return 1 }\nfunc caller(helper func() int) int { return helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/a.go", "helper"),
            ]),
        },
        Case {
            label: "go shadowed by short var decl",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc helper() int { return 1 }\nfunc caller() int { helper := func() int { return 2 }; return helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/a.go", "helper"),
            ]),
        },
        Case {
            label: "go shadowed by range variable",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc helper() int { return 1 }\nfunc caller(fs []func() int) { for _, helper := range fs { helper() } }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/a.go", "helper"),
            ]),
        },
        Case {
            label: "go two build-tagged files define name, call in third file",
            files: &[
                (
                    "pkg/caller.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                (
                    "pkg/a_linux.go",
                    "//go:build linux\npackage pkg\nfunc helper() int { return 1 }\n",
                ),
                (
                    "pkg/a_darwin.go",
                    "//go:build darwin\npackage pkg\nfunc helper() int { return 2 }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/caller.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/a_darwin.go", "helper"),
                ("pkg/a_linux.go", "helper"),
            ]),
        },
        Case {
            label: "go external _test package never links across package",
            files: &[
                (
                    "pkg/a_test.go",
                    "package pkg_test\nfunc caller() int { return helper() }\n",
                ),
                ("pkg/a.go", "package pkg\nfunc helper() int { return 1 }\n"),
                UNRELATED,
            ],
            call_file: "pkg/a_test.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/a.go", "helper"),
            ]),
        },
        Case {
            label: "go dot import blocks package link",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nimport . \"other\"\nfunc caller() int { return helper() }\n",
                ),
                ("pkg/b.go", "package pkg\nfunc helper() int { return 1 }\n"),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/b.go", "helper"),
            ]),
        },
        Case {
            label: "go production call never reaches definition only in _test.go",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                (
                    "pkg/a_test.go",
                    "package pkg\nfunc helper() int { return 1 }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/a_test.go", "helper"),
            ]),
        },
        Case {
            label: "go same package name in another directory does not link",
            files: &[
                (
                    "one/a.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                ("two/b.go", "package pkg\nfunc helper() int { return 1 }\n"),
            ],
            call_file: "one/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("two/b.go", "helper")]),
        },
        Case {
            label: "go package var in sibling file prevents package link to func",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                (
                    "pkg/b_linux.go",
                    "//go:build linux\npackage pkg\nvar helper = func() int { return 2 }\n",
                ),
                (
                    "pkg/c_windows.go",
                    "//go:build windows\npackage pkg\nfunc helper() int { return 1 }\n",
                ),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/c_windows.go", "helper"),
            ]),
        },
        Case {
            label: "go package type in sibling file prevents package link to func",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                ("pkg/b.go", "package pkg\ntype helper int\n"),
                ("pkg/c.go", "package pkg\nfunc helper() int { return 1 }\n"),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/c.go", "helper"),
            ]),
        },
        Case {
            label: "go package const in sibling file prevents package link to func",
            files: &[
                (
                    "pkg/a.go",
                    "package pkg\nfunc caller() int { return helper() }\n",
                ),
                ("pkg/b.go", "package pkg\nconst helper = 1\n"),
                ("pkg/c.go", "package pkg\nfunc helper() int { return 1 }\n"),
                UNRELATED,
            ],
            call_file: "pkg/a.go",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("other/unrelated.go", "helper"),
                ("pkg/c.go", "helper"),
            ]),
        },
    ]);
}
