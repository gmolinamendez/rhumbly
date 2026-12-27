#![allow(clippy::unwrap_used)]
use std::fs;

#[test]
fn discovers_literal_make_targets_without_expanding_make() {
    let repo = tempfile::tempdir().unwrap();
    let source = "# Ignore fake: target\ncheck test: prerequisites\n\t@touch marker\n$(shell touch marker):\n";
    fs::write(repo.path().join("Makefile"), source).unwrap();
    let result = rhumbly_workspace::discover_targets(repo.path()).unwrap();
    assert_eq!(result.targets.len(), 2);
    for (target, name) in result.targets.iter().zip(["check", "test"]) {
        assert_eq!(target.name, name);
        assert_eq!(
            &source[target.byte_range.start..target.byte_range.end],
            name
        );
    }
    assert!(!repo.path().join("marker").exists());
}

#[test]
fn workflow_only_reports_job_steps_by_range() {
    let repo = tempfile::tempdir().unwrap();
    let path = repo.path().join(".github/workflows");
    fs::create_dir_all(&path).unwrap();
    let source = "jobs:\n  build:\n    env:\n      steps:\n        - run: ignored\n    steps:\n      - run: |\n          echo first\n          echo second\n      - run: TOKEN=fixture-secret tool\n";
    fs::write(path.join("ci.yml"), source).unwrap();
    let result = rhumbly_workspace::discover_targets(repo.path()).unwrap();
    let kinds: Vec<_> = result.targets.iter().map(|target| target.kind).collect();
    assert_eq!(kinds, ["ci_job", "ci_step", "ci_step"]);
    let ranges: Vec<_> = result
        .targets
        .iter()
        .filter(|target| target.kind == "ci_step")
        .map(|target| &source[target.byte_range.clone()])
        .collect();
    assert!(ranges[0].contains("echo first") && ranges[0].contains("echo second"));
    assert!(ranges[1].contains("TOKEN=fixture-secret tool"));
    assert!(!ranges.iter().any(|range| range.contains("ignored")));
}

#[test]
fn workflow_step_text_never_reaches_the_output() {
    let repo = tempfile::tempdir().unwrap();
    let path = repo.path().join(".github/workflows");
    fs::create_dir_all(&path).unwrap();
    let steps = [
        "npm config set //registry.npmjs.org/:_authToken=abc123",
        "docker login -u u -p S3CRET",
        "curl -su user:pass https://x",
        "curl --proxy-user user:pass https://x",
        "echo \"it's\" && curl -u user:pass https://x # don't",
        "export X=ghp_fixture",
        "cargo build --release",
    ];
    let mut source = "jobs:\n  build:\n    steps:\n".to_owned();
    for command in steps {
        source.push_str(&format!("      - run: {command}\n"));
    }
    fs::write(path.join("ci.yml"), &source).unwrap();
    let report = rhumbly_workspace::discover_targets(repo.path()).unwrap();
    let ci_steps: Vec<_> = report
        .targets
        .iter()
        .filter(|target| target.kind == "ci_step")
        .collect();
    assert_eq!(ci_steps.len(), steps.len());
    for (target, command) in ci_steps.iter().zip(steps) {
        assert!(target.command.is_empty(), "{}", target.command);
        assert!(source[target.byte_range.clone()].contains(command));
    }
    let rendered = serde_json::to_string(&report).unwrap();
    for secret in ["abc123", "S3CRET", "user:pass", "ghp_fixture"] {
        assert!(!rendered.contains(secret), "{secret} leaked");
    }
}

#[test]
fn synthesized_commands_reject_option_like_names() {
    let repo = tempfile::tempdir().unwrap();
    for (path, source) in [
        ("--x.csproj", "<Project />"),
        (
            "App.csproj",
            "<Project><PropertyGroup><OutputType>Exe</OutputType><IsTestProject>true</IsTestProject></PropertyGroup></Project>",
        ),
        (
            "Cargo.toml",
            "[package]\nname = 'app'\n[[bin]]\nname = '--config=example'\n",
        ),
        (
            "pyproject.toml",
            "[project.scripts]\nstart = 'app:main'\n[project.gui-scripts]\nwindow = 'app:window'\n",
        ),
    ] {
        fs::write(repo.path().join(path), source).unwrap();
    }
    let report = rhumbly_workspace::discover_targets(repo.path()).unwrap();
    assert!(
        report
            .targets
            .iter()
            .all(|target| !target.name.starts_with('-') || target.command.is_empty())
    );
    for command in [
        "dotnet build ./App.csproj",
        "dotnet run --project ./App.csproj",
        "dotnet test ./App.csproj",
    ] {
        assert!(
            report
                .targets
                .iter()
                .any(|target| target.command == command),
            "{command}"
        );
    }
    for name in ["start", "window"] {
        assert!(
            report
                .targets
                .iter()
                .any(|target| target.name == name && target.command.is_empty()),
            "{name}"
        );
    }
}

#[test]
fn targets_refuses_oversized_ignore_input() {
    let repo = tempfile::tempdir().unwrap();
    fs::write(repo.path().join(".gitignore"), "x\n".repeat(150_000)).unwrap();
    fs::write(repo.path().join("Makefile"), "build:\n").unwrap();
    let result = rhumbly_workspace::discover_targets(repo.path()).unwrap();
    assert!(result.truncated);
    assert!(result.targets.is_empty());
}

#[test]
fn solution_xml_and_conventional_cargo_targets_are_discovered() {
    let repo = tempfile::tempdir().unwrap();
    fs::write(repo.path().join("App.slnx"), "<Solution />").unwrap();
    fs::write(
        repo.path().join("Cargo.toml"),
        "[package]\nname = 'test-app'\n",
    )
    .unwrap();
    fs::create_dir(repo.path().join("examples")).unwrap();
    fs::write(repo.path().join("examples/demo.rs"), "").unwrap();
    let result = rhumbly_workspace::discover_targets(repo.path()).unwrap();
    assert!(
        result
            .targets
            .iter()
            .any(|target| target.command == "dotnet build ./App.slnx")
    );
    assert!(
        result
            .targets
            .iter()
            .any(|target| target.command == "cargo run --example demo")
    );
}
