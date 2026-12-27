#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path, process::Command};

use rhumbly_workspace::{ManifestKind, WorktreeKind, discover_topology};
use tempfile::tempdir;

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("parent directory")).expect("create parent");
    fs::write(path, contents).expect("write fixture");
}

fn git(root: &Path, arguments: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("absent-git-config"))
        .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
        .args([
            "-c",
            "user.name=Rhumbly Tests",
            "-c",
            "user.email=rhumbly@example.invalid",
        ])
        .args(arguments)
        .output()
        .expect("execute git");
    assert!(
        result.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout)
        .expect("Git UTF-8 output")
        .trim()
        .to_owned()
}

#[test]
fn git_topology_reports_linked_worktree_and_its_revision() {
    let repo = tempdir().expect("create workspace");
    git(repo.path(), &["init", "-q"]);
    let tree = git(repo.path(), &["write-tree"]);
    let revision = git(repo.path(), &["commit-tree", &tree, "-m", "fixture"]);
    git(repo.path(), &["update-ref", "HEAD", &revision]);
    git(
        repo.path(),
        &["worktree", "add", "-q", "--detach", "linked"],
    );
    let main = discover_topology(repo.path())
        .expect("main topology")
        .git
        .expect("main Git");
    let linked = discover_topology(&repo.path().join("linked"))
        .expect("linked topology")
        .git
        .expect("linked Git");
    assert_eq!(main.kind, WorktreeKind::Main);
    assert_eq!(linked.kind, WorktreeKind::Linked);
    assert!(main.revision.is_some());
    assert_eq!(linked.revision, main.revision);
}

#[test]
fn submodule_topology_reports_safe_declarations_and_checkout_state() {
    let repo = tempdir().expect("create workspace");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["init", "-q", "libs/checked"]);
    fs::create_dir(repo.path().join("libs/empty")).expect("create empty checkout");
    write(
        repo.path(),
        ".gitmodules",
        concat!(
            "[submodule \"checked\"]\npath = libs/checked\nurl = https://private-fixture:fixture-password@example.invalid/repo\n",
            "[submodule \"empty\"]\npath = libs/empty\n",
            "[submodule \"pending\"]\npath = libs/pending\n",
            "[submodule \"parent\"]\npath = ../outside\n",
            "[submodule \"absolute\"]\npath = /outside\n",
        ),
    );
    let topology = discover_topology(repo.path()).expect("discover topology");
    let states: Vec<_> = topology
        .submodules
        .iter()
        .map(|submodule| {
            (
                submodule.name.as_str(),
                submodule.path.as_str(),
                submodule.present,
                submodule.initialized,
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("checked", "libs/checked", true, true),
            ("empty", "libs/empty", true, false),
            ("pending", "libs/pending", false, false),
        ]
    );
    let report = serde_json::to_string(&topology).expect("serialize topology");
    for omitted in [
        "url",
        "private-fixture",
        "fixture-password",
        "example.invalid",
    ] {
        assert!(!report.contains(omitted));
    }
}

