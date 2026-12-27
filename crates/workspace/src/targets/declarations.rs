use super::{Format, Sink, package_path, shell_word};
use rhumbly_core::Certainty::{Explicit, Inferred};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};
use toml::Spanned;

type Fields<'a> = BTreeMap<String, &'a RawValue>;

pub(super) fn scripts(source: &str, visible: &BTreeSet<&str>, sink: &mut Sink<'_>) -> bool {
    let original = source;
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if serde_json::from_str::<serde_json::Value>(source).is_err() {
        return false;
    }
    let Ok(fields) = serde_json::from_str::<Fields<'_>>(source) else {
        return false;
    };
    let Some(raw) = fields.get("scripts") else {
        return true;
    };
    let Ok(scripts) = serde_json::from_str::<Fields<'_>>(raw.get()) else {
        return false;
    };
    let manager = if matches!(sink.format, Format::Composer) {
        "composer"
    } else {
        package_manager(
            fields.get("packageManager").copied(),
            visible,
            sink.working_directory,
        )
    };
    for (name, raw) in scripts {
        let value = raw.get();
        let valid = value.starts_with('"') || (manager == "composer" && value.starts_with('['));
        if valid && !name.starts_with('-') {
            let start = value.as_ptr() as usize - original.as_ptr() as usize;
            let verb = if manager == "composer" {
                "run-script"
            } else {
                "run"
            };
            let kind = match name.split(':').next() {
                Some("test") => "test",
                Some("build") => "build",
                _ => "run",
            };
            sink.push(
                &name,
                kind,
                format!("{manager} {verb} {}", shell_word(&name)),
                start..start + value.len(),
                Explicit,
            );
        }
    }
    true
}

fn package_manager(
    raw: Option<&RawValue>,
    visible: &BTreeSet<&str>,
    mut directory: &str,
) -> &'static str {
    if let Some(value) = raw.and_then(|raw| serde_json::from_str::<String>(raw.get()).ok()) {
        match value.split_once('@').map(|(name, _)| name) {
            Some("pnpm") => return "pnpm",
            Some("yarn") => return "yarn",
            Some("npm") => return "npm",
            _ => {}
        }
    }
    loop {
        for (lock, manager) in [
            ("pnpm-lock.yaml", "pnpm"),
            ("yarn.lock", "yarn"),
            ("package-lock.json", "npm"),
        ] {
            if visible.contains(package_path(directory, lock).as_str()) {
                return manager;
            }
        }
        if directory == "." {
            return "npm";
        }
        directory = super::parent(directory);
    }
}

type PythonScripts = BTreeMap<String, Spanned<String>>;

#[derive(Deserialize)]
struct PythonManifest {
    project: Option<PythonProject>,
}

#[derive(Deserialize)]
struct PythonProject {
    #[serde(default)]
    scripts: PythonScripts,
    #[serde(default, rename = "gui-scripts")]
    gui_scripts: PythonScripts,
}

pub(super) fn python(source: &str, sink: &mut Sink<'_>) -> bool {
    let Ok(manifest) = toml::from_str::<PythonManifest>(source) else {
        return false;
    };
    if let Some(project) = manifest.project {
        for (name, entry) in project.scripts.into_iter().chain(project.gui_scripts) {
            sink.push(&name, "run", String::new(), entry.span(), Explicit);
        }
    }
    true
}

pub(super) fn dotnet(source: &str, sink: &mut Sink<'_>) -> bool {
    let name = sink
        .path
        .as_str()
        .rsplit('/')
        .next()
        .unwrap_or(sink.path.as_str())
        .to_owned();
    if name.starts_with('-') {
        return true;
    }
    let mut output = None;
    let mut test = None;
    let xml = !name.ends_with(".sln");
    if matches!(sink.format, Format::Dotnet)
        && crate::project_xml::visit_properties(source, |property, value, range| match property {
            "OutputType" if matches!(value, "Exe" | "WinExe") => output = Some(range),
            "IsTestProject" if value.eq_ignore_ascii_case("true") => test = Some(range),
            _ => {}
        })
        .is_err()
    {
        return false;
    }
    let range = if xml {
        let mut reader = crate::project_xml::Reader::new(source);
        match reader.next_tag() {
            Ok(Some(tag)) if matches!(tag.name, "Project" | "Solution") => tag.range,
            _ => return false,
        }
    } else {
        let Some(header) = super::lines_with_offsets(source)
            .find(|(_, line)| line.starts_with("Microsoft Visual Studio Solution File"))
        else {
            return false;
        };
        header.0..header.0 + header.1.len()
    };
    let argument = shell_word(&format!("./{name}"));
    sink.push(
        &name,
        "build",
        format!("dotnet build {argument}"),
        range.clone(),
        Inferred,
    );
    if let Some(output) = output {
        sink.push(
            &name,
            "run",
            format!("dotnet run --project {argument}"),
            output,
            Explicit,
        );
    }
    if let Some(test) = test {
        sink.push(
            &name,
            "test",
            format!("dotnet test {argument}"),
            test,
            Explicit,
        );
    } else if matches!(sink.format, Format::Solution)
        || name
            .trim_end_matches(".csproj")
            .to_ascii_lowercase()
            .ends_with("tests")
    {
        sink.push(
            &name,
            "test",
            format!("dotnet test {argument}"),
            range,
            Inferred,
        );
    }
    true
}
