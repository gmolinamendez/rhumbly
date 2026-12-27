use super::{array, grounded_slice};
use crate::runner::Fixture;
use serde_json::Value;
use std::fs;

pub(super) fn modules(fixture: &Fixture, report: &Value) -> bool {
    let manifests = array(report, "manifests");
    let (sdk_path, sdk_key, sdk_value) = match fixture.language {
        "rust" => ("Cargo.toml", "edition", "2024"),
        "csharp" => ("Parity.csproj", "TargetFramework", "net10.0"),
        "php" => ("composer.json", "php", ">=8.2"),
        "typescript" | "javascript" => ("package.json", "node", ">=22"),
        "python" => ("pyproject.toml", "requires-python", ">=3.11"),
        "go" => ("go.mod", "module", "example.invalid/parity"),
        _ => return false,
    };
    manifests
        .iter()
        .any(|manifest| manifest["path"] == fixture.expected.manifest)
        && manifests
            .iter()
            .any(|manifest| manifest["path"] == sdk_path && manifest["sdk"][sdk_key] == sdk_value)
}

pub(super) fn dependencies(fixture: &Fixture, report: &Value) -> bool {
    let (manifest, lockfile, dependency, constraint, version) = match fixture.language {
        "rust" => ("Cargo.toml", "Cargo.lock", "fixture-dep", "=1.2.3", "1.2.3"),
        "csharp" => (
            "Parity.csproj",
            "packages.lock.json",
            "fixture-dep",
            "[1.2.3]",
            "1.2.3",
        ),
        "php" => (
            "composer.json",
            "composer.lock",
            "rhumbly/fixture-dep",
            "1.2.3",
            "1.2.3",
        ),
        "typescript" | "javascript" => (
            "package.json",
            "package-lock.json",
            "fixture-dep",
            "1.2.3",
            "1.2.3",
        ),
        "python" => (
            "pyproject.toml",
            "uv.lock",
            "fixture-dep",
            "==1.2.3",
            "1.2.3",
        ),
        "go" => (
            "go.mod",
            "go.sum",
            "example.invalid/fixture-dep",
            "v1.2.3",
            "v1.2.3",
        ),
        _ => return false,
    };
    let facts = array(report, "facts");
    facts
        .iter()
        .any(|fact| fact["path"] == manifest && fact["kind"] == "identity")
        && facts.iter().any(|fact| {
            fact["path"] == manifest
                && fact["kind"] == "dependency"
                && fact["name"] == dependency
                && fact["version"] == constraint
                && fact["resolved_version"] == version
                && fact["resolved_from"] == lockfile
        })
        && facts.iter().any(|fact| {
            fact["path"] == lockfile
                && fact["kind"] == "locked"
                && fact["name"] == dependency
                && fact["version"] == version
                && fact["file_hash"].is_string()
        })
}

pub(super) fn targets(fixture: &Fixture, report: &Value) -> bool {
    let (path, declaration) = match fixture.language {
        "rust" => ("Cargo.toml", "parity-rust"),
        "csharp" => ("Parity.csproj", "Project"),
        "php" => ("composer.json", "php -l src/parity.php"),
        "typescript" | "javascript" => ("package.json", "node --test"),
        "python" => ("pyproject.toml", "parity:parity_entry"),
        "go" => ("parity_test.go", "package parity"),
        _ => return false,
    };
    let Ok(source) = fs::read_to_string(fixture.root.join(path)) else {
        return false;
    };
    report["schema"] == "rhumbly.targets.v1"
        && array(report, "targets").iter().any(|target| {
            target["path"] == path
                && matches!(target["certainty"].as_str(), Some("inferred" | "explicit"))
                && target["file_hash"]
                    .as_str()
                    .is_some_and(|hash| hash.len() == 64)
                && target["extractor"].is_string()
                && grounded_slice(&source, &target["byte_range"])
                    .is_some_and(|slice| slice.contains(declaration))
        })
}
