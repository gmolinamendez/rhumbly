use crate::support::{Case, Expected, run_cases};

const OTHER_PY: (&str, &str) = ("other.py", "def f():\n    return 0\n");

#[test]
fn python_relative_absolute_init_and_submodule_imports() {
    run_cases(&[
        Case {
            label: "python relative import from sibling module",
            files: &[
                ("pkg/__init__.py", ""),
                ("pkg/x.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "pkg/a.py",
                    "from .x import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "pkg/a.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "pkg/x.py",
                target: "f",
            },
        },
        Case {
            label: "python __init__.py re-export links to real definition",
            files: &[
                ("pkg/__init__.py", "from .impl import f\n"),
                ("pkg/impl.py", "def f():\n    return 1\n"),
                OTHER_PY,
                ("a.py", "from pkg import f\n\ndef run():\n    return f()\n"),
            ],
            call_file: "a.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "pkg/impl.py",
                target: "f",
            },
        },
        Case {
            label: "python absolute import from repo root",
            files: &[
                ("lib/x.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "a.py",
                    "from lib.x import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "a.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "lib/x.py",
                target: "f",
            },
        },
        Case {
            label: "python absolute import from src/",
            files: &[
                ("src/lib/x.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "tests/a.py",
                    "from lib.x import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "tests/a.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "src/lib/x.py",
                target: "f",
            },
        },
        Case {
            label: "python submodule imported as namespace links sub.f()",
            files: &[
                ("pkg/__init__.py", ""),
                ("pkg/sub.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "pkg/a.py",
                    "from . import sub\n\ndef run():\n    return sub.f()\n",
                ),
            ],
            call_file: "pkg/a.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "pkg/sub.py",
                target: "f",
            },
        },
        Case {
            label: "python dotted import a.b links a.b.f()",
            files: &[
                ("a/__init__.py", ""),
                ("a/b.py", "def f():\n    return 1\n"),
                OTHER_PY,
                ("main.py", "import a.b\n\ndef run():\n    return a.b.f()\n"),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "a/b.py",
                target: "f",
            },
        },
        Case {
            label: "python absolute import from topmost folder without __init__.py",
            files: &[
                ("svc/pkg/__init__.py", ""),
                ("svc/pkg/util.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "svc/pkg/caller.py",
                    "from pkg.util import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "svc/pkg/caller.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "svc/pkg/util.py",
                target: "f",
            },
        },
        Case {
            label: "python __init__.py re-exporting sibling submodule via from . import sub",
            files: &[
                ("pkg/__init__.py", "from . import sub\n"),
                ("pkg/sub.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "main.py",
                    "from pkg import sub\n\ndef run():\n    return sub.f()\n",
                ),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Imported {
                path: "pkg/sub.py",
                target: "f",
            },
        },
    ]);
}

#[test]
fn python_non_linking_cases_keep_name_matches() {
    run_cases(&[
        Case {
            label: "python ambiguous across root and src/ does not link",
            files: &[
                ("lib/x.py", "def f():\n    return 1\n"),
                ("src/lib/x.py", "def f():\n    return 2\n"),
                (
                    "main.py",
                    "from lib.x import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("lib/x.py", "f"), ("src/lib/x.py", "f")]),
        },
        Case {
            label: "python submodule called as function does not link",
            files: &[
                ("pkg/__init__.py", ""),
                ("pkg/sub.py", "def other():\n    return 1\n"),
                ("unrelated.py", "def sub():\n    return 0\n"),
                (
                    "pkg/a.py",
                    "from . import sub\n\ndef run():\n    return sub()\n",
                ),
            ],
            call_file: "pkg/a.py",
            caller: Some("run"),
            callee: "sub",
            expected: Expected::Candidates(&[("unrelated.py", "sub")]),
        },
        Case {
            label: "python try/except import in caller does not link",
            files: &[
                ("a.py", "def f():\n    return 1\n"),
                ("b.py", "def f():\n    return 2\n"),
                (
                    "main.py",
                    "try:\n    from a import f\nexcept ImportError:\n    from b import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("a.py", "f"), ("b.py", "f")]),
        },
        Case {
            label: "python try/except import in re-exporting module does not link",
            files: &[
                ("a.py", "def f():\n    return 1\n"),
                ("b.py", "def f():\n    return 2\n"),
                (
                    "mid.py",
                    "try:\n    from a import f\nexcept ImportError:\n    from b import f\n",
                ),
                (
                    "main.py",
                    "from mid import f\n\ndef run():\n    return f()\n",
                ),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("a.py", "f"), ("b.py", "f")]),
        },
        Case {
            label: "python class of that name does not link",
            files: &[
                ("x.py", "class f:\n    pass\n"),
                OTHER_PY,
                ("main.py", "from x import f\n\ndef run():\n    return f()\n"),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("x.py", "f"), ("other.py", "f")]),
        },
        Case {
            label: "python local shadowing does not link",
            files: &[
                ("x.py", "def f():\n    return 1\n"),
                OTHER_PY,
                (
                    "main.py",
                    "from x import f\n\ndef run(f):\n    return f()\n",
                ),
            ],
            call_file: "main.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("x.py", "f"), ("other.py", "f")]),
        },
    ]);
}
