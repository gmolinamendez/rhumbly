//! Recognizes block maps/sequences and single-line scalar lists. Only adapter-selected
//! structural paths are emitted. Unknown nodes still occupy their indentation scope.
use super::Emitter;
use std::ops::Range;

#[derive(Clone, Copy)]
struct Frame {
    indent: usize,
    allows_sequence: bool,
}

struct Scanner<'source, 'output> {
    frames: Vec<Frame>,
    path: Vec<&'source str>,
    offset: usize,
    skipped_indent: Option<usize>,
    output: &'output mut Emitter,
}

pub(super) fn scan(
    source: &str,
    output: &mut Emitter,
    fact: fn(&[&str], &str, Range<usize>, &mut Emitter),
) {
    let mut scanner = Scanner {
        frames: Vec::new(),
        path: Vec::new(),
        offset: 0,
        skipped_indent: None,
        output,
    };
    for line in source.split_inclusive('\n') {
        if !scanner.output.running() {
            break;
        }
        if !scanner.line(line, fact) {
            scanner.output.truncate();
            break;
        }
    }
}

impl<'source> Scanner<'source, '_> {
    fn line(
        &mut self,
        raw: &'source str,
        fact: fn(&[&str], &str, Range<usize>, &mut Emitter),
    ) -> bool {
        let indent = raw.bytes().take_while(|&byte| byte == b' ').count();
        let start = self.offset + indent;
        self.offset += raw.len();
        if self.skipped_indent.is_some_and(|skipped| indent > skipped) {
            return true;
        }
        let Some(text) = without_comment(raw[indent..].trim_end()) else {
            return false;
        };
        if text.is_empty() || text.starts_with('\t') {
            return true;
        }
        if matches!(text, "---" | "...") && indent == 0 {
            self.frames.clear();
            self.path.clear();
            self.skipped_indent = None;
            return true;
        }
        self.skipped_indent = None;
        let sequence = text == "-" || text.starts_with("- ");
        self.ascend(indent, sequence);
        let range = start..start + text.len();
        if sequence {
            let value = text[1..].trim_start();
            self.push(indent, "", "", range.clone(), fact);
            if let Some((key, value)) = mapping(value) {
                self.push(
                    indent + text.len() - text[1..].trim_start().len(),
                    key,
                    value,
                    range,
                    fact,
                );
            } else if self.skipped_indent.is_none() {
                fact(&self.path, value, range, self.output);
            }
        } else if let Some((key, value)) = mapping(text) {
            self.push(indent, key, value, range, fact);
        } else {
            self.push(indent, "#unknown", text, range, fact);
        }
        true
    }

    fn ascend(&mut self, indent: usize, sequence: bool) {
        while self.frames.last().is_some_and(|frame| {
            frame.indent > indent || frame.indent == indent && !(sequence && frame.allows_sequence)
        }) {
            self.frames.pop();
            self.path.pop();
        }
    }

    fn push(
        &mut self,
        indent: usize,
        key: &'source str,
        value: &'source str,
        range: Range<usize>,
        fact: fn(&[&str], &str, Range<usize>, &mut Emitter),
    ) {
        if self.skipped_indent.is_some() {
            return;
        }
        if self.path.len() >= self.output.max_depth {
            self.output.truncate();
            self.skipped_indent = Some(indent);
            return;
        }
        let allows_sequence = !key.is_empty() && value.is_empty();
        self.frames.push(Frame {
            indent,
            allows_sequence,
        });
        self.path.push(key);
        fact(&self.path, value, range, self.output);
        if value.starts_with(['|', '>']) {
            self.skipped_indent = Some(indent);
        }
    }
}

fn without_comment(text: &str) -> Option<&str> {
    let mut quote = None;
    let mut escape = false;
    let mut whitespace = true;
    let mut flow_depth = 0_usize;
    for (offset, byte) in text.bytes().enumerate() {
        match (quote, byte, escape) {
            (_, _, true) => escape = false,
            (Some(b'"'), b'\\', false) => escape = true,
            (Some(delimiter), byte, false) if delimiter == byte => quote = None,
            (None, b'"' | b'\'', false) if whitespace => quote = Some(byte),
            (None, b'[' | b'{', false) => flow_depth += 1,
            (None, b']' | b'}', false) => flow_depth = flow_depth.saturating_sub(1),
            (None, b'#', false) if whitespace => {
                return (flow_depth == 0).then(|| text[..offset].trim_end());
            }
            _ => {}
        }
        whitespace = byte.is_ascii_whitespace() || b"[,{:".contains(&byte);
    }
    (quote.is_none() && flow_depth == 0).then_some(text)
}

fn mapping(text: &str) -> Option<(&str, &str)> {
    let key_end = if let Some(quote @ ('"' | '\'')) = text.chars().next() {
        text[1..].find(quote)? + 2
    } else {
        text.find(':')?
    };
    let key = literal(text[..key_end].trim_end())?;
    let value = text[key_end..].trim_start().strip_prefix(':')?;
    (value.is_empty() || value.starts_with(char::is_whitespace))
        .then_some((key, value.trim_start()))
}

pub(super) fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub(super) fn literal(text: &str) -> Option<&str> {
    let text = text.trim();
    if let Some(quote @ ('"' | '\'')) = text.chars().next() {
        let inner = text.get(1..)?.strip_suffix(quote)?;
        return (!inner.is_empty() && !inner.contains([quote, '\\'])).then_some(inner);
    }
    (!text.is_empty()
        && !text.starts_with([
            '{', '}', '[', ']', '|', '>', '&', '*', '!', '@', '`', '#', '%',
        ])
        && !text.contains(['"', '\'', '$'])
        && !text.chars().any(char::is_control))
    .then_some(text)
}

pub(super) fn items(text: &str) -> impl Iterator<Item = &str> {
    let list = text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'));
    list.unwrap_or(text)
        .splitn(if list.is_some() { usize::MAX } else { 1 }, ',')
        .filter_map(literal)
}
