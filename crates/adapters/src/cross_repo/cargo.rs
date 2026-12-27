use super::{DependencyGroup, ExtractError, FactKind, Sink, local_reference, redact};
use toml_edit::{Document, Item, TableLike};

pub(super) fn extract(path: &str, source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    let document = Document::parse(source).map_err(|_| ExtractError::Invalid)?;
    let root = document.as_table();
    if path.ends_with("Cargo.lock") {
        if let Some(packages) = root.get("package").and_then(Item::as_array_of_tables) {
            for package in packages {
                if sink.expired() {
                    break;
                }
                let Some(version) = string(package, "version") else {
                    continue;
                };
                if let Some(fact) = identity(package, FactKind::Locked, sink) {
                    fact.version = Some(redact(version));
                    fact.source = string(package, "source").map(redact);
                    fact.source_present = Some(package.contains_key("source"));
                    fact.checksum_present = Some(package.contains_key("checksum"));
                    if fact.source.is_none() {
                        fact.lock_edges = package
                            .get("dependencies")
                            .and_then(Item::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(toml_edit::Value::as_str)
                            .filter(|value| value.len() <= super::MAX_FIELD_BYTES)
                            .take(256)
                            .map(str::to_owned)
                            .collect();
                    }
                }
            }
        }
        return Ok(());
    }
    if let Some(package) = root.get("package").and_then(Item::as_table_like) {
        identity(package, FactKind::Identity, sink);
    }
    if let Some(workspace) = root.get("workspace").and_then(Item::as_table_like) {
        members(workspace, sink);
        dependencies(workspace, "dependencies", "workspace", sink);
    }
    for (key, scope) in [
        ("dependencies", "normal"),
        ("dev-dependencies", "dev"),
        ("build-dependencies", "build"),
    ] {
        dependencies(root, key, scope, sink);
        if let Some(targets) = root.get("target").and_then(Item::as_table_like) {
            for (_, target) in targets.iter() {
                if sink.expired() {
                    break;
                }
                if let Some(target) = target.as_table_like() {
                    dependencies(target, key, scope, sink);
                }
            }
        }
    }
    Ok(())
}

fn string<'a>(table: &'a dyn TableLike, key: &str) -> Option<&'a str> {
    table.get(key)?.as_str()
}

fn identity<'a, 'b>(
    package: &dyn TableLike,
    kind: FactKind,
    sink: &'a mut Sink<'b>,
) -> Option<&'a mut super::Fact> {
    let item = package.get("name")?;
    let fact = sink.add(kind, item.as_str()?, item.span()?)?;
    fact.version = string(package, "version").map(redact);
    Some(fact)
}

fn members(workspace: &dyn TableLike, sink: &mut Sink<'_>) {
    let Some(members) = workspace.get("members").and_then(Item::as_array) else {
        return;
    };
    for member in members {
        if sink.expired() {
            break;
        }
        if let (Some(name), Some(range)) = (member.as_str(), member.span())
            && let Some(fact) = sink.add(FactKind::WorkspaceMember, name, range)
        {
            local_reference(fact, name);
        }
    }
}

fn dependencies(table: &dyn TableLike, key: &str, scope: &'static str, sink: &mut Sink<'_>) {
    let Some(dependencies) = table.get(key).and_then(Item::as_table_like) else {
        return;
    };
    for (name, value) in dependencies.iter() {
        if sink.expired() {
            break;
        }
        let Some(key_span) = dependencies.key(name).and_then(toml_edit::Key::span) else {
            continue;
        };
        let end = value
            .span()
            .map_or(key_span.end, |span| span.end.max(key_span.end));
        let Some(fact) = sink.add(FactKind::Dependency, name, key_span.start..end) else {
            continue;
        };
        fact.scope = Some(scope);
        fact.dependency_group = Some(match key {
            "dev-dependencies" => DependencyGroup::Dev,
            "build-dependencies" => DependencyGroup::Build,
            _ => DependencyGroup::Runtime,
        });
        fact.version = value.as_str().map(redact);
        if let Some(fields) = value.as_table_like() {
            fact.version = string(fields, "version").map(redact);
            fact.package = string(fields, "package").map(redact);
            if fields.get("optional").and_then(Item::as_bool) == Some(true) {
                fact.dependency_group = Some(DependencyGroup::Optional);
            }
            fact.source = string(fields, "git").map(redact);
            if let Some(path) = string(fields, "path") {
                local_reference(fact, path);
            }
        }
    }
}
