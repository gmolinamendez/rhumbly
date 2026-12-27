use super::*;

#[test]
fn semantic_timeout_is_shared_across_languages() {
    let repo = tempdir().expect("create workspace");
    let tools = configure_fake_rust_indexer(repo.path(), "/bin/sleep 4");
    fs::write(
        repo.path().join("pyproject.toml"),
        "[project]\nname = 'sample'\n",
    )
    .expect("write Python manifest");
    let rust = tools.path().join("rust-analyzer");
    let python = tools.path().join("scip-python");
    fs::copy(&rust, &python).expect("create Python indexer fixture");

    let output = rhumbly(
        repo.path(),
        &[
            "index",
            "--semantic",
            "--trust-tool",
            "--semantic-languages",
            "rust,python",
            "--semantic-timeout",
            "1",
            "--format",
            "json",
        ],
    )
    .arg("--semantic-tool")
    .arg(format!("rust={}", rust.display()))
    .arg("--semantic-tool")
    .arg(format!("python={}", python.display()))
    .env("XDG_CONFIG_HOME", repo.path().join("absent-user-config"))
    .assert()
    .success();
    let report: Value = serde_json::from_slice(&output.get_output().stdout).expect("index report");
    let languages = report["semantic"]["languages"]
        .as_array()
        .expect("language reports");
    for (language, name) in languages.iter().zip(["rust", "python"]) {
        assert_eq!(language["language"], name);
        assert_eq!(language["status"], "timeout", "{report}");
    }
    assert_eq!(languages.len(), 2);
    assert_eq!(languages[1]["version"], Value::Null);
}
