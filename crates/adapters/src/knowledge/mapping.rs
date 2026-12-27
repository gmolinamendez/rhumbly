mod json;
mod toml;
mod yaml;

use super::{Collector, KnowledgeKind as Kind};
use std::ops::Range;

struct Key {
    parts: Vec<String>,
    range: Range<usize>,
}

struct Keys<'a, 'b> {
    out: &'a mut Collector<'b>,
    keys: Vec<Key>,
    openapi: bool,
}

impl Keys<'_, '_> {
    fn add(&mut self, parents: &[String], name: &str, range: Range<usize>) {
        self.openapi |= parents.is_empty() && matches!(name, "openapi" | "swagger");
        // Keep memory bounded even when a single mapping contains very many keys.
        if self.keys.len() >= 8192
            || name.len() > 1024
            || parents.iter().map(|part| part.len() + 1).sum::<usize>() + name.len() > 1024
        {
            self.out.result.partial = true;
            return;
        }
        let mut parts = parents.to_vec();
        parts.push(name.to_owned());
        self.keys.push(Key { parts, range });
    }
}

pub(super) fn extract(source: &str, format: &str, out: &mut Collector<'_>) {
    let mut keys = Keys {
        out,
        keys: Vec::new(),
        openapi: false,
    };
    let valid = match format {
        "toml" => toml::parse(source, &mut keys),
        "json" => json::parse(source, &mut keys),
        _ if source.trim_start().starts_with(['{', '['])
            && serde_json::from_str::<serde_json::Value>(source).is_ok() =>
        {
            json::parse(source, &mut keys)
        }
        _ => yaml::parse(source, &mut keys),
    };
    if !valid || keys.out.expired() {
        keys.out.result.partial = true;
        return;
    }
    if format != "toml" && keys.openapi {
        keys.out.extractor = "rhumbly.knowledge.openapi/1";
        for key in keys.keys {
            openapi(key, keys.out);
        }
    } else {
        keys.out.extractor = "rhumbly.knowledge.config/1";
        for key in keys.keys {
            if !key.parts.iter().any(|part| sensitive(part)) {
                keys.out
                    .emit(Kind::ConfigKey, &key.parts.join("."), key.range);
            }
        }
    }
}

fn sensitive(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    [
        "secret",
        "token",
        "password",
        "passwd",
        "passphrase",
        "apikey",
        "privatekey",
        "accesskey",
        "signingkey",
        "encryptionkey",
        "masterkey",
        "sessionkey",
        "sshkey",
        "credential",
        "auth",
        "bearer",
        "jwt",
        "connectionstring",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

fn openapi(key: Key, out: &mut Collector<'_>) {
    let parts: Vec<_> = key.parts.iter().map(String::as_str).collect();
    match parts.as_slice() {
        ["paths", path] if path.starts_with('/') => out.emit(Kind::ApiPath, path, key.range),
        ["paths", path, method]
            if path.starts_with('/')
                && matches!(
                    *method,
                    "get"
                        | "put"
                        | "post"
                        | "delete"
                        | "options"
                        | "head"
                        | "patch"
                        | "trace"
                        | "query"
                ) =>
        {
            out.emit(
                Kind::ApiOperation,
                &format!("{} {path}", method.to_ascii_uppercase()),
                key.range,
            );
        }
        ["components", "schemas", name] | ["definitions", name] => {
            out.emit(Kind::Schema, name, key.range)
        }
        _ => {}
    }
}
