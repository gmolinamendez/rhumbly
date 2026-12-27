use super::{
    DependencyGroup, Ecosystem, ExtractError, FactKind, Sink,
    json::{Document, Object, array, field, object, string, text},
    local_reference, redact,
};
use serde_json::value::RawValue;

mod contracts;
mod locks;

pub(super) fn extract(path: &str, source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    let doc = Document::parse(source)?;
    match path.rsplit('/').next() {
        Some("package.json") => npm(&doc, sink),
        Some("composer.json") => composer(&doc, sink),
        Some("composer.lock") => locks::composer(&doc, sink),
        Some("project.assets.json") => locks::assets(&doc, sink),
        Some("packages.lock.json") => locks::dotnet(&doc, sink),
        Some("package-lock.json") => locks::npm(&doc, sink),
        _ => contracts::extract(&doc, sink),
    }
    Ok(())
}

fn identity(doc: &Document<'_>, sink: &mut Sink<'_>) {
    if let Some(raw) = field(&doc.root, "name")
        && let Some(name) = string(raw)
        && let Some(fact) = sink.add(FactKind::Identity, &name, doc.range(raw))
    {
        fact.version = text(&doc.root, "version").as_deref().map(redact);
    }
}

fn dependencies(doc: &Document<'_>, sink: &mut Sink<'_>, key: &str, group: DependencyGroup) {
    let Some(entries) = field(&doc.root, key).and_then(object) else {
        return;
    };
    for (name, raw) in entries {
        if sink.expired() {
            break;
        }
        let Some(version) = string(raw) else { continue };
        let Some(fact) = sink.add(FactKind::Dependency, &name, doc.entry(raw)) else {
            continue;
        };
        fact.scope = Some(match group {
            DependencyGroup::Runtime => "normal",
            _ => group.as_str(),
        });
        fact.dependency_group = Some(group);
        fact.version = Some(redact(&version));
        if fact.ecosystem == Ecosystem::Npm
            && let Some(path) = version.strip_prefix("file:")
        {
            local_reference(fact, path);
        }
    }
}

fn npm(doc: &Document<'_>, sink: &mut Sink<'_>) {
    identity(doc, sink);
    for (key, group) in [
        ("dependencies", DependencyGroup::Runtime),
        ("devDependencies", DependencyGroup::Dev),
        ("peerDependencies", DependencyGroup::Peer),
        ("optionalDependencies", DependencyGroup::Optional),
    ] {
        dependencies(doc, sink, key, group);
    }
    let workspaces = field(&doc.root, "workspaces");
    let patterns = workspaces.and_then(array).or_else(|| {
        let config = object(workspaces?)?;
        array(field(&config, "packages")?)
    });
    for raw in patterns.into_iter().flatten() {
        if sink.expired() {
            break;
        }
        if let Some(name) = string(raw)
            && let Some(fact) = sink.add(FactKind::WorkspaceMember, &name, doc.range(raw))
        {
            local_reference(fact, &name);
        }
    }
}

fn composer(doc: &Document<'_>, sink: &mut Sink<'_>) {
    identity(doc, sink);
    dependencies(doc, sink, "require", DependencyGroup::Runtime);
    dependencies(doc, sink, "require-dev", DependencyGroup::Dev);
    let Some(raw) = field(&doc.root, "repositories") else {
        return;
    };
    if let Some(items) = array(raw) {
        repositories(doc, sink, items);
    } else if let Some(items) = object(raw) {
        repositories(doc, sink, items.into_values());
    }
}

fn repositories<'a>(
    doc: &Document<'_>,
    sink: &mut Sink<'_>,
    items: impl IntoIterator<Item = &'a RawValue>,
) {
    for raw in items {
        if sink.expired() {
            break;
        }
        let Some(repository) = object(raw) else {
            continue;
        };
        let Some(kind) = text(&repository, "type") else {
            continue;
        };
        let scope = match kind.as_str() {
            "path" => "path",
            "vcs" | "git" => "vcs",
            _ => continue,
        };
        if let Some(url) = text(&repository, "url")
            && let Some(fact) = sink.add(FactKind::Repository, &url, doc.range(raw))
        {
            fact.scope = Some(scope);
            if scope == "path" {
                local_reference(fact, &url);
            } else {
                fact.source = Some(redact(&url));
            }
        }
    }
}

fn named_version(package: &Object<'_>, key: &str) -> Option<(String, String)> {
    Some((text(package, "name")?, text(package, key)?))
}