#[test]
fn manifest_discovery_finds_nested_projects_and_honors_ignores() {
    let repo = tempdir().expect("create workspace");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["init", "-q", "nested"]);
    write(
        repo.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"rust/core\"]\n",
    );
    write(
        repo.path(),
        "rust/core/Cargo.toml",
        "[package]\nname = \"core\"\n",
    );
    write(
        repo.path(),
        "frontend/package.json",
        r#"{"workspaces":["packages/*"]}"#,
    );
    write(repo.path(), "frontend/packages/web/package.json", "{}");
    write(
        repo.path(),
        "frontend/pnpm-workspace.yaml",
        "packages:\n  - 'packages/*'\n",
    );
    write(repo.path(), "dotnet/App.sln", "");
    write(repo.path(), "services/pyproject.toml", "");
    write(
        repo.path(),
        "services/worker/go.mod",
        "module example.invalid/worker",
    );
    write(repo.path(), "dotnet/Api/Api.csproj", "<Project />");
    write(repo.path(), "nested/composer.json", "{}");
    write(repo.path(), ".gitignore", "/ignored/\n");
    write(repo.path(), "ignored/composer.json", "{}");
    write(repo.path(), ".rhumblyignore", "/rhumbly-ignored/\n");
    write(repo.path(), "rhumbly-ignored/package.json", "{}");
    write(repo.path(), ".env/composer.json", "{}");

    let topology = discover_topology(repo.path()).expect("discover topology");
    let manifest_paths: Vec<_> = topology
        .manifests
        .iter()
        .map(|manifest| manifest.path.as_str())
        .collect();
    assert_eq!(
        manifest_paths,
        [
            "Cargo.toml",
            "dotnet/Api/Api.csproj",
            "dotnet/App.sln",
            "frontend/package.json",
            "frontend/packages/web/package.json",
            "frontend/pnpm-workspace.yaml",
            "nested/composer.json",
            "rust/core/Cargo.toml",
            "services/pyproject.toml",
            "services/worker/go.mod",
        ]
    );
    for (path, kind, members) in [
        ("Cargo.toml", ManifestKind::CargoWorkspace, ["rust/core"]),
        (
            "frontend/package.json",
            ManifestKind::JsWorkspace,
            ["packages/*"],
        ),
        (
            "frontend/pnpm-workspace.yaml",
            ManifestKind::PnpmWorkspace,
            ["packages/*"],
        ),
    ] {
        let manifest = topology
            .manifests
            .iter()
            .find(|item| item.path.as_str() == path)
            .expect("workspace manifest");
        assert_eq!(manifest.kind, kind);
        assert_eq!(manifest.members, members);
    }
    assert_eq!(
        topology
            .nested_repositories
            .iter()
            .map(|path| path.as_str())
            .collect::<Vec<_>>(),
        ["nested"],
    );
    assert_eq!(
        format!("{topology:?}"),
        format!(
            "{:?}",
            discover_topology(repo.path()).expect("repeat discovery")
        ),
    );
}

#[cfg(unix)]
#[test]
fn topology_does_not_follow_manifest_or_submodule_symlinks() {
    let repo = tempdir().expect("create workspace");
    let outside = tempdir().expect("create outside directory");
    git(repo.path(), &["init", "-q"]);
    git(outside.path(), &["init", "-q"]);
    write(outside.path(), "composer.json", "{}");
    std::os::unix::fs::symlink(
        outside.path().join("composer.json"),
        repo.path().join("composer.json"),
    )
    .expect("link external manifest");
    std::os::unix::fs::symlink(outside.path(), repo.path().join("external"))
        .expect("link external repository");
    write(
        repo.path(),
        ".gitmodules",
        "[submodule \"external\"]\npath = external\n",
    );
    let topology = discover_topology(repo.path()).expect("discover topology");
    assert!(topology.manifests.is_empty());
    assert!(topology.nested_repositories.is_empty());
    assert!(topology.submodules.is_empty());
}

#[test]
fn topology_bounds_oversized_manifest_reads() {
    let repo = tempdir().expect("create workspace");
    let file = fs::File::create(repo.path().join("Cargo.toml")).expect("create large manifest");
    file.set_len(16 * 1024 * 1024)
        .expect("extend large manifest");
    let topology = discover_topology(repo.path()).expect("discover topology");
    assert!(topology.truncated);
}

#[test]
fn topology_bounds_oversized_gitmodules_reads() {
    let repo = tempdir().expect("create workspace");
    git(repo.path(), &["init", "-q"]);
    let file =
        fs::File::create(repo.path().join(".gitmodules")).expect("create large Git manifest");
    file.set_len(16 * 1024 * 1024).expect("extend Git manifest");
    let topology = discover_topology(repo.path()).expect("discover topology");
    assert!(topology.truncated);
    assert!(topology.submodules.is_empty());
}

