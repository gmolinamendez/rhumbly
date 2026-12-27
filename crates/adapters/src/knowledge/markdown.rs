use super::{Collector, KnowledgeKind};

pub(super) fn extract(path: &str, source: &str, out: &mut Collector<'_>) {
    out.extractor = "rhumbly.knowledge.markdown/1";
    let adr_path = path.rsplit_once('/').is_some_and(|(dirs, _)| {
        dirs.split('/')
            .any(|part| part.eq_ignore_ascii_case("adr") || part.eq_ignore_ascii_case("decisions"))
    });
    let mut fence = None;
    let mut offset = 0;
    let mut first_heading = true;
    for line in source.split_inclusive('\n') {
        if out.expired() {
            break;
        }
        let trimmed = line.trim_start_matches(' ');
        let start = offset + line.len() - trimmed.len();
        offset += line.len();
        if line.len() - trimmed.len() >= 4
            || trimmed.starts_with('\t')
            || fenced(trimmed, &mut fence)
        {
            continue;
        }
        if let Some(title) = heading(trimmed) {
            let adr_title = title
                .strip_prefix("ADR-")
                .is_some_and(|suffix| suffix.starts_with(|c: char| c.is_ascii_digit()));
            let kind = if adr_title || (first_heading && adr_path) {
                KnowledgeKind::Adr
            } else {
                KnowledgeKind::Heading
            };
            first_heading = false;
            out.emit(kind, title, start..start + trimmed.trim_end().len());
        }
        citations(trimmed, start, out);
    }
    if adr_path && first_heading {
        let name = path.rsplit('/').next().unwrap_or(path);
        out.emit(KnowledgeKind::Adr, name, 0..0);
    }
}

fn fenced(line: &str, fence: &mut Option<(u8, usize)>) -> bool {
    let Some(&marker) = line.as_bytes().first().filter(|b| matches!(b, b'`' | b'~')) else {
        return fence.is_some();
    };
    let width = line.bytes().take_while(|&byte| byte == marker).count();
    match *fence {
        Some((open, length))
            if open == marker && width >= length && line[width..].trim().is_empty() =>
        {
            *fence = None
        }
        Some(_) => {}
        None if width >= 3 => *fence = Some((marker, width)),
        None => return false,
    }
    true
}

fn heading(line: &str) -> Option<&str> {
    let width = line.bytes().take_while(|&byte| byte == b'#').count();
    let rest = line.get(width..)?;
    if !(1..=6).contains(&width) || !rest.starts_with([' ', '\t', '\r', '\n']) {
        return None;
    }
    let title = rest.trim();
    let without_markers = title.trim_end_matches('#');
    let title = if without_markers.ends_with([' ', '\t']) {
        without_markers.trim_end()
    } else {
        title
    };
    (!title.is_empty()).then_some(title)
}

fn citations(mut line: &str, mut offset: usize, out: &mut Collector<'_>) {
    while let Some(start) = line.find('`') {
        if out.expired() {
            break;
        }
        let width = line[start..].bytes().take_while(|&b| b == b'`').count();
        let body_start = start + width;
        if line.as_bytes()[..start]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count()
            % 2
            == 1
        {
            offset += start + 1;
            line = &line[start + 1..];
            continue;
        }
        let Some(end) = closing_ticks(line, body_start, width) else {
            break;
        };
        let body = &line[body_start..end];
        let name = body.trim().strip_suffix("()").unwrap_or(body.trim());
        if symbol_name(name) {
            let name_start = offset + body_start + body.len() - body.trim_start().len();
            out.emit(
                KnowledgeKind::Citation,
                name,
                name_start..name_start + name.len(),
            );
        }
        let consumed = end + width;
        offset += consumed;
        line = &line[consumed..];
    }
}

fn closing_ticks(line: &str, mut cursor: usize, width: usize) -> Option<usize> {
    while let Some(next) = line[cursor..].find('`') {
        let start = cursor + next;
        let run = line[start..].bytes().take_while(|&b| b == b'`').count();
        if run == width {
            return Some(start);
        }
        cursor = start + run;
    }
    None
}

fn symbol_name(name: &str) -> bool {
    let unqualified = name
        .trim_start_matches('\\')
        .replace("::", ".")
        .replace('\\', ".");
    unqualified.split('.').all(|part| {
        part.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && part.chars().all(|c| c.is_alphanumeric() || c == '_')
    })
}
