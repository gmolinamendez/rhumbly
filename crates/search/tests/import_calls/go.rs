use crate::{
    common::indexed,
    support::{Case, Expected, Link, callees, callers, query_report, run_cases},
};
use rhumbly_core::{Certainty, Language};
use rhumbly_search::calls::CallQuery;

const OTHER_GO: (&str, &str) = ("other/other.go", "package other\nfunc URLParam() {}\n");

#[test]
fn go_imported_functions_alias_version_suffix_subfolder_and_second_gomod_link() {
    run_cases(&[
        Case {
            label: "go function through import with version suffix /v5",
            files: &[
                ("go.mod", "module github.com/go-chi/chi/v5\n"),
                ("chi.go", "package chi\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"github.com/go-chi/chi/v5\"\nfunc Run() { chi.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Imported {
                path: "chi.go",
                target: "URLParam",
            },
        },
        Case {
            label: "go function through alias and subfolder below module root",
            files: &[
                ("go.mod", "module example.com/repo\n"),
                ("pkg/sub/f.go", "package sub\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport s \"example.com/repo/pkg/sub\"\nfunc Run() { s.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Imported {
                path: "pkg/sub/f.go",
                target: "URLParam",
            },
        },
        Case {
            label: "go function through dot-version suffix .v3",
            files: &[
                ("go.mod", "module gopkg.in/yaml.v3\n"),
                ("yaml.go", "package yaml\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"gopkg.in/yaml.v3\"\nfunc Run() { yaml.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Imported {
                path: "yaml.go",
                target: "URLParam",
            },
        },
        Case {
            label: "go function in second go.mod in repository",
            files: &[
                ("go.mod", "module example.com/root\n"),
                ("submod/go.mod", "module example.com/submod\n"),
                ("submod/lib/f.go", "package lib\nfunc URLParam() {}\n"),
                OTHER_GO,
                (
                    "app/main.go",
                    "package app\nimport \"example.com/submod/lib\"\nfunc Run() { lib.URLParam() }\n",
                ),
            ],
            call_file: "app/main.go",
            caller: Some("Run"),
            callee: "URLParam",
            expected: Expected::Imported {
                path: "submod/lib/f.go",
                target: "URLParam",
            },
        },
    ]);
}

#[test]
fn go_imported_receiver_types_param_receiver_literal_and_field_link() {
    let workspace = indexed(&[
        ("go.mod", b"module example.com/repo\n"),
        (
            "cobra/cmd.go",
            concat!(
                "package cobra\n",
                "type Command struct{}\n",
                "func (c *Command) VisitParents() {}\n",
            )
            .as_bytes(),
        ),
        (
            "other/other.go",
            concat!(
                "package other\n",
                "type Command struct{}\n",
                "func (c *Command) VisitParents() {}\n",
            )
            .as_bytes(),
        ),
        (
            "app/main.go",
            concat!(
                "package app\n",
                "import \"example.com/repo/cobra\"\n",
                "type Runner struct { cmd *cobra.Command }\n",
                "func FromParam(cmd *cobra.Command) { cmd.VisitParents() }\n",
                "func FromValueParam(cmd cobra.Command) { cmd.VisitParents() }\n",
                "func FromVar() { var v cobra.Command; v.VisitParents() }\n",
                "func (r *Runner) FromField() { r.cmd.VisitParents() }\n",
                "func FromLit() { c := cobra.Command{}; c.VisitParents() }\n",
                "func FromPtrLit() { c := &cobra.Command{}; c.VisitParents() }\n",
            )
            .as_bytes(),
        ),
    ]);

    let expected = vec![Link {
        path: "cobra/cmd.go".to_owned(),
        target: "Command.VisitParents".to_owned(),
        certainty: Certainty::Inferred.strength(),
        resolution: "receiver_type",
        resolver: "rhumbly.receivertype/2".to_owned(),
    }];

    for caller in [
        "FromParam",
        "FromValueParam",
        "FromVar",
        "FromField",
        "FromLit",
        "FromPtrLit",
    ] {
        let report = query_report(
            workspace.path(),
            caller,
            CallQuery::Callees,
            Some(Language::Go),
        );
        let site = callees(&report.results)
            .iter()
            .find(|c| c.site.path.as_str() == "app/main.go" && c.site.name == "VisitParents")
            .expect("VisitParents call");
        let mut actual: Vec<Link> = site.targets.iter().map(Link::from_target).collect();
        actual.sort();
        assert_eq!(actual, expected, "callees mismatch for {caller}");
    }

    let by_name = query_report(
        workspace.path(),
        "Command.VisitParents",
        CallQuery::Callers { depth: 1 },
        Some(Language::Go),
    );
    let linked: Vec<_> = callers(&by_name.results)
        .iter()
        .flat_map(|g| &g.links)
        .filter(|link| {
            link.site.path.as_str() == "app/main.go"
                && link.target.certainty == Certainty::Inferred
                && link.target.resolution == "receiver_type"
                && link.target.resolver == "rhumbly.receivertype/2"
                && link.target.definition.path.as_str() == "cobra/cmd.go"
        })
        .collect();
    assert_eq!(linked.len(), 6, "all 6 calls must link to cobra/cmd.go");
}
