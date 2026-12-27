use crate::support::{Case, Expected, run_cases};

const UNRELATED: (&str, &str) = ("unrelated.py", "def helper():\n    return 0\n");

#[test]
fn python_plain_calls_link_in_same_file() {
    run_cases(&[
        Case {
            label: "python def before call",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef caller():\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.py",
                target: "helper",
            },
        },
        Case {
            label: "python def after call",
            files: &[
                (
                    "a.py",
                    "def caller():\n    return helper()\n\ndef helper():\n    return 1\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.py",
                target: "helper",
            },
        },
        Case {
            label: "python call from method with same-name method in class",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\nclass S:\n    def helper(self):\n        return 2\n    def caller(self):\n        return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("S.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.py",
                target: "helper",
            },
        },
        Case {
            label: "python call from top-level statement",
            files: &[
                ("a.py", "def helper():\n    return 1\n\nhelper()\n"),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: None,
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.py",
                target: "helper",
            },
        },
        Case {
            label: "python nested function called in its own scope",
            files: &[
                (
                    "a.py",
                    "def caller():\n    def helper():\n        return 1\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.py",
                target: "caller.helper",
            },
        },
        Case {
            label: "python local in another function does not shadow",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef other():\n    helper = lambda: 2\n    return helper\n\ndef caller():\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.py",
                target: "helper",
            },
        },
    ]);
}

#[test]
fn python_plain_calls_stay_candidates_when_unproven() {
    run_cases(&[
        Case {
            label: "python shadowed by parameter",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef caller(helper):\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python shadowed by local assignment",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef caller():\n    helper = lambda: 2\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python shadowed by loop variable",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef caller(xs):\n    for helper in xs:\n        helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python shadowed by except variable",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef caller():\n    try:\n        pass\n    except Exception as helper:\n        helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python shadowed by import alias",
            files: &[
                (
                    "a.py",
                    "from unrelated import other as helper\n\ndef caller():\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("unrelated.py", "helper")]),
        },
        Case {
            label: "python class-body method called plainly from method",
            files: &[
                (
                    "a.py",
                    "class S:\n    def helper(self):\n        return 1\n    def caller(self):\n        return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("S.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "S.helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python global rebinding makes outer unsafe",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef mutate():\n    global helper\n    helper = lambda: 2\n\ndef caller():\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python conditional definitions",
            files: &[
                (
                    "a.py",
                    "if True:\n    def helper():\n        return 1\nelse:\n    def helper():\n        return 2\n\ndef caller():\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[
                ("a.py", "helper"),
                ("a.py", "helper"),
                ("unrelated.py", "helper"),
            ]),
        },
        Case {
            label: "python star import after definition",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\nfrom unrelated import *\n\ndef caller():\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
        Case {
            label: "python class instantiation stays candidate",
            files: &[
                (
                    "a.py",
                    "class Foo:\n    pass\n\ndef caller():\n    return Foo()\n",
                ),
                ("unrelated.py", "class Foo:\n    pass\n"),
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "Foo",
            expected: Expected::Candidates(&[("a.py", "Foo"), ("unrelated.py", "Foo")]),
        },
        Case {
            label: "python type alias statement binds name",
            files: &[
                (
                    "a.py",
                    "def helper():\n    return 1\n\ndef caller():\n    type helper = int\n    return helper()\n",
                ),
                UNRELATED,
            ],
            call_file: "a.py",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.py", "helper"), ("unrelated.py", "helper")]),
        },
    ]);
}
