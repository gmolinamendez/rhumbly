mod syntax;

use super::{Emitter, active};
use crate::application::AppCategory::{BladeComponent, View, ViewParameter, ViewReference};
use rhumbly_core::Certainty::{Explicit, Inferred};
use std::ops::Range;
use syntax::Scanner;

pub(super) fn scan(path: &str, source: &[u8], output: &mut Emitter) {
    let view = view_path(path).map(|path| path.replace('/', "."));
    if let Some(view) = &view {
        output.emit(0..source.len(), View, view, None, Inferred);
    }
    if let Some(component) = view
        .as_deref()
        .and_then(|view| view.strip_prefix("components."))
        .filter(|name| !name.is_empty())
    {
        output.emit(
            0..source.len(),
            BladeComponent,
            &format!("x-{component}"),
            None,
            Inferred,
        );
    }
    let mut scanner = Scanner {
        source,
        output,
        cursor: 0,
    };
    while scanner.cursor < source.len() && active(scanner.output) {
        if scanner.skip_ignored() {
            continue;
        }
        let start = scanner.cursor;
        match source[start] {
            b'@' if scanner.starts_directive() => directive(&mut scanner, view.as_deref()),
            b'<' if scanner.starts(b"<x-") => component(&mut scanner),
            _ => scanner.cursor += 1,
        }
    }
}

/// Returns the path below `resources/views/`, which may sit in a project subdirectory.
fn view_path(path: &str) -> Option<&str> {
    const ROOT: &str = "resources/views/";
    let path = path.strip_suffix(".blade.php")?;
    let view = path.strip_prefix(ROOT).or_else(|| {
        path.split_once("/resources/views/")
            .map(|(_, below_root)| below_root)
    })?;
    (!view.is_empty()).then_some(view)
}

fn component(scanner: &mut Scanner<'_, '_>) {
    let start = scanner.cursor;
    scanner.cursor += 3;
    let tail = scanner.cursor;
    scanner.consume_while(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':')
    });
    if scanner.cursor > tail
        && scanner
            .current()
            .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>'))
        && let Ok(name) = std::str::from_utf8(&scanner.source[start + 1..scanner.cursor])
        && !matches!(name, "x-dynamic-component" | "x-slot")
        && !name.starts_with("x-slot:")
    {
        scanner.output.emit(
            start..scanner.cursor,
            ViewReference,
            name,
            Some("component"),
            Explicit,
        );
    }
}

fn directive(scanner: &mut Scanner<'_, '_>, view: Option<&str>) {
    let start = scanner.cursor;
    scanner.cursor += 1;
    let escaped = scanner.current() == Some(b'@');
    scanner.cursor += usize::from(escaped);
    let name = scanner.cursor;
    scanner.consume_while(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    let kind = match &scanner.source[name..scanner.cursor] {
        b"extends" => "extends",
        b"include" | b"includeIf" | b"includeFirst" => "include",
        b"includeWhen" | b"includeUnless" => "conditional_include",
        b"props" if view.is_some() => "props",
        _ => return,
    };
    scanner.whitespace();
    if scanner.current() != Some(b'(') {
        return;
    }
    let Some((end, first, second)) = scanner.group() else {
        return;
    };
    if escaped {
        return;
    }
    // Conditional includes take the condition first and the view second.
    let (kind, first) = match (kind, second) {
        ("conditional_include", Some(second)) => ("include", second),
        ("conditional_include", None) => return,
        (kind, _) => (kind, first),
    };
    if let Some(view) = view.filter(|_| kind == "props") {
        props(scanner, view, first);
    } else if let Some(name) = literal(&scanner.source[first]).filter(|name| !name.is_empty()) {
        scanner
            .output
            .emit(start..end, ViewReference, name, Some(kind), Explicit);
    }
}

fn props(scanner: &mut Scanner<'_, '_>, view: &str, range: Range<usize>) {
    let mut list = Scanner {
        source: &scanner.source[..range.end],
        output: scanner.output,
        cursor: range.start,
    };
    list.whitespace();
    if list.current() != Some(b'[') || list.source[list.cursor..].trim_ascii().last() != Some(&b']')
    {
        return;
    }
    if list.output.max_depth < 2 {
        list.output.truncate();
        return;
    }
    list.cursor += 1;
    let entries = prop_entries(&mut list);
    if list.current() != Some(b']') || !list.source[list.cursor + 1..].trim_ascii().is_empty() {
        return;
    }
    for (range, key) in entries {
        if !active(list.output) {
            break;
        }
        list.output.emit(
            range,
            ViewParameter,
            &format!("{view}.{key}"),
            None,
            Explicit,
        );
    }
}

fn prop_entries<'src>(list: &mut Scanner<'src, '_>) -> Vec<(Range<usize>, &'src str)> {
    let mut entries = Vec::new();
    while active(list.output) {
        list.whitespace();
        if matches!(list.current(), None | Some(b']')) {
            break;
        }
        let start = list.cursor;
        let Some(range) = list.segment(b']', 2) else {
            break;
        };
        if let Some(key) = prop_key(&list.source[range]).filter(|key| !key.is_empty()) {
            if entries.len() < list.output.max_facts {
                entries.push((start..list.cursor, key));
            } else {
                list.output.truncate();
            }
        }
        if list.current() != Some(b',') {
            break;
        }
        list.cursor += 1;
    }
    entries
}

fn prop_key(entry: &[u8]) -> Option<&str> {
    let delimiter = *entry.first()?;
    if !matches!(delimiter, b'\'' | b'"') {
        return None;
    }
    let end = entry[1..].iter().position(|byte| *byte == delimiter)? + 2;
    let tail = entry[end..].trim_ascii();
    if !tail.is_empty() && !tail.starts_with(b"=>") {
        return None;
    }
    literal(&entry[..end])
}

fn literal(bytes: &[u8]) -> Option<&str> {
    let bytes = bytes.trim_ascii();
    let first = *bytes.first()?;
    if !matches!(first, b'\'' | b'"') || bytes.len() < 2 || bytes.last() != Some(&first) {
        return None;
    }
    let value = &bytes[1..bytes.len() - 1];
    if value.contains(&first) || value.contains(&b'\\') || first == b'"' && value.contains(&b'$') {
        return None;
    }
    std::str::from_utf8(value).ok()
}
