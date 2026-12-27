use super::{DependencyGroup, ExtractError, FactKind, Sink, redact};

pub(super) fn extract(source: &str, sink: &mut Sink<'_>) -> Result<(), ExtractError> {
    let replaced = source
        .lines()
        .any(|line| split_comment(line).0.split_whitespace().next() == Some("replace"));
    let mut offset = 0;
    let mut block = None;
    for line in source.split_inclusive('\n') {
        if sink.expired() {
            return Ok(());
        }
        let next = offset + line.len();
        let (code, comment) = split_comment(line);
        let code = code.trim();
        let start = offset + line.len() - line.trim_start().len();
        let range = start..start + code.len();
        offset = next;
        let mut words = code.split_whitespace();
        let Some(first) = words.next() else { continue };
        if first == ")" && words.next().is_none() {
            if block.take().is_none() {
                return Err(ExtractError::Invalid);
            }
        } else if let Some(directive) = block {
            if directive == "require" {
                requirement(first, words, comment, range, sink)?;
            }
        } else if let Some(value) = words.next() {
            match (first, value) {
                (_, "(") if words.next().is_none() => block = Some(first),
                ("module", name) if words.next().is_none() => {
                    sink.add(FactKind::Identity, unquote(name)?, range);
                }
                ("require", name) => requirement(name, words, comment, range, sink)?,
                _ => {}
            }
        } else if matches!(first, "module" | "require") {
            return Err(ExtractError::Invalid);
        }
    }
    if replaced {
        for fact in &mut sink.result.facts {
            if fact.kind == FactKind::Dependency {
                fact.lock_context = Some("replace".to_owned());
            }
        }
    }
    if block.is_some() {
        return Err(ExtractError::Invalid);
    }
    Ok(())
}

fn split_comment(line: &str) -> (&str, &str) {
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if character == '\\' => escaped = true,
            Some(mark) if character == mark => quote = None,
            None if matches!(character, '"' | '`') => quote = Some(character),
            None if character == '/' && line[index..].starts_with("//") => {
                return (&line[..index], &line[index + 2..]);
            }
            _ => {}
        }
    }
    (line, "")
}

fn unquote(word: &str) -> Result<&str, ExtractError> {
    // Module paths and versions have no whitespace or quote characters.
    let value = word
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(word);
    if value.is_empty() || value.contains(['"', '`', '\\']) || value.chars().any(char::is_control) {
        return Err(ExtractError::Invalid);
    }
    Ok(value)
}

fn requirement(
    name: &str,
    mut words: std::str::SplitWhitespace<'_>,
    comment: &str,
    range: std::ops::Range<usize>,
    sink: &mut Sink<'_>,
) -> Result<(), ExtractError> {
    let name = unquote(name)?;
    let version = unquote(words.next().ok_or(ExtractError::Invalid)?)?;
    if words.next().is_some() {
        return Err(ExtractError::Invalid);
    }
    let group = if comment.split_whitespace().next() == Some("indirect") {
        DependencyGroup::Indirect
    } else {
        DependencyGroup::Require
    };
    if let Some(fact) = sink.add(FactKind::Dependency, name, range) {
        fact.dependency_group = Some(group);
        fact.scope = Some(group.as_str());
        fact.version = Some(redact(version));
    }
    Ok(())
}
