use crate::support::{Case, Expected, run_cases};

const UNRELATED: (&str, &str) = ("unrelated.php", "<?php\nfunction helper() { return 0; }\n");

#[test]
fn php_plain_calls_link_in_same_file() {
    run_cases(&[
        Case {
            label: "php in namespace and different case",
            files: &[
                (
                    "a.php",
                    "<?php\nnamespace App;\nfunction helper() { return 1; }\nfunction caller() { return HELPER(); }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.php",
            caller: Some("App.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.php",
                target: "App.helper",
            },
        },
        Case {
            label: "php dollar variable does not shadow function",
            files: &[
                (
                    "a.php",
                    "<?php\nfunction helper() { return 1; }\nfunction caller($helper) { return helper(); }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.php",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.php",
                target: "helper",
            },
        },
        Case {
            label: "php method of same name in file does not block function",
            files: &[
                (
                    "a.php",
                    "<?php\nfunction helper() { return 1; }\nclass S {\n    function helper() { return 2; }\n    function caller() { return helper(); }\n}\n",
                ),
                UNRELATED,
            ],
            call_file: "a.php",
            caller: Some("S.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.php",
                target: "helper",
            },
        },
    ]);
}

#[test]
fn php_plain_calls_stay_candidates_when_unproven() {
    run_cases(&[
        Case {
            label: "php other namespace in same file",
            files: &[
                (
                    "a.php",
                    "<?php\nnamespace One {\n    function helper() { return 1; }\n}\nnamespace Two {\n    function caller() { return helper(); }\n}\n",
                ),
                UNRELATED,
            ],
            call_file: "a.php",
            caller: Some("Two.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.php", "One.helper"), ("unrelated.php", "helper")]),
        },
        Case {
            label: "php shadowed by use function",
            files: &[
                (
                    "a.php",
                    "<?php\nnamespace App;\nuse function Other\\helper;\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.php",
            caller: Some("App.caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("unrelated.php", "helper")]),
        },
        Case {
            label: "php function_exists guard not proven",
            files: &[
                (
                    "a.php",
                    "<?php\nif (!function_exists('helper')) {\n    function helper() { return 1; }\n}\nfunction caller() { return helper(); }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.php",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::Candidates(&[("a.php", "helper"), ("unrelated.php", "helper")]),
        },
        Case {
            label: "php class instantiation stays candidate",
            files: &[
                (
                    "a.php",
                    "<?php\nclass Foo {}\nfunction caller() { return new Foo(); }\n",
                ),
                ("unrelated.php", "<?php\nclass Foo {}\n"),
            ],
            call_file: "a.php",
            caller: Some("caller"),
            callee: "Foo",
            expected: Expected::Candidates(&[("a.php", "Foo"), ("unrelated.php", "Foo")]),
        },
    ]);
}