#[test]
fn workspace_reports_module_configs_members_and_sdk_declarations() {
    let repo = tempdir().expect("create workspace");
    let cases = [
        ("tsconfig.json", "{}", serde_json::json!({})),
        ("jsconfig.json", "{}", serde_json::json!({})),
        (
            "Cargo.toml",
            "[package]\nedition='2024'\nrust-version='1.85'\n[workspace]\nmembers=['parts/*']",
            serde_json::json!({"edition":"2024","rust-version":"1.85"}),
        ),
        (
            "package.json",
            r#"{"workspaces":["packages/*"],"engines":{"node":">=22"}}"#,
            serde_json::json!({"node":">=22"}),
        ),
        (
            "go.mod",
            "module example.org/parity\ngo 1.26\ntoolchain go1.26.6\n",
            serde_json::json!({"module":"example.org/parity","go":"1.26","toolchain":"go1.26.6"}),
        ),
        (
            "go.work",
            "go 1.26\nuse (\n ./service\n ../external\n)\n",
            serde_json::json!({"go":"1.26"}),
        ),
        (
            "Parity.csproj",
            "<Project><PropertyGroup><TargetFrameworks>net10.0;net9.0</TargetFrameworks></PropertyGroup></Project>",
            serde_json::json!({"TargetFrameworks":"net10.0;net9.0"}),
        ),
        (
            "Parity.sln",
            "Project(\"{TYPE}\") = \"Worker\", \"workers\\Worker.csproj\", \"{ID}\"\nEndProject",
            serde_json::json!({}),
        ),
        (
            "composer.json",
            r#"{"require":{"php":"^8.3"}}"#,
            serde_json::json!({"php":"^8.3"}),
        ),
        (
            "pyproject.toml",
            "[project]\nrequires-python='>=3.12'\n",
            serde_json::json!({"requires-python":">=3.12"}),
        ),
    ];
    for (path, source, _) in &cases {
        write(repo.path(), path, source);
    }
    let report = discover_topology(repo.path()).expect("discover project model");
    let json = serde_json::to_value(report).expect("serialize topology");
    let manifests = json["manifests"].as_array().expect("manifests");
    let manifest = |path: &str| {
        manifests
            .iter()
            .find(|value| value["path"] == path)
            .expect("recognized module manifest")
    };
    for (path, _, sdk) in cases {
        assert_eq!(manifest(path)["sdk"], sdk, "{path}");
    }
    assert_eq!(
        manifest("Cargo.toml")["members"],
        serde_json::json!(["parts/*"])
    );
    assert_eq!(
        manifest("package.json")["members"],
        serde_json::json!(["packages/*"])
    );
    assert_eq!(
        manifest("go.work")["members"],
        serde_json::json!(["./service"])
    );
    assert_eq!(
        manifest("Parity.sln")["members"],
        serde_json::json!(["workers/Worker.csproj"])
    );
}

#[test]
fn workspace_rejects_nonliteral_or_unsafe_project_members_and_sdk_values() {
    let repo = tempdir().expect("create workspace");
    write(
        repo.path(),
        "Bad.csproj",
        r#"<!DOCTYPE Project [<!ENTITY remote SYSTEM "file:///private/data">]>
<Project><PropertyGroup><TargetFramework>&remote;</TargetFramework></PropertyGroup></Project>"#,
    );
    write(
        repo.path(),
        "Parity.slnx",
        r#"<Solution><Folder Name="/services/"><Project Path="services/Api.csproj" />
<Project Path="../Outside.csproj"/><Project Path="/absolute/Top.csproj" /></Folder></Solution>"#,
    );
    write(
        repo.path(),
        "go.work",
        "use \"./worker with space\" // comment\nuse ../outside\n",
    );
    let report = discover_topology(repo.path()).expect("discover bounded topology");
    assert!(report.truncated);
    let manifest = |path: &str| {
        report
            .manifests
            .iter()
            .find(|item| item.path.as_str() == path)
            .expect("recognized manifest")
    };
    assert!(manifest("Bad.csproj").sdk.is_empty());
    assert_eq!(manifest("Parity.slnx").members, ["services/Api.csproj"]);
    assert_eq!(manifest("go.work").members, ["./worker with space"]);
}
