#![allow(clippy::expect_used)]

use super::*;
use crate::generated::new_language_tests::repository;

#[test]
fn python_and_go_use_project_pins_and_record_dependency_policy() {
    let work = tempfile::tempdir().expect("create worktree");
    let cache = Cache::open(Some(&work.path().join("cache"))).expect("create cache");
    fs::write(work.path().join("go.mod"), "module example.org/demo").expect("create module");
    for (language, expected, goflags) in [
        ("python", "skipped_no_pip_install", None),
        ("go", "resolved_by_go", Some("-mod=mod")),
        ("go", "resolved_by_go", Some("-mod=readonly")),
    ] {
        if goflags == Some("-mod=readonly") {
            fs::write(work.path().join("go.sum"), "").expect("create checksum file");
        }
        let repo = repository(language);
        let mut index = Command::new("indexer");
        let setup = prepare(
            &cache,
            &repo,
            work.path(),
            OsStr::new(""),
            &Steps::new(&cache, &repo).expect("create isolated steps"),
            &mut index,
        )
        .expect("prepare command");
        let setup = serde_json::to_value(setup).expect("serialize setup metadata");
        assert_eq!(setup["dependencies"], expected);
        if language == "python" {
            assert!(index.get_args().eq([
                "index",
                "--project-name",
                &repo.id,
                "--project-version",
                &repo.sha
            ]));
        } else {
            assert!(
                index
                    .get_args()
                    .eq(["index", "--module-version", &repo.sha])
            );
            for (key, value) in [
                ("GOFLAGS", goflags.expect("Go module mode")),
                ("GOTOOLCHAIN", "local"),
                ("GOENV", "off"),
                ("GOWORK", "off"),
                (
                    "GOSUMDB",
                    "sum.golang.org https://proxy.golang.org/sumdb/sum.golang.org",
                ),
                ("GOPROXY", "https://proxy.golang.org"),
                ("GOVCS", "*:off"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("CGO_ENABLED", "0"),
            ] {
                assert!(
                    index
                        .get_envs()
                        .any(|(name, setting)| name == key && setting == Some(OsStr::new(value)))
                );
                if matches!(key, "GOFLAGS" | "GOTOOLCHAIN") {
                    assert_eq!(setup[key.to_ascii_lowercase()], value);
                }
            }
            let go_cache = work
                .path()
                .canonicalize()
                .expect("canonical workspace")
                .join("cache/go/demo");
            for (key, value) in [
                ("GOPATH", go_cache.clone()),
                ("GOMODCACHE", go_cache.join("mod")),
                ("GOCACHE", go_cache.join("build")),
            ] {
                assert!(
                    index
                        .get_envs()
                        .any(|(name, setting)| name == key && setting == Some(value.as_os_str()))
                );
            }
        }
    }
}
