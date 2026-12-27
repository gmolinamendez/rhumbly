use super::{Sink, package_path, shell_word};
use rhumbly_core::Certainty::{Explicit, Inferred};
use serde::Deserialize;
use std::{collections::BTreeSet, ops::Range};
use toml::Spanned;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    package: Option<Package>,
    workspace: Option<Spanned<toml::Table>>,
    bin: Vec<Spanned<Entry>>,
    example: Vec<Spanned<Entry>>,
    test: Vec<Spanned<Entry>>,
    bench: Vec<Spanned<Entry>>,
}

#[derive(Deserialize)]
struct Package {
    name: Spanned<String>,
    autobins: Option<bool>,
    autoexamples: Option<bool>,
    autotests: Option<bool>,
    autobenches: Option<bool>,
}

#[derive(Deserialize)]
struct Entry {
    name: Option<String>,
    path: Option<String>,
}

pub(super) fn extract(source: &str, visible: &BTreeSet<&str>, sink: &mut Sink<'_>) -> bool {
    let Ok(manifest) = toml::from_str::<Manifest>(source) else {
        return false;
    };
    if let Some(workspace) = manifest.workspace {
        for kind in ["build", "test"] {
            sink.push(
                "workspace",
                kind,
                format!("cargo {kind} --workspace"),
                workspace.span(),
                Explicit,
            );
        }
    }
    let Some(package) = manifest.package else {
        return true;
    };
    let name = package.name.get_ref();
    if name.starts_with('-') {
        return true;
    }
    for kind in ["build", "test"] {
        sink.push(
            name,
            kind,
            format!("cargo {kind} --package {}", shell_word(name)),
            package.name.span(),
            Explicit,
        );
    }
    let mut bins = declared("bin", manifest.bin, sink);
    if package.autobins != Some(false) {
        if visible.contains(package_path(sink.working_directory, "src/main.rs").as_str())
            && bins.insert(name.to_owned())
        {
            emit(sink, "bin", name, package.name.span(), Inferred);
        }
        automatic("bin", "src/bin", &package.name, visible, bins, sink);
    }
    for (kind, directory, entries, enabled) in [
        (
            "example",
            "examples",
            manifest.example,
            package.autoexamples,
        ),
        ("test", "tests", manifest.test, package.autotests),
        ("bench", "benches", manifest.bench, package.autobenches),
    ] {
        let names = declared(kind, entries, sink);
        if enabled != Some(false) {
            automatic(kind, directory, &package.name, visible, names, sink);
        }
    }
    true
}

fn declared(kind: &str, entries: Vec<Spanned<Entry>>, sink: &mut Sink<'_>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in entries {
        let fields = entry.get_ref();
        let name = fields.name.as_deref().or_else(|| {
            let path = fields.path.as_deref()?;
            let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
            if file == "main.rs" && !folder.is_empty() {
                folder.rsplit('/').next()
            } else {
                file.strip_suffix(".rs")
            }
        });
        if let Some(name) = name {
            let certainty = if fields.name.is_some() {
                Explicit
            } else {
                Inferred
            };
            emit(sink, kind, name, entry.span(), certainty);
            names.insert(name.to_owned());
        }
    }
    names
}

fn automatic(
    kind: &str,
    directory: &str,
    evidence: &Spanned<String>,
    visible: &BTreeSet<&str>,
    mut names: BTreeSet<String>,
    sink: &mut Sink<'_>,
) {
    let prefix = package_path(sink.working_directory, &format!("{directory}/"));
    for path in visible.range(prefix.as_str()..) {
        let Some(tail) = path.strip_prefix(&prefix) else {
            break;
        };
        let name = tail
            .strip_suffix("/main.rs")
            .or_else(|| tail.strip_suffix(".rs"));
        if let Some(name) = name.filter(|name| !name.contains('/') && !name.is_empty())
            && names.insert(name.to_owned())
        {
            emit(sink, kind, name, evidence.span(), Inferred);
        }
    }
}

fn emit(
    sink: &mut Sink<'_>,
    selector: &str,
    name: &str,
    range: Range<usize>,
    certainty: rhumbly_core::Certainty,
) {
    if name.starts_with('-') {
        return;
    }
    let kind = match selector {
        "test" => "test",
        "bench" => "bench",
        _ => "run",
    };
    sink.push(
        name,
        kind,
        format!("cargo {kind} --{selector} {}", shell_word(name)),
        range,
        certainty,
    );
}
