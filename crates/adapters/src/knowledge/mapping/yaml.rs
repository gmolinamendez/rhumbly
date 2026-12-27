//! Recognize block mappings without resolving aliases, tags, or scalar values.
mod flow;

use super::Keys;

struct Parent {
    indent: usize,
    name: String,
}

pub(super) fn parse(source: &str, keys: &mut Keys<'_, '_>) -> bool {
    if source.trim_start().starts_with(['{', '[']) {
        return flow::parse(
            source.trim_start(),
            source.len() - source.trim_start().len(),
            Vec::new(),
            keys,
        );
    }
    let mut parents: Vec<Parent> = Vec::new();
    let mut offset = 0;
    let mut scalar = None;
    let mut document_started = false;
    for line in source.split_inclusive('\n') {
        if keys.out.expired() {
            return false;
        }
        let start = offset;
        offset += line.len();
        let text = line.trim_start_matches(' ');
        let indent = line.len() - text.len();
        if text.trim().is_empty() || text.starts_with('#') {
            continue;
        }
        if scalar.is_some_and(|parent_indent| indent > parent_indent) {
            continue;
        }
        scalar = None;
        if indent == 0 && text.trim_end() == "---" && !document_started {
            continue;
        }
        if indent == 0 && text.trim_end() == "..." {
            break;
        }
        document_started = true;
        let sequence = text.starts_with("- ");
        while parents.last().is_some_and(|parent| {
            parent.indent > indent
                || (parent.indent == indent && (!sequence || parent.name == "[]"))
        }) {
            parents.pop();
        }
        if !line_keys(text, indent, start, &mut parents, &mut scalar, keys) {
            return false;
        }
    }
    true
}

fn line_keys(
    mut text: &str,
    mut indent: usize,
    start: usize,
    parents: &mut Vec<Parent>,
    scalar: &mut Option<usize>,
    keys: &mut Keys<'_, '_>,
) -> bool {
    if let Some(entry) = text.strip_prefix("- ") {
        parents.push(Parent {
            indent,
            name: "[]".to_owned(),
        });
        let entry = entry.trim_start_matches(' ');
        indent += text.len() - entry.len();
        text = entry;
    }
    let Some((name, width, value)) = mapping_entry(text, false) else {
        if text.starts_with(['{', '[']) {
            let path = parents.iter().map(|parent| parent.name.clone()).collect();
            return flow::parse(text, start + indent, path, keys);
        }
        // An unsupported construct may have continuations that resemble keys.
        // Fail closed instead of interpreting those bytes as declarations.
        return parents.last().is_some_and(|parent| parent.name == "[]")
            && scalar_value(text, indent, scalar);
    };
    if keys.out.depth_allowed(parents.len() + 1) {
        let path: Vec<_> = parents.iter().map(|parent| parent.name.clone()).collect();
        keys.add(&path, &name, start + indent..start + indent + width);
    }
    let value_offset = start + indent + text.len() - value.trim_start().len();
    let value = value.trim_start();
    if value.starts_with(['{', '[']) {
        let mut path: Vec<_> = parents.iter().map(|parent| parent.name.clone()).collect();
        path.push(name);
        flow::parse(value, value_offset, path, keys)
    } else if value.is_empty() || value.starts_with('#') {
        parents.push(Parent { indent, name });
        true
    } else {
        scalar_value(value, indent, scalar)
    }
}

fn scalar_value(value: &str, indent: usize, scalar: &mut Option<usize>) -> bool {
    match value.as_bytes().first() {
        Some(b'"' | b'\'') => quoted(value).is_some_and(|(_, rest)| {
            rest.trim_start().is_empty() || rest.trim_start().starts_with('#')
        }),
        Some(b'&' | b'!' | b'%' | b'?' | b'\t') => false,
        _ => {
            *scalar = Some(indent);
            true
        }
    }
}

fn mapping_entry(text: &str, flow: bool) -> Option<(String, usize, &str)> {
    let (name, rest) = if text.starts_with(['"', '\'']) {
        quoted(text)?
    } else {
        let colon = text
            .match_indices(':')
            .find(|(index, _)| {
                text.as_bytes().get(index + 1).is_none_or(|byte| {
                    byte.is_ascii_whitespace()
                        || (flow && matches!(byte, b',' | b'}' | b']' | b'[' | b'{'))
                })
            })?
            .0;
        let name = text[..colon].trim_end();
        if name.is_empty()
            || (flow && name.contains([',', '[', ']', '{', '}']))
            || name.starts_with(['[', '{', '&', '*', '?', '!', '%', '|', '>', '@', '`', '\t'])
        {
            return None;
        }
        (name.to_owned(), &text[colon..])
    };
    let width = text.len() - rest.len();
    if text[..width].contains(['\r', '\n']) {
        return None;
    }
    let value = rest.trim_start_matches(' ').strip_prefix(':')?;
    if !flow && !value.is_empty() && !value.starts_with(char::is_whitespace) {
        return None;
    }
    Some((name, width, value))
}

fn quoted(text: &str) -> Option<(String, &str)> {
    let quote = *text.as_bytes().first()?;
    let bytes = text.as_bytes();
    let mut index = 1;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'\\' if quote == b'"' => index += 2,
            b'\'' if quote == b'\'' && bytes.get(index + 1) == Some(&quote) => index += 2,
            byte if byte == quote => {
                let name = if quote == b'"' {
                    serde_json::from_str(text.get(..=index)?).ok()?
                } else {
                    text.get(1..index)?.replace("''", "'")
                };
                return Some((name, text.get(index + 1..)?));
            }
            _ => index += 1,
        }
    }
    None
}
