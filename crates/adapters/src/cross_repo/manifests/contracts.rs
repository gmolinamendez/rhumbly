use super::{
    Document, Ecosystem, FactKind, Object, Sink, array, field, object, redact, string, text,
};
use serde_json::value::RawValue;

pub(super) fn extract(doc: &Document<'_>, sink: &mut Sink<'_>) {
    for raw in field(&doc.root, "services")
        .and_then(array)
        .into_iter()
        .flatten()
    {
        if sink.expired() {
            return;
        }
        let Some(service) = object(raw) else { continue };
        let Some(name_raw) = field(&service, "name") else {
            continue;
        };
        let Some(name) = string(name_raw) else {
            continue;
        };
        sink.add(FactKind::Service, &name, doc.range(name_raw));
        binding(doc, sink, &name, raw, &service);
        for raw in field(&service, "bindings")
            .and_then(array)
            .into_iter()
            .flatten()
        {
            if sink.expired() {
                return;
            }
            if let Some(fields) = object(raw) {
                binding(doc, sink, &name, raw, &fields);
            }
        }
        for raw in field(&service, "contracts")
            .and_then(array)
            .into_iter()
            .flatten()
        {
            if sink.expired() {
                return;
            }
            contract(doc, sink, &name, raw);
        }
    }
}

fn binding(
    doc: &Document<'_>,
    sink: &mut Sink<'_>,
    name: &str,
    raw: &RawValue,
    fields: &Object<'_>,
) {
    let package = text(fields, "package");
    let repo = text(fields, "repo");
    if (repo.is_some() || package.is_some())
        && let Some(fact) = sink.add(FactKind::Binding, name, doc.range(raw))
    {
        fact.source = repo.as_deref().map(redact);
        fact.package = package.as_deref().map(redact);
        fact.binding_ecosystem = match text(fields, "ecosystem").as_deref() {
            Some("cargo") => Some(Ecosystem::Cargo),
            Some("composer") => Some(Ecosystem::Composer),
            Some("dotnet") => Some(Ecosystem::Dotnet),
            Some("npm") => Some(Ecosystem::Npm),
            Some("go") => Some(Ecosystem::Go),
            Some("python") => Some(Ecosystem::Python),
            _ => None,
        };
    }
}

fn contract(doc: &Document<'_>, sink: &mut Sink<'_>, name: &str, raw: &RawValue) {
    let Some(fields) = object(raw) else { return };
    let Some(kind) = text(&fields, "kind")
        .filter(|kind| matches!(kind.as_str(), "openapi" | "protobuf" | "graphql"))
    else {
        return;
    };
    let path = text(&fields, "path");
    let id = text(&fields, "id");
    if (path.is_some() || id.is_some())
        && let Some(fact) = sink.add(FactKind::Contract, name, doc.range(raw))
    {
        fact.contract_kind = Some(kind);
        fact.contract_id = id.as_deref().map(redact);
        fact.local_path = path.as_deref().map(redact);
    }
}
