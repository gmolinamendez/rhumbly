use super::ManifestKind;
use crate::project_xml::{Reader, visit_properties};
use std::collections::BTreeMap;

pub(super) type Sdk = BTreeMap<String, String>;
pub(super) const MAX_SDK_ENTRIES: usize = 256;

pub(super) fn declare(sdk: &mut Sdk, name: &str, value: Option<&str>) {
    if let Some(value) = value {
        sdk.insert(name.to_owned(), value.to_owned());
    }
}

pub(super) fn cargo(doc: &toml::Table, sdk: &mut Sdk) {
    let package = doc.get("package");
    let defaults = doc.get("workspace").and_then(|root| root.get("package"));
    for key in ["edition", "rust-version"] {
        let value = package
            .and_then(|item| item.get(key))
            .and_then(toml::Value::as_str)
            .or_else(|| defaults?.get(key)?.as_str());
        declare(sdk, key, value);
    }
}

pub(super) fn parse(
    kind: ManifestKind,
    path: &str,
    source: &str,
    sdk: &mut Sdk,
) -> Option<Vec<String>> {
    use ManifestKind::*;
    match kind {
        GoModule | GoWorkspace => Some(go(source, kind == GoWorkspace, sdk)),
        DotnetSolution
            if path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("slnx")) =>
        {
            solution_xml(source)
        }
        DotnetSolution => Some(solution(source)),
        DotnetProject => {
            visit_properties(source, |name, value, _| {
                if matches!(name, "TargetFramework" | "TargetFrameworks") {
                    declare(sdk, name, Some(value));
                }
            })
            .ok()?;
            Some(Vec::new())
        }
        _ => None,
    }
}

fn go(source: &str, workspace: bool, sdk: &mut Sdk) -> Vec<String> {
    let mut members = Vec::new();
    let mut block = None;
    for line in source.lines() {
        let line = go_without_comment(line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(directive) = block {
            if line == ")" {
                block = None;
            } else if workspace && directive == "use" && members.len() <= super::MAX_MEMBERS {
                members.extend(unquote_go(line));
            }
            continue;
        }
        let Some((key, value)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim();
        match key {
            _ if value == "(" => block = Some(key),
            "use" if workspace && members.len() <= super::MAX_MEMBERS => {
                members.extend(unquote_go(value))
            }
            "go" | "toolchain" => declare(sdk, key, Some(value)),
            "module" if !workspace => declare(sdk, key, unquote_go(value).as_deref()),
            _ => {}
        }
    }
    members
}

fn go_without_comment(line: &str) -> &str {
    let mut quote = None;
    let mut chars = line.char_indices().peekable();
    while let Some((offset, ch)) = chars.next() {
        match quote {
            Some('"') if ch == '\\' => {
                chars.next();
            }
            Some(end) if ch == end => quote = None,
            None if matches!(ch, '"' | '`') => quote = Some(ch),
            None if ch == '/' && chars.peek().is_some_and(|(_, next)| *next == '/') => {
                return &line[..offset];
            }
            _ => {}
        }
    }
    line
}

fn unquote_go(value: &str) -> Option<String> {
    if value.starts_with('"') {
        serde_json::from_str(value).ok()
    } else if value.starts_with('`') {
        Some(value.strip_prefix('`')?.strip_suffix('`')?.to_owned())
    } else {
        (!value.contains(char::is_whitespace)).then(|| value.to_owned())
    }
}

fn solution(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| {
            let (_, fields) = line.trim().strip_prefix("Project(")?.split_once(" = ")?;
            let mut fields = fields.strip_prefix('"')?.split('"');
            fields.next()?;
            if fields.next()?.trim() != "," {
                return None;
            }
            project_path(fields.next()?)
        })
        .take(super::MAX_MEMBERS + 1)
        .collect()
}

fn solution_xml(source: &str) -> Option<Vec<String>> {
    let mut reader = Reader::new(source);
    let mut stack = Vec::new();
    let mut members = Vec::new();
    while let Some(tag) = reader.next_tag().ok()? {
        if tag.closing {
            if stack.pop()? != tag.name {
                return None;
            }
        } else {
            if tag.name == "Project"
                && stack.first() == Some(&"Solution")
                && members.len() <= super::MAX_MEMBERS
            {
                members.extend(tag.attr("Path").and_then(project_path));
            }
            if !tag.empty {
                if stack.len() == 32 {
                    return None;
                }
                stack.push(tag.name);
            }
        }
    }
    stack.is_empty().then_some(members)
}

fn project_path(path: &str) -> Option<String> {
    path.rsplit_once('.')?
        .1
        .eq_ignore_ascii_case("csproj")
        .then(|| path.replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn static_project_parsers_stay_within_source_size(source in ".{0,2048}") {
            for (kind, path) in [
                (ManifestKind::DotnetSolution, "p.sln"),
                (ManifestKind::DotnetSolution, "p.slnx"),
                (ManifestKind::DotnetProject, "p.csproj"),
                (ManifestKind::GoWorkspace, "go.work"),
                (ManifestKind::GoModule, "go.mod"),
            ] {
                let mut sdk = Sdk::new();
                let members = parse(kind, path, &source, &mut sdk).unwrap_or_default();
                prop_assert!(members.iter().map(String::len).sum::<usize>() <= source.len());
                prop_assert!(sdk.values().map(String::len).sum::<usize>() <= source.len());
            }
        }
    }
}
