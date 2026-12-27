use super::{assert_rows, extract};
use rhumbly_core::Language;

#[test]
fn go_import_rows_handle_alias_version_suffix_blank_and_dot() {
    let source = concat!(
        "package app\n",
        "import (\n",
        "    \"github.com/go-chi/chi/v5\"\n",
        "    \"gopkg.in/yaml.v3\"\n",
        "    alias \"example.com/repo/pkg\"\n",
        "    _ \"example.com/side\"\n",
        "    . \"example.com/dot\"\n",
        ")\n",
    );
    assert_rows(
        Language::Go,
        source,
        &[
            (Some("chi"), None, "*", Some("github.com/go-chi/chi/v5")),
            (Some("yaml"), None, "*", Some("gopkg.in/yaml.v3")),
            (Some("alias"), None, "*", Some("example.com/repo/pkg")),
        ],
        false,
    );
}

#[test]
fn go_calls_and_qualified_receivers_record_import_ordinal_and_receiver_type() {
    let source = concat!(
        "package app\n",
        "import (\n",
        "    \"github.com/go-chi/chi/v5\"\n",
        "    \"example.com/repo/cobra\"\n",
        ")\n",
        "type Svc struct { cmd *cobra.Command }\n",
        "func run(cmd *cobra.Command) {\n",
        "    chi.URLParam()\n",
        "    cmd.VisitParents()\n",
        "    var v cobra.Command\n",
        "    v.FromVar()\n",
        "    lit := cobra.Command{}\n",
        "    lit.FromLit()\n",
        "    ptr := &cobra.Command{}\n",
        "    ptr.FromPtr()\n",
        "}\n",
        "func (s *Svc) exec() {\n",
        "    s.cmd.FromField()\n",
        "}\n",
    );
    let extraction = extract(Language::Go, source);
    let find = |name: &str| {
        extraction
            .references
            .iter()
            .find(|r| r.name == name)
            .expect("expected reference")
    };

    let url_param = find("URLParam");
    assert_eq!(url_param.import_ordinal, Some(0));
    assert_eq!(url_param.receiver_type, None);

    for method in ["VisitParents", "FromVar", "FromLit", "FromPtr", "FromField"] {
        let r = find(method);
        assert_eq!(r.import_ordinal, Some(1), "{method} import_ordinal");
        assert_eq!(
            r.receiver_type.as_deref(),
            Some("Command"),
            "{method} receiver_type"
        );
    }
}

#[test]
fn go_dot_import_shadow_and_duplicate_local_leave_import_ordinal_and_qualified_hint_none() {
    let dot_source = concat!(
        "package app\n",
        "import (\n",
        "    . \"example.com/dot\"\n",
        "    \"example.com/repo/chi\"\n",
        "    \"net/http\"\n",
        ")\n",
        "func run(r *http.Request) {\n",
        "    chi.URLParam()\n",
        "    r.Context()\n",
        "}\n",
    );
    let dot = extract(Language::Go, dot_source);
    for r in &dot.references {
        assert_eq!(r.import_ordinal, None, "dot import ref {}", r.name);
        assert_eq!(r.receiver_type, None, "dot import receiver_type {}", r.name);
    }

    let dup_source = concat!(
        "package app\n",
        "import (\n",
        "    \"example.com/a/chi\"\n",
        "    \"example.com/b/chi\"\n",
        ")\n",
        "func run() { chi.URLParam() }\n",
    );
    let dup = extract(Language::Go, dup_source);
    assert_eq!(dup.references[0].import_ordinal, None);

    let shadow_source = concat!(
        "package app\n",
        "import \"example.com/repo/chi\"\n",
        "func run(chi int) { chi.URLParam() }\n",
    );
    let shadow = extract(Language::Go, shadow_source);
    assert_eq!(shadow.references[0].import_ordinal, None);
}
