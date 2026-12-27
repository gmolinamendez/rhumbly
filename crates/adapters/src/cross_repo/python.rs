use super::{DependencyGroup, ExtractError, FactKind, Sink, local_reference, redact};
use std::ops::Range;
use toml_edit::{Document, Item, TableLike};

pub(super) fn extract(path: &str, source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    match path.rsplit('/').next() {
        Some("pyproject.toml") => extract_pyproject(source, sink),
        Some("poetry.lock" | "uv.lock") => extract_lock(source, sink),
        _ => {
            extract_requirements(source, sink);
            Ok(())
        }
    }
}

fn extract_lock(source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    let document = Document::parse(source).map_err(|_| ExtractError::Invalid)?;
    for package in document
        .as_table()
        .get("package")
        .and_then(Item::as_array_of_tables)
        .into_iter()
        .flatten()
    {
        if sink.expired() {
            break;
        }
        if let (Some(name), Some(version), Some(range)) = (
            package.get("name").and_then(Item::as_str),
            package.get("version").and_then(Item::as_str),
            package.span(),
        ) && let Some(fact) = sink.add(FactKind::Locked, name, range)
        {
            fact.version = Some(redact(version));
        }
    }
    Ok(())
}

fn extract_pyproject(source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    let document = Document::parse(source).map_err(|_| ExtractError::Invalid)?;
    let root = document.as_table();

    if let Some(project) = root.get("project").and_then(Item::as_table_like) {
        add_identity(project, sink);
        if let Some(deps) = project.get("dependencies").and_then(Item::as_array) {
            extract_pep508_array(deps, DependencyGroup::Runtime, sink);
        }
        if let Some(opt) = project
            .get("optional-dependencies")
            .and_then(Item::as_table_like)
        {
            for (_, items) in opt.iter() {
                if sink.expired() {
                    break;
                }
                if let Some(array) = items.as_array() {
                    extract_pep508_array(array, DependencyGroup::Optional, sink);
                }
            }
        }
    }

    if let Some(poetry) = root
        .get("tool")
        .and_then(Item::as_table_like)
        .and_then(|tool| tool.get("poetry"))
        .and_then(Item::as_table_like)
    {
        if !root.contains_key("project") {
            add_identity(poetry, sink);
        }
        poetry_deps(poetry, "dependencies", DependencyGroup::Runtime, true, sink);
        poetry_deps(
            poetry,
            "dev-dependencies",
            DependencyGroup::Dev,
            false,
            sink,
        );
        if let Some(groups) = poetry.get("group").and_then(Item::as_table_like) {
            for (group_name, group_item) in groups.iter() {
                if sink.expired() {
                    break;
                }
                let group = if matches!(group_name, "dev" | "test" | "tests") {
                    DependencyGroup::Dev
                } else {
                    DependencyGroup::Optional
                };
                if let Some(table) = group_item.as_table_like() {
                    poetry_deps(table, "dependencies", group, false, sink);
                }
            }
        }
    }

    Ok(())
}

fn add_identity(table: &dyn TableLike, sink: &mut Sink<'_>) {
    let Some(item) = table.get("name") else {
        return;
    };
    let (Some(name), Some(range)) = (item.as_str(), item.span()) else {
        return;
    };
    if let Some(fact) = sink.add(FactKind::Identity, name, range) {
        fact.version = table.get("version").and_then(Item::as_str).map(redact);
    }
}

fn extract_pep508_array(array: &toml_edit::Array, group: DependencyGroup, sink: &mut Sink<'_>) {
    for item in array {
        if sink.expired() {
            break;
        }
        if let (Some(spec), Some(range)) = (item.as_str(), item.span()) {
            add_pep508(spec, range, group, false, sink);
        }
    }
}

