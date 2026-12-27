#![allow(clippy::expect_used)]

use super::*;
use crate::generated::new_language_tests::repository;
use std::collections::BTreeMap;

#[test]
fn typescript_and_javascript_skip_dependency_install_and_use_minimal_environment() {
    let work = tempfile::tempdir().expect("create worktree");
    let cache = Cache::open(Some(&work.path().join("cache"))).expect("create cache");
    fs::write(
        work.path().join("package-lock.json"),
        r#"{"lockfileVersion":3,"packages":{"":{}}}"#,
    )
    .expect("create lockfile");

    for has_modules in [false, true] {
        if has_modules {
            fs::create_dir(work.path().join("node_modules")).expect("create modules");
        }
        for language in ["typescript", "javascript"] {
            let repo = repository(language);
            let steps = Steps::new(&cache, &repo).expect("create isolated steps");
            let mut index = Command::new("scip-typescript");
            index.env("RHUMBLY_TEST_PARENT_SETTING", "remove");
            let path = work.path().as_os_str();
            let setup = prepare(&cache, &repo, work.path(), path, &steps, &mut index)
                .expect("prepare command");
            let metadata = serde_json::to_value(setup).expect("serialize setup metadata");
            assert_eq!(metadata["dependencies"], "skipped_policy_no_node_install");
            let mut arguments = vec!["index", "--no-progress-bar"];
            if language == "javascript" {
                arguments.push("--infer-tsconfig");
            }
            assert!(index.get_args().eq(arguments));

            let home = steps.index.path();
            assert!(home.is_dir() && home.starts_with(cache.root()));
            let lang = std::env::var_os("LANG").unwrap_or_else(|| "C".into());
            let expected = [
                (OsStr::new("HOME"), home.as_os_str()),
                (OsStr::new("LANG"), lang.as_os_str()),
                (OsStr::new("PATH"), path),
                (OsStr::new("TMPDIR"), home.as_os_str()),
            ]
            .into_iter()
            .map(|(key, value)| (key, Some(value)))
            .collect::<BTreeMap<_, _>>();
            assert_eq!(index.get_envs().collect::<BTreeMap<_, _>>(), expected);
        }
    }
    assert!(!cache.root().join("node").exists());
}
