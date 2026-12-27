use crate::{
    common::indexed,
    support::{Case, Expected, check_case_in, run_cases},
};
use std::fs;

const OTHER_GO: (&str, &str) = ("other/other.go", "package other\nfunc URLParam() {}\n");

#[test]
fn go_stdlib_shadow_dot_test_build_tags_and_nested_gomod_do_not_link() {
    run_cases(&[
        Case {
            label: "http.Request method does not link to repository Request type",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                (
                    "local/req.go",
                    "package local\ntype Request struct{}\nfunc (r *Request) Context() {}\n",
                ),
                (
                    "other/other.go",
                    "package other\ntype Other struct{}\nfunc (o *Other) Context() {}\n",
                ),
                (
                    "app/main.go",
                    "package app\nimport \"net/http\"\nfunc Run(r *http.Request) { r.Context() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "Context",
            expected: Expected::Candidates(&[
                ("local/req.go", "Request.Context"),
                ("other/other.go", "Other.Context"),
            ]),
        },
        Case {
            label: "parameter named like package does not link",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                ("chi/chi.go", "package chi\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"example.com/repo/chi\"\nfunc Run(chi interface{}) { chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("chi/chi.go", "URLParam"),
                ("other/other.go", "URLParam"),
            ]),
        },
        Case {
            label: "local variable named like package does not link",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                ("chi/chi.go", "package chi\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"example.com/repo/chi\"\nfunc Run() { chi := 1; chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("chi/chi.go", "URLParam"),
                ("other/other.go", "URLParam"),
            ]),
        },
        Case {
            label: "package-level variable chi in another file of calling folder does not link",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                ("chi/chi.go", "package chi\nfunc URLParam() {}\n"),
                OTHER_GO,
                ("app/vars.go", "package app\nvar chi = 1\n"),
                (
                    "app/main.go",
                    "package app\nimport \"example.com/repo/chi\"\nfunc Run() { chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("chi/chi.go", "URLParam"),
                ("other/other.go", "URLParam"),
            ]),
        },
        Case {
            label: "dot import leaves file calls unlinked",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                ("chi/chi.go", "package chi\nfunc URLParam() {}\n"),
                ("dot/dot.go", "package dot\nfunc Other() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport (\n . \"example.com/repo/dot\"\n \"example.com/repo/chi\"\n)\nfunc Run() { chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("chi/chi.go", "URLParam"),
                ("other/other.go", "URLParam"),
            ]),
        },
        Case {
            label: "function only in _test.go file does not link",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                ("chi/chi_test.go", "package chi\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"example.com/repo/chi\"\nfunc Run() { chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("chi/chi_test.go", "URLParam"),
                ("other/other.go", "URLParam"),
            ]),
        },
        Case {
            label: "two functions under build tags do not link",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                (
                    "chi/chi_linux.go",
                    "//go:build linux\npackage chi\nfunc URLParam() {}\n",
                ),
                (
                    "chi/chi_darwin.go",
                    "//go:build darwin\npackage chi\nfunc URLParam() {}\n",
                ),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"example.com/repo/chi\"\nfunc Run() { chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("chi/chi_darwin.go", "URLParam"),
                ("chi/chi_linux.go", "URLParam"),
                ("other/other.go", "URLParam"),
            ]),
        },
        Case {
            label: "folder below another go.mod is not reachable from outer module",
            files: &[
                ("go.mod", "module example.com/root\n"),
                ("sub/go.mod", "module example.com/other\n"),
                ("sub/pkg/f.go", "package pkg\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"example.com/root/sub/pkg\"\nfunc Run() { pkg.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Candidates(&[
                ("other/other.go", "URLParam"),
                ("sub/pkg/f.go", "URLParam"),
            ]),
        },
    ]);
}

#[test]
fn go_changed_gomod_does_not_link_and_returns_no_error() {
    let workspace = indexed(&[
        ("go.mod", b"module example.com/repo\n"),
        ("chi/chi.go", b"package chi\nfunc URLParam() {}\n"),
        ("other/other.go", OTHER_GO.1.as_bytes()),
        (
            "app/main.go",
            b"package app\nimport \"example.com/repo/chi\"\nfunc Run() { chi.URLParam() }\n",
        ),
    ]);
    fs::write(
        workspace.path().join("go.mod"),
        "module example.com/repo\n\n",
    )
    .expect("modify go.mod");
    let case = Case {
        label: "stale go.mod",
        files: &[],
        call_file: "app/main.go",
        caller: Some("Run"),
        callee: "URLParam",
        expected: Expected::Candidates(&[
            ("chi/chi.go", "URLParam"),
            ("other/other.go", "URLParam"),
        ]),
    };
    check_case_in(workspace.path(), &case).expect("stale go.mod must not link");
}
