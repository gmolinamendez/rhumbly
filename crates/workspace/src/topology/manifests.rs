mod sdk;

use super::{Budget, MAX_PATH_BYTES, safe_path};
use rhumbly_core::RelativePath;
use serde::Serialize;
use std::path::Path;

const MAX_MEMBERS: usize = 256;

/// A recognized build manifest with its workspace declarations, if any.
#[derive(Debug, Serialize)]
pub struct Manifest {
    pub path: RelativePath,
    pub kind: ManifestKind,
    pub members: Vec<String>,
    pub sdk: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestKind {
    Cargo,
    CargoWorkspace,
    PackageJson,
    JsWorkspace,
    TypeScriptConfig,
    JavaScriptConfig,
    PnpmWorkspace,
    DotnetSolution,
    DotnetProject,
    Composer,
    Pyproject,
    GoModule,
    GoWorkspace,
}

impl ManifestKind {
    pub(super) fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Cargo.toml" => Self::Cargo,
            "package.json" => Self::PackageJson,
            "tsconfig.json" => Self::TypeScriptConfig,
            "jsconfig.json" => Self::JavaScriptConfig,
            "pnpm-workspace.yaml" => Self::PnpmWorkspace,
            "composer.json" => Self::Composer,
            "pyproject.toml" => Self::Pyproject,
            "go.mod" => Self::GoModule,
            "go.work" => Self::GoWorkspace,
            _ => match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
                "sln" | "slnx" => Self::DotnetSolution,
                "csproj" => Self::DotnetProject,
                _ => return None,
            },
        })
    }
}

pub(super) fn inspect(
    root: &Path,
    path: RelativePath,
    kind: ManifestKind,
    budget: &mut Budget,
) -> Manifest {
    let mut sdk = sdk::Sdk::new();
    let (kind, mut members) = if matches!(
        kind,
        ManifestKind::TypeScriptConfig | ManifestKind::JavaScriptConfig
    ) {
        (kind, Vec::new())
    } else {
        budget
            .read(root, &path)
            .and_then(|bytes| {
                let result = declarations(kind, path.as_str(), &bytes, &mut sdk);
                budget.truncated |= result.is_none();
                if result.is_none() {
                    sdk.clear();
                }
                result
            })
            .unwrap_or((kind, Vec::new()))
    };
    sdk.retain(|key, value| {
        let keep = [key, value].into_iter().all(|field| {
            !field.is_empty()
                && field.len() <= MAX_PATH_BYTES
                && !field.chars().any(char::is_control)
        });
        budget.truncated |= !keep;
        keep
    });
    if sdk.len() > sdk::MAX_SDK_ENTRIES {
        let entries = std::mem::take(&mut sdk);
        sdk.extend(entries.into_iter().take(sdk::MAX_SDK_ENTRIES));
        budget.truncated = true;
    }
    members.sort_unstable();
    members.dedup();
    members.retain(|member| {
        let path = member.strip_prefix('!').unwrap_or(member);
        let path = path
            .strip_prefix("./")
            .unwrap_or(path)
            .trim_end_matches('/');
        safe_path(path).is_some() && member.len() <= MAX_PATH_BYTES
    });
    if members.len() > MAX_MEMBERS {
        budget.truncated = true;
        members.truncate(MAX_MEMBERS);
    }
    Manifest {
        path,
        kind,
        members,
        sdk,
    }
}

fn declarations(
    kind: ManifestKind,
    path: &str,
    bytes: &[u8],
    sdk: &mut sdk::Sdk,
) -> Option<(ManifestKind, Vec<String>)> {
    use ManifestKind::*;
    match kind {
        Cargo => {
            let value: toml::Table = toml::from_slice(bytes).ok()?;
            sdk::cargo(&value, sdk);
            let Some(workspace) = value.get("workspace").and_then(toml::Value::as_table) else {
                return Some((kind, Vec::new()));
            };
            let members = workspace.get("members").and_then(toml::Value::as_array);
            Some((CargoWorkspace, strings(members, toml::Value::as_str)))
        }
        PackageJson => {
            let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
            if let Some(engines) = value.get("engines").and_then(serde_json::Value::as_object) {
                for (name, requirement) in engines.iter().take(sdk::MAX_SDK_ENTRIES + 1) {
                    sdk::declare(sdk, name, requirement.as_str());
                }
            }
            let Some(workspaces) = value.get("workspaces") else {
                return Some((kind, Vec::new()));
            };
            let members = workspaces
                .as_array()
                .or_else(|| workspaces.get("packages")?.as_array());
            Some((JsWorkspace, strings(members, serde_json::Value::as_str)))
        }
        PnpmWorkspace => Some((kind, pnpm_packages(std::str::from_utf8(bytes).ok()?)?)),
        Composer => {
            let doc: serde_json::Value = serde_json::from_slice(bytes).ok()?;
            sdk::declare(
                sdk,
                "php",
                doc.pointer("/require/php")
                    .and_then(serde_json::Value::as_str),
            );
            Some((kind, Vec::new()))
        }
        Pyproject => {
            let doc: toml::Table = toml::from_slice(bytes).ok()?;
            let value = doc
                .get("project")
                .and_then(|project| project.get("requires-python"));
            sdk::declare(sdk, "requires-python", value.and_then(toml::Value::as_str));
            Some((kind, Vec::new()))
        }
        _ => Some((
            kind,
            sdk::parse(kind, path, std::str::from_utf8(bytes).ok()?, sdk)?,
        )),
    }
}

fn strings<'a, T>(
    values: Option<&'a Vec<T>>,
    get: impl Fn(&'a T) -> Option<&'a str>,
) -> Vec<String> {
    values
        .into_iter()
        .flatten()
        .filter_map(get)
        .map(str::to_owned)
        .collect()
}

// Only the top-level packages sequence is interpreted. Other YAML settings
// are opaque. Reject unsupported YAML constructs in the sequence.
fn pnpm_packages(source: &str) -> Option<Vec<String>> {
    let mut lines = source.lines();
    let Some(value) = lines.find_map(|line| line.strip_prefix("packages:")) else {
        return Some(Vec::new());
    };
    let value = value.trim();
    if let Some(flow) = value
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
    {
        return flow
            .split(',')
            .filter(|item| !item.trim().is_empty())
            .map(yaml_pattern)
            .collect();
    }
    if !(value.is_empty() || value.starts_with('#')) {
        return None;
    }
    let mut members = Vec::new();
    for line in lines {
        let item = line.trim();
        if item.is_empty() || item.starts_with('#') {
            continue;
        }
        if let Some(pattern) = item.strip_prefix("- ") {
            members.push(yaml_pattern(pattern)?);
        } else if line == item {
            break;
        } else {
            return None;
        }
    }
    Some(members)
}

fn yaml_pattern(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(quote) = text.chars().next().filter(|c| matches!(c, '\'' | '"')) {
        let (pattern, suffix) = text[1..].split_once(quote)?;
        let suffix = suffix.trim();
        return (suffix.is_empty() || suffix.starts_with('#')).then(|| pattern.to_owned());
    }
    let pattern = text
        .split_once(" #")
        .map_or(text, |(value, _)| value)
        .trim_end();
    (!pattern.is_empty() && !pattern.starts_with(['&', '*', '!', '|', '>', '[', '{']))
        .then(|| pattern.to_owned())
}
