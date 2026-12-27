use super::*;

#[test]
fn impact_surfaces_verified_scip_edges_and_drops_stale_edges_on_reindex() {
    let dir = tempdir().expect("tempdir");
    let repo = dir.path();
    if !git(repo, &["init", "--quiet"]) {
        return;
    }
    let target_src = "pub fn target_fn() {}\n";
    let caller_src = "pub fn caller_fn() { crate::target_fn(); }\n";
    fs::write(repo.join("target.rs"), target_src).expect("write target");
    fs::write(repo.join("caller.rs"), caller_src).expect("write caller");
    git(repo, &["add", "target.rs", "caller.rs"]);
    git(repo, &["commit", "--quiet", "-m", "initial"]);

    // Modify target_fn, re-index and import SCIP for the updated workspace.
    let updated_target = "pub fn target_fn() { let _ = 1; }\n";
    fs::write(repo.join("target.rs"), updated_target).expect("update target");

    let target_sym = "rust-analyzer cargo pkg 1.0 target_fn().";
    let caller_sym = "rust-analyzer cargo pkg 1.0 caller_fn().";
    let doc_target = scip_doc(
        "target.rs",
        &[occ(&[0, 7, 16], Some(&[0, 0, 33]), target_sym, 1)],
    );
    let call_col = u32::try_from(caller_src.find("target_fn").expect("call col")).expect("u32");
    let doc_caller = scip_doc(
        "caller.rs",
        &[
            occ(&[0, 7, 16], Some(&[0, 0, 42]), caller_sym, 1),
            occ(&[0, call_col, call_col + 9], None, target_sym, 0),
        ],
    );
    let scip_file = repo.join("impact.scip");
    fs::write(&scip_file, scip_payload(&[doc_target, doc_caller])).expect("write scip");

    rhumbly(
        repo,
        &["index", "--scip", scip_file.to_str().expect("utf8")],
    )
    .assert()
    .success();

    let impact_json = json(repo, &["impact", "--format", "json"]);
    let dependents = impact_json["dependents"].as_array().expect("dependents");
    assert_eq!(dependents.len(), 1);
    assert_eq!(dependents[0]["name"], "caller_fn");
    assert_eq!(dependents[0]["certainty"], "verified_static");
    let link = &dependents[0]["impact_paths"][0]["links"][0];
    assert_eq!(link["certainty"], "verified_static");
    assert_eq!(link["resolver"], "rhumbly.scip.rust-analyzer/1");

    // Edit caller.rs and re-index without --scip -> stale SCIP edge drops cleanly, falls back to candidate.
    fs::write(repo.join("caller.rs"), format!("{caller_src}// changed\n")).expect("edit caller");
    rhumbly(repo, &["index"]).assert().success();

    let impact_fallback = json(repo, &["impact", "--format", "json"]);
    let dependents_fallback = impact_fallback["dependents"]
        .as_array()
        .expect("dependents");
    assert_eq!(dependents_fallback.len(), 1);
    assert_eq!(dependents_fallback[0]["certainty"], "candidate");
    let link_fallback = &dependents_fallback[0]["impact_paths"][0]["links"][0];
    assert_eq!(link_fallback["certainty"], "candidate");
}
