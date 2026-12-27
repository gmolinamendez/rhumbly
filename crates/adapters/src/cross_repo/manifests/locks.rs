use super::{Document, FactKind, Sink, array, field, named_version, object, redact, text};
use serde_json::value::RawValue;

pub(super) fn composer(doc: &Document<'_>, sink: &mut Sink<'_>) {
    for (key, scope) in [("packages", "normal"), ("packages-dev", "dev")] {
        for raw in field(&doc.root, key).and_then(array).into_iter().flatten() {
            if sink.expired() {
                return;
            }
            if let Some((name, version)) =
                object(raw).and_then(|item| named_version(&item, "version"))
                && let Some(fact) = sink.add(FactKind::Locked, &name, doc.range(raw))
            {
                fact.version = Some(redact(&version));
                fact.scope = Some(scope);
            }
        }
    }
}

pub(super) fn dotnet(doc: &Document<'_>, sink: &mut Sink<'_>) {
    let Some(frameworks) = field(&doc.root, "dependencies").and_then(object) else {
        return;
    };
    for framework in frameworks.into_values().filter_map(object) {
        for (name, raw) in framework {
            if sink.expired() {
                return;
            }
            if let Some(entry) = object(raw)
                && let Some(version) = text(&entry, "resolved")
                && let Some(fact) = locked(doc, sink, &name, &version, raw)
                && text(&entry, "type").as_deref() == Some("Direct")
            {
                fact.lock_selector = text(&entry, "requested").as_deref().map(redact);
            }
        }
    }
}

pub(super) fn npm(doc: &Document<'_>, sink: &mut Sink<'_>) {
    if let Some(packages) = field(&doc.root, "packages").and_then(object) {
        let root = field(&packages, "").and_then(object);
        let groups: Vec<_> = [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ]
        .into_iter()
        .filter_map(|group| object(field(root.as_ref()?, group)?))
        .collect();
        for (location, raw) in packages {
            if sink.expired() {
                break;
            }
            let Some(item) = object(raw) else { continue };
            if let Some(version) = text(&item, "version")
                && let Some(name) =
                    text(&item, "name").or_else(|| npm_name(&location).map(str::to_owned))
                && let Some(fact) = locked(doc, sink, &name, &version, raw)
                && location.strip_prefix("node_modules/") == Some(name.as_str())
            {
                fact.lock_selector = groups
                    .iter()
                    .find_map(|group| text(group, &name))
                    .as_deref()
                    .map(redact);
            }
        }
    } else if let Some(dependencies) = field(&doc.root, "dependencies") {
        npm_legacy(doc, sink, dependencies, 0);
    }
}

fn npm_name(location: &str) -> Option<&str> {
    location
        .rsplit_once("/node_modules/")
        .map(|(_, name)| name)
        .or_else(|| location.strip_prefix("node_modules/"))
}

fn npm_legacy(doc: &Document<'_>, sink: &mut Sink<'_>, dependencies: &RawValue, depth: usize) {
    if depth == 32 {
        sink.result.truncated = true;
        return;
    }
    for (name, raw) in object(dependencies).into_iter().flatten() {
        if sink.expired() {
            return;
        }
        let Some(item) = object(raw) else { continue };
        if let Some(version) = text(&item, "version") {
            locked(doc, sink, &name, &version, raw);
        }
        if let Some(nested) = field(&item, "dependencies") {
            npm_legacy(doc, sink, nested, depth + 1);
        }
    }
}

fn locked<'a>(
    doc: &Document<'_>,
    sink: &'a mut Sink<'_>,
    name: &str,
    version: &str,
    raw: &RawValue,
) -> Option<&'a mut super::super::Fact> {
    let fact = sink.add(FactKind::Locked, name, doc.entry(raw))?;
    fact.version = Some(redact(version));
    Some(fact)
}

pub(super) fn assets(doc: &Document<'_>, sink: &mut Sink<'_>) {
    let project = field(&doc.root, "project").and_then(object);
    let project_name = project.as_ref().and_then(|project| {
        let restore = object(field(project, "restore")?)?;
        let path = text(&restore, "projectPath")?;
        let name = path.rsplit(['/', '\\']).next()?;
        let name = name.strip_suffix(".csproj")?;
        Some(redact(name))
    });
    let requested = asset_requirements(project.as_ref());
    for (key, raw) in field(&doc.root, "libraries")
        .and_then(object)
        .into_iter()
        .flatten()
    {
        if sink.expired() {
            break;
        }
        if object(raw)
            .and_then(|entry| text(&entry, "type"))
            .as_deref()
            == Some("package")
            && let Some((name, version)) = key.rsplit_once('/')
            && let Some(fact) = locked(doc, sink, name, version, raw)
        {
            fact.lock_context = project_name.clone();
            fact.lock_selector = requested
                .get(&name.to_ascii_lowercase())
                .and_then(Clone::clone);
        }
    }
}

fn asset_requirements(
    project: Option<&super::Object<'_>>,
) -> std::collections::BTreeMap<String, Option<String>> {
    let mut requirements = std::collections::BTreeMap::new();
    let Some(frameworks) = project.and_then(|project| object(field(project, "frameworks")?)) else {
        return requirements;
    };
    for framework in frameworks.into_values().filter_map(object) {
        for (name, raw) in field(&framework, "dependencies")
            .and_then(object)
            .into_iter()
            .flatten()
        {
            if let Some(version) = object(raw).and_then(|dep| text(&dep, "version")) {
                let version = Some(redact(&version));
                requirements
                    .entry(name.to_ascii_lowercase())
                    .and_modify(|current| {
                        if *current != version {
                            *current = None;
                        }
                    })
                    .or_insert(version);
            }
        }
    }
    requirements
}
