use super::*;

#[test]
fn callees_reports_unresolved_sites_without_inventing_definitions() {
    let repo = indexed_repo();

    let result = report(repo.path(), &["callees", "entry", "--format", "json"]);
    assert_eq!(hits(&result).len(), 3);
    let missing = hits(&result)
        .iter()
        .find(|hit| hit["site"]["name"] == "missing")
        .expect("unresolved call site");
    assert_eq!(missing["definition"]["qualified_name"], "entry");
    assert_eq!(missing["unresolved"], true);
    assert_eq!(missing["certainty"], "unresolved");
    assert_eq!(missing["site"]["provenance"]["certainty"], "explicit");
    assert_eq!(missing["targets"], serde_json::json!([]));
    assert_eq!(missing["total"]["count"], 0);
}

#[test]
fn callees_keeps_each_same_named_definition_as_a_candidate() {
    let repo = indexed_repo();

    let result = report(
        repo.path(),
        &["callees", "factory", "--format", "json", "--all-candidates"],
    );
    assert_eq!(hits(&result).len(), 1);
    let call = &hits(&result)[0];
    assert_eq!(call["unresolved"], false);
    assert_eq!(call["total"]["count"], 2);
    let targets = call["targets"].as_array().expect("call targets");
    let mut names: Vec<_> = targets
        .iter()
        .map(|target| {
            assert_candidate(target);
            target["definition"]["qualified_name"]
                .as_str()
                .expect("target qualified name")
        })
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Bar.make", "Foo.make"]);
}

#[test]
fn self_like_calls_narrow_to_the_own_type() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("methods.rs"),
        "struct Alpha; impl Alpha { fn ping(&self) {} }\n\
         struct Zulu; impl Zulu { fn ping(&self) {} fn entry(&self) { self.ping(); } }\n",
    )
    .expect("write calls and definitions");
    rhumbly(repo.path(), &["index"]).assert().success();

    let result = report(repo.path(), &["callees", "Zulu.entry", "--format", "json"]);
    assert_eq!(hits(&result).len(), 1);
    let site = &hits(&result)[0];
    assert_eq!(site["site"]["receiver"], "self_like");
    assert!(site["site"]["receiver_type"].is_null());
    assert_eq!(site["total"]["count"], 2);
    let targets = site["targets"].as_array().expect("candidate definitions");
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0]["definition"]["qualified_name"], "Zulu.ping");
    assert_eq!(targets[0]["certainty"], "inferred");
    assert_eq!(targets[0]["resolution"], "own_type");
    assert_eq!(targets[0]["resolver"], "rhumbly.owntype/1");
}

#[test]
fn callees_reports_the_total_when_only_twenty_candidates_fit_the_target_cap() {
    use std::fmt::Write as _;

    let repo = tempdir().expect("create workspace");
    let mut source = String::from("fn entry() { ping(); }\n");
    for suffix in 1..=21 {
        writeln!(
            source,
            "struct Service{suffix}; impl Service{suffix} {{ fn ping() {{}} }}"
        )
        .expect("append a definition");
    }
    fs::write(repo.path().join("services.rs"), source).expect("write fixture");
    rhumbly(repo.path(), &["index"]).assert().success();

    let result = report(
        repo.path(),
        &[
            "callees",
            "entry",
            "--budget",
            "1048576",
            "--format",
            "json",
            "--all-candidates",
        ],
    );
    assert_eq!(hits(&result).len(), 1);
    let site = &hits(&result)[0];
    assert_eq!(site["targets"].as_array().expect("candidates").len(), 20);
    assert_eq!(
        site["total"],
        serde_json::json!({"count": 21, "at_least": false})
    );
    assert_eq!(result["truncation"]["truncated"], true);
    assert_eq!(result["truncation"]["reason"], "target_cap");

    let bounded = report(
        repo.path(),
        &["callees", "entry", "--format", "json", "--all-candidates"],
    );
    let sites = hits(&bounded);
    assert_eq!(sites.len(), 1);
    let shown = sites[0]["targets"]
        .as_array()
        .expect("budgeted targets")
        .len();
    assert!((1..20).contains(&shown));
    assert_eq!(sites[0]["total"], site["total"]);
    assert_eq!(bounded["truncation"]["reason"], "budget");
}

#[test]
fn a_called_field_is_not_reported_as_missing_from_the_index() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("d.cs"),
        "class D { public System.Action Cb; void M() { Cb(); } }\n",
    )
    .expect("write a delegate field");
    rhumbly(repo.path(), &["index"]).assert().success();

    rhumbly(repo.path(), &["symbol", "Cb"])
        .assert()
        .success()
        .stdout(predicate::str::contains("field D.Cb"));
    rhumbly(repo.path(), &["callees", "D.M"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "no callable target found in the index (1 call): Cb\n",
        ));
}
