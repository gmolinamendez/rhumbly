use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Language {
    Graphql,
    Protobuf,
    Sql,
}

pub(super) struct Token<'a> {
    pub text: &'a str,
    pub range: Range<usize>,
    pub identifier: bool,
}

pub(super) struct Tokens<'a> {
    source: &'a str,
    offset: usize,
    language: Language,
}

impl<'a> Tokens<'a> {
    pub fn new(source: &'a str, language: Language) -> Self {
        Self {
            source,
            offset: 0,
            language,
        }
    }

    fn comment(&self, text: &str) -> Option<usize> {
        let line = match self.language {
            Language::Graphql => text.starts_with('#'),
            Language::Protobuf => text.starts_with("//"),
            Language::Sql => text.starts_with("--"),
        };
        if line {
            return Some(text.find('\n').unwrap_or(text.len()));
        }
        if self.language != Language::Graphql && text.starts_with("/*") {
            return Some(block_comment(text, self.language == Language::Sql));
        }
        None
    }

    fn quoted(&self, text: &str) -> Option<(usize, bool)> {
        let first = text.as_bytes().first().copied()?;
        let sql = self.language == Language::Sql;
        if sql && first == b'$' {
            let end = text[1..].find('$')? + 1;
            if text[1..end]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                let delimiter = &text[..=end];
                return Some((
                    text[end + 1..]
                        .find(delimiter)
                        .map_or(text.len(), |close| close + 2 * delimiter.len()),
                    false,
                ));
            }
        }
        if self.language == Language::Graphql && text.starts_with("\"\"\"") {
            return Some((block_string(text), false));
        }
        let identifier = sql && matches!(first, b'"' | b'`' | b'[');
        if !identifier && !matches!(first, b'\'' | b'"') {
            return None;
        }
        let close = if first == b'[' { b']' } else { first };
        let (end, closed) = quoted_end(text, close);
        Some((end, identifier && closed))
    }
}

fn quoted_end(text: &str, close: u8) -> (usize, bool) {
    let bytes = text.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == close && bytes.get(index + 1) == Some(&close) => index += 2,
            byte if byte == close => return (index + 1, true),
            _ => index += 1,
        }
    }
    (bytes.len(), false)
}

fn block_string(text: &str) -> usize {
    let mut cursor = 3;
    while let Some(index) = text[cursor..].find("\"\"\"") {
        let at = cursor + index;
        cursor = at + 3;
        if text.as_bytes().get(at - 1) != Some(&b'\\') {
            return cursor;
        }
    }
    text.len()
}

fn block_comment(text: &str, nested: bool) -> usize {
    let mut depth = 1usize;
    let mut index = 2;
    while let Some(pair) = text.as_bytes().get(index..index + 2) {
        match pair {
            b"/*" if nested => {
                depth += 1;
                index += 2;
            }
            b"*/" => {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return index;
                }
            }
            _ => index += 1,
        }
    }
    text.len()
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let text = &self.source[self.offset..];
            let trimmed = text.trim_start();
            self.offset += text.len() - trimmed.len();
            let first = trimmed.chars().next()?;
            if let Some(len) = self.comment(trimmed) {
                self.offset += len;
                continue;
            }
            let word = first.is_alphabetic() || first == '_';
            let (len, identifier) = self.quoted(trimmed).unwrap_or_else(|| {
                let len = if word {
                    trimmed
                        .find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                        .unwrap_or(trimmed.len())
                } else {
                    first.len_utf8()
                };
                (len, word)
            });
            let start = self.offset;
            self.offset += len;
            return Some(Token {
                text: &trimmed[..len],
                range: start..self.offset,
                identifier,
            });
        }
    }
}
