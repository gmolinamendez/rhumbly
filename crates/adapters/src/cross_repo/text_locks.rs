//! Literal lockfile records only. No YAML tags, aliases, or interpolation.
use super::{FactKind, Sink, redact};
use std::ops::Range;

fn lines(source: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    source.split_inclusive('\n').scan(0, |offset, line| {
        let start = *offset;
        *offset += line.len();
        let line = line.trim_end();
        Some((start..start + line.len(), line))
    })
}

pub(super) fn go(source: &str, sink: &mut Sink<'_>) {
    for (range, line) in lines(source) {
        if sink.expired() {
            break;
        }
        let mut parts = line.split_ascii_whitespace();
        if let (Some(name), Some(version), Some(hash), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && hash.starts_with("h1:")
            && hash.len() > 3
            && !version.ends_with("/go.mod")
            && let Some(fact) = locked(sink, name, version, range)
        {
            fact.checksum_present = Some(true);
        }
    }
}

pub(super) fn pnpm(source: &str, sink: &mut Sink<'_>) {
    pnpm_importers(source, sink);
    let mut packages = false;
    for (range, line) in lines(source) {
        if sink.expired() {
            break;
        }
        if line.is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            packages = line == "packages:";
            continue;
        }
        if !packages {
            continue;
        }
        let Some(key) = line.strip_prefix("  ").filter(|key| !key.starts_with(' ')) else {
            continue;
        };
        if let Some(key) = key.strip_suffix(':').and_then(scalar)
            && let Some((name, version)) = pnpm_package(key)
        {
            locked(sink, name, version, range);
        }
    }
}

// Modern pnpm records pair the declared specifier with the selected version
// per importer. Package records are retained separately for transitive entries.
fn pnpm_importers(source: &str, sink: &mut Sink<'_>) {
    let mut importers = false;
    let mut importer = "";
    let mut dependency_group = false;
    let mut root_group = false;
    let mut entry = None;
    for (range, line) in lines(source) {
        if sink.expired() {
            return;
        }
        let text = line.trim_start_matches(' ');
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        match line.len() - text.len() {
            0 => {
                importers = text == "importers:";
                root_group = is_dependency_group(text);
                importer = if root_group { "." } else { "" };
                dependency_group = root_group;
                entry = None;
            }
            2 if root_group => {
                entry = text
                    .strip_suffix(':')
                    .and_then(scalar)
                    .map(|name| (range.start, name, None));
            }
            4 if root_group => {
                update_pnpm_entry(text, range.end, importer, &mut entry, sink);
            }
            2 if importers => {
                importer = text.strip_suffix(':').and_then(scalar).unwrap_or_default();
                if importer.len() > super::MAX_FIELD_BYTES
                    || importer != "." && rhumbly_core::RelativePath::new(importer).is_err()
                {
                    importer = "";
                }
                dependency_group = false;
                entry = None;
            }
            4 if !importer.is_empty() => {
                dependency_group = is_dependency_group(text);
                entry = None;
            }
            6 if dependency_group => {
                entry = text
                    .strip_suffix(':')
                    .and_then(scalar)
                    .map(|name| (range.start, name, None));
            }
            8 if dependency_group => update_pnpm_entry(text, range.end, importer, &mut entry, sink),
            _ => {}
        }
    }
}

fn is_dependency_group(text: &str) -> bool {
    matches!(
        text,
        "dependencies:" | "devDependencies:" | "optionalDependencies:"
    )
}

fn update_pnpm_entry<'source>(
    text: &'source str,
    end: usize,
    importer: &str,
    entry: &mut Option<(usize, &'source str, Option<&'source str>)>,
    sink: &mut Sink<'_>,
) {
    if let Some(value) = text.strip_prefix("specifier: ").and_then(scalar) {
        if let Some((_, _, selector)) = entry {
            *selector = Some(value);
        }
    } else if let Some(version) = text.strip_prefix("version: ").and_then(scalar)
        && let Some((start, name, Some(selector))) = entry.take()
        && let Some(version) = version.split('(').next()
        && let Some(fact) = locked(sink, name, version, start..end)
    {
        fact.lock_selector = Some(redact(selector));
        fact.lock_context = Some(importer.to_owned());
    }
}

fn pnpm_package(key: &str) -> Option<(&str, &str)> {
    let key = key.trim_start_matches('/');
    let base = key.split('(').next()?;
    let offset = usize::from(base.starts_with('@'));
    let (name, version) = base.get(offset..)?.find('@').map_or_else(
        || base.rsplit_once('/'),
        |index| Some((&base[..index + offset], &base[index + offset + 1..])),
    )?;
    Some((name, version.split('_').next()?))
}

pub(super) fn yarn(source: &str, sink: &mut Sink<'_>) {
    let mut entry = None;
    for (range, line) in lines(source) {
        if sink.expired() {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            entry = line
                .strip_suffix(':')
                .and_then(yarn_selector)
                .map(|(name, selector)| (range.start, name, selector));
        } else if let Some(raw) = line
            .strip_prefix("  version ")
            .or_else(|| line.strip_prefix("  version: "))
            && let Some((start, name, selector)) = entry.take()
            && let Some(version) = scalar(raw)
            && let Some(fact) = locked(sink, name, version, start..range.end)
        {
            fact.lock_selector = selector.map(redact);
        }
    }
}

fn yarn_selector(header: &str) -> Option<(&str, Option<&str>)> {
    let raw = header.trim_start_matches(['"', '\'']);
    let offset = usize::from(raw.starts_with('@'));
    let end = raw.get(offset..)?.find('@')? + offset;
    let name = &raw[..end];
    let descriptor = &raw[end + 1..];
    // Yarn Berry link/workspace/patch locators are not registry versions.
    if ["workspace:", "link:", "portal:", "patch:", "file:"]
        .iter()
        .any(|scheme| descriptor.starts_with(scheme))
    {
        return None;
    }
    let selector = (!descriptor.contains(',')).then(|| {
        let descriptor = descriptor.trim_end_matches(['"', '\'']);
        descriptor.strip_prefix("npm:").unwrap_or(descriptor)
    });
    valid_name(name).then_some((name, selector))
}

fn scalar(value: &str) -> Option<&str> {
    let value = value.trim();
    if let Some(quote) = value.chars().next().filter(|ch| matches!(ch, '\'' | '"')) {
        let literal = value[1..].strip_suffix(quote)?;
        return (!literal.contains([quote, '\\'])).then_some(literal);
    }
    (!value.starts_with(['&', '*', '!', '[', '{', '|', '>']) && !value.contains(" #"))
        .then_some(value)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'@' | b'.' | b'/' | b'_' | b'-' | b'!' | b'~')
        })
}

fn locked<'a>(
    sink: &'a mut Sink<'_>,
    name: &str,
    version: &str,
    range: Range<usize>,
) -> Option<&'a mut super::Fact> {
    if !valid_name(name)
        || !version
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'v')
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
    {
        return None;
    }
    let fact = sink.add(FactKind::Locked, name, range)?;
    fact.version = Some(redact(version));
    Some(fact)
}
