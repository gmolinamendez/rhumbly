use crate::{
    common::indexed,
    support::{Case, Expected, Link, callees, callers, query_report, run_cases},
};
use rhumbly_core::{Certainty, Language};
use rhumbly_search::calls::CallQuery;

const OTHER_PY: (&str, &str) = ("other.py", "def f(x):\n    return 0\n");

#[test]
fn python_overloaded_function_links_only_to_implementation() {
    let overloads = concat!(
        "from typing import overload\n",
        "import typing\n",
        "import typing as t\n",
        "import typing_extensions\n",
        "\n",
        "@overload\n",
        "def f(x: int) -> int: ...\n",
        "@typing.overload\n",
        "def f(x: str) -> str: ...\n",
        "@t.overload\n",
        "def f(x: bytes) -> bytes: ...\n",
        "@typing_extensions.overload\n",
        "def f(x: float) -> float: ...\n",
        "def f(x):\n",
        "    return x\n",
    );
    let workspace = indexed(&[
        ("x.py", overloads.as_bytes()),
        ("other.py", OTHER_PY.1.as_bytes()),
        (
            "caller.py",
            b"from x import f\n\ndef run():\n    return f(1)\n",
        ),
    ]);

    let report = query_report(
        workspace.path(),
        "run",
        CallQuery::Callees,
        Some(Language::Python),
    );
    let sites: Vec<_> = callees(&report.results)
        .iter()
        .filter(|call| call.site.path.as_str() == "caller.py" && call.site.name == "f")
        .collect();
    assert_eq!(sites.len(), 1);
    let actual: Vec<Link> = sites[0].targets.iter().map(Link::from_target).collect();
    assert_eq!(sites[0].targets.len(), 1, "targets: {actual:?}");
    let target = &sites[0].targets[0];
    assert_eq!(target.definition.path.as_str(), "x.py");
    assert_eq!(
        target.definition.line, 14,
        "must link to implementation line"
    );
    assert_eq!(target.certainty, Certainty::Inferred);
    assert_eq!(target.resolution, "imported");
    assert_eq!(target.resolver, "rhumbly.import/1");

    let caller_report = query_report(
        workspace.path(),
        "f",
        CallQuery::Callers { depth: 1 },
        Some(Language::Python),
    );
    let links: Vec<_> = callers(&caller_report.results)
        .iter()
        .flat_map(|group| &group.links)
        .filter(|link| link.site.path.as_str() == "caller.py")
        .collect();
    let caller_links: Vec<Link> = links
        .iter()
        .map(|link| Link::from_target(&link.target))
        .collect();
    assert_eq!(links.len(), 1, "callers links: {caller_links:?}");
    assert_eq!(links[0].target.definition.path.as_str(), "x.py");
    assert_eq!(links[0].target.definition.line, 14);
    assert_eq!(links[0].target.certainty, Certainty::Inferred);
    assert_eq!(links[0].target.resolution, "imported");
}

#[test]
fn python_conditional_duplicate_and_same_file_overloads_do_not_link() {
    run_cases(&[
        Case {
            label: "python if/else def f does not link through import",
            files: &[
                (
                    "x.py",
                    "if flag:\n    def f(x):\n        return 1\nelse:\n    def f(x):\n        return 2\n",
                ),
                OTHER_PY,
                (
                    "caller.py",
                    "from x import f\n\ndef run():\n    return f(1)\n",
                ),
            ],
            call_file: "caller.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[("other.py", "f"), ("x.py", "f"), ("x.py", "f")]),
        },
        Case {
            label: "python same-file plain call to overloaded function stays name_match",
            files: &[
                (
                    "x.py",
                    concat!(
                        "from typing import overload\n",
                        "@overload\n",
                        "def f(x: int) -> int: ...\n",
                        "@overload\n",
                        "def f(x: str) -> str: ...\n",
                        "def f(x):\n",
                        "    return x\n",
                        "def run():\n",
                        "    return f(1)\n",
                    ),
                ),
                OTHER_PY,
            ],
            call_file: "x.py",
            caller: Some("run"),
            callee: "f",
            expected: Expected::Candidates(&[
                ("other.py", "f"),
                ("x.py", "f"),
                ("x.py", "f"),
                ("x.py", "f"),
            ]),
        },
    ]);
}

#[test]
fn typescript_overload_signatures_link_both_inline_and_export_clause() {
    let other = ("other.ts", "export function f(x: any) { return 0; }\n");
    run_cases(&[Case {
        label: "ts export clause after overload signatures links",
        files: &[
            (
                "x.ts",
                concat!(
                    "function f(x: number): number;\n",
                    "function f(x: string): string;\n",
                    "function f(x: number | string) { return x; }\n",
                    "export { f };\n",
                ),
            ),
            other,
            (
                "a.ts",
                "import { f } from './x';\nexport function run() { return f(1); }\n",
            ),
        ],
        call_file: "a.ts",
        caller: Some("run"),
        callee: "f",
        expected: Expected::Imported {
            path: "x.ts",
            target: "f",
        },
    }]);

    let workspace = indexed(&[
        (
            "x.ts",
            b"export function f() { return 1; }\nexport function f() { return 2; }\n",
        ),
        ("other.ts", other.1.as_bytes()),
        (
            "a.ts",
            b"import { f } from './x';\nexport function run() { return f(); }\n",
        ),
    ]);
    let report = query_report(
        workspace.path(),
        "run",
        CallQuery::Callees,
        Some(Language::TypeScript),
    );
    let call = callees(&report.results)
        .iter()
        .find(|call| call.site.path.as_str() == "a.ts" && call.site.name == "f")
        .expect("call site");
    let actual: Vec<Link> = call.targets.iter().map(Link::from_target).collect();
    assert!(
        actual.iter().all(|link| link.resolution == "name_match"),
        "duplicate ts export rows must not link: {actual:?}"
    );
}
