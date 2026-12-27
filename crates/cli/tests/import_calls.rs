#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use assert_cmd::Command;
use serde_json::Value;
use std::{fs, path::Path};
use tempfile::tempdir;

fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.args(args).arg("--repo").arg(repo);
    command
}

fn write(repo: &Path, path: &str, content: &str) {
    let full = repo.join(path);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, content).expect("write");
}

fn report(repo: &Path, args: &[&str]) -> Value {
    let output = rhumbly(repo, args)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice(&output).expect("parse json")
}

#[test]
fn cli_typescript_imported_calls_json_shape_and_budget() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "x.ts",
        "export function f(): number { return 1; }\n",
    );
    write(
        repo.path(),
        "other.ts",
        "export function f(): number { return 2; }\n",
    );
    write(
        repo.path(),
        "mid.ts",
        "import { f } from './x';\nexport function mid(): number { return f(); }\n",
    );
    write(
        repo.path(),
        "top.ts",
        "import { mid } from './mid';\nexport function top(): number { return mid(); }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let callees = report(
        repo.path(),
        &["callees", "mid", "--lang", "typescript", "--format", "json"],
    );
    let targets = callees["results"][0]["targets"]
        .as_array()
        .expect("targets");
    assert_eq!(targets.len(), 1, "{callees}");
    assert_eq!(targets[0]["definition"]["path"], "x.ts");
    assert_eq!(targets[0]["certainty"], "inferred");
    assert_eq!(targets[0]["resolution"], "imported");
    assert_eq!(targets[0]["resolver"], "rhumbly.import/1");
    let target_obj = targets[0].as_object().expect("target object");
    for key in ["definition", "certainty", "resolution", "resolver"] {
        assert!(target_obj.contains_key(key), "missing key {key}");
    }

    let callers = report(
        repo.path(),
        &[
            "callers",
            "f",
            "--lang",
            "typescript",
            "--depth",
            "2",
            "--format",
            "json",
        ],
    );
    let groups = callers["results"].as_array().expect("caller groups");
    assert_eq!(groups.len(), 2, "{callers}");
    assert!(
        groups.iter().all(|g| {
            g["links"][0]["resolution"] == "imported"
                && g["links"][0]["certainty"] == "inferred"
                && g["links"][0]["resolver"] == "rhumbly.import/1"
        }),
        "{callers}"
    );

    let tight = rhumbly(
        repo.path(),
        &["callers", "f", "--lang", "typescript", "--budget", "256"],
    )
    .assert()
    .success()
    .get_output()
    .stdout
    .clone();
    assert!(
        String::from_utf8_lossy(&tight).contains("inferred imported"),
        "{}",
        String::from_utf8_lossy(&tight)
    );
}

#[test]
fn cli_javascript_imported_calls_link_namespace_and_named() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "util.js",
        "export function f() { return 1; }\n",
    );
    write(
        repo.path(),
        "other.js",
        "export function f() { return 2; }\n",
    );
    write(
        repo.path(),
        "app.js",
        "import * as util from './util';\nexport function run() { return util.f(); }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let callees = report(
        repo.path(),
        &["callees", "run", "--lang", "javascript", "--format", "json"],
    );
    let targets = callees["results"][0]["targets"]
        .as_array()
        .expect("targets");
    assert_eq!(targets.len(), 1, "{callees}");
    assert_eq!(targets[0]["definition"]["path"], "util.js");
    assert_eq!(targets[0]["certainty"], "inferred");
    assert_eq!(targets[0]["resolution"], "imported");
    assert_eq!(targets[0]["resolver"], "rhumbly.import/1");
}

#[test]
fn cli_python_imported_calls_link_across_packages() {
    let repo = tempdir().expect("tempdir");
    write(repo.path(), "src/pkg/__init__.py", "from .impl import f\n");
    write(repo.path(), "src/pkg/impl.py", "def f():\n    return 1\n");
    write(repo.path(), "other.py", "def f():\n    return 2\n");
    write(
        repo.path(),
        "app.py",
        "from pkg import f\n\ndef run():\n    return f()\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let callees = report(
        repo.path(),
        &["callees", "run", "--lang", "python", "--format", "json"],
    );
    let targets = callees["results"][0]["targets"]
        .as_array()
        .expect("targets");
    assert_eq!(targets.len(), 1, "{callees}");
    assert_eq!(targets[0]["definition"]["path"], "src/pkg/impl.py");
    assert_eq!(targets[0]["certainty"], "inferred");
    assert_eq!(targets[0]["resolution"], "imported");
    assert_eq!(targets[0]["resolver"], "rhumbly.import/1");
}