fn poetry_deps(
    table: &dyn TableLike,
    key: &str,
    default_group: DependencyGroup,
    skip_python: bool,
    sink: &mut Sink<'_>,
) {
    let Some(deps) = table.get(key).and_then(Item::as_table_like) else {
        return;
    };
    for (name, value) in deps.iter() {
        if sink.expired() {
            break;
        }
        if skip_python && name.eq_ignore_ascii_case("python") {
            continue;
        }
        let Some(key_span) = deps.key(name).and_then(toml_edit::Key::span) else {
            continue;
        };
        let end = value
            .span()
            .map_or(key_span.end, |span| span.end.max(key_span.end));
        let Some(fact) = sink.add(FactKind::Dependency, name, key_span.start..end) else {
            continue;
        };
        let mut group = default_group;
        fact.version = value.as_str().map(redact);
        if let Some(fields) = value.as_table_like() {
            fact.version = fields.get("version").and_then(Item::as_str).map(redact);
            if fields.get("optional").and_then(Item::as_bool) == Some(true) {
                group = DependencyGroup::Optional;
            }
            if let Some(git) = fields.get("git").and_then(Item::as_str) {
                fact.source = Some(redact(git));
            }
            if let Some(path) = fields.get("path").and_then(Item::as_str) {
                local_reference(fact, path);
            }
        }
        fact.dependency_group = Some(group);
        fact.scope = Some(group.as_str());
    }
}

fn extract_requirements(source: &str, sink: &mut Sink<'_>) {
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        if sink.expired() {
            return;
        }
        let line_len = line.len();
        let without_nl = line.trim_end_matches(['\r', '\n']);
        let code = strip_comment(without_nl);
        let leading = code.len() - code.trim_start().len();
        let trimmed = code.trim();
        let range = (offset + leading)..(offset + leading + trimmed.len());
        offset += line_len;
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        let spec = trimmed.trim_end_matches('\\').trim();
        if !spec.is_empty() {
            add_pep508(spec, range, DependencyGroup::Runtime, true, sink);
        }
    }
}

fn strip_comment(line: &str) -> &str {
    for (idx, ch) in line.char_indices() {
        if ch == '#'
            && (idx == 0
                || line[..idx].ends_with(char::is_whitespace)
                || !line[..idx].contains("://"))
        {
            return &line[..idx];
        }
    }
    line
}

fn add_pep508(
    spec: &str,
    range: Range<usize>,
    group: DependencyGroup,
    in_requirements: bool,
    sink: &mut Sink<'_>,
) {
    let head = spec.split(';').next().unwrap_or(spec).trim();
    let head = strip_inline_options(head);
    let name_len = head
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        .count();
    if name_len == 0 {
        return;
    }
    let name = &head[..name_len];
    let mut rest = head[name_len..].trim_start();
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let Some(close) = after_bracket.find(']') else {
            return;
        };
        rest = after_bracket[close + 1..].trim_start();
    }
    if !rest.is_empty() && !rest.starts_with(['@', '=', '<', '>', '!', '~']) {
        return;
    }
    let pin = in_requirements
        .then(|| rest.strip_prefix("=="))
        .flatten()
        .filter(|value| {
            !value.is_empty()
                && value.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+' | b'!')
                })
                && value.as_bytes().first().is_some_and(u8::is_ascii_digit)
        });
    if let Some(pin) = pin
        && let Some(locked) = sink.add(FactKind::Locked, name, range.clone())
    {
        locked.version = Some(redact(pin));
    }
    let Some(fact) = sink.add(FactKind::Dependency, name, range) else {
        return;
    };
    fact.dependency_group = Some(group);
    fact.scope = Some(group.as_str());
    if let Some(url) = rest.strip_prefix('@') {
        let url = url.trim();
        if let Some(path) = url.strip_prefix("file://") {
            local_reference(fact, path);
        } else if !url.is_empty() {
            fact.source = Some(redact(url));
        }
    } else if !rest.is_empty() {
        fact.version = Some(redact(rest));
    }
}

fn strip_inline_options(head: &str) -> &str {
    for marker in [" --", "\t--"] {
        if let Some(pos) = head.find(marker) {
            return head[..pos].trim_end();
        }
    }
    head
}
