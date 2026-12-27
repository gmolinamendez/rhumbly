use super::{Emitter, active};
use std::ops::Range;

pub(super) struct Scanner<'src, 'out> {
    pub source: &'src [u8],
    pub output: &'out mut Emitter,
    pub cursor: usize,
}

impl Scanner<'_, '_> {
    pub fn current(&self) -> Option<u8> {
        self.source.get(self.cursor).copied()
    }

    pub fn starts(&self, token: &[u8]) -> bool {
        self.source
            .get(self.cursor..)
            .is_some_and(|tail| tail.starts_with(token))
    }

    pub fn consume_while(&mut self, predicate: impl Fn(u8) -> bool) {
        while self.current().is_some_and(&predicate) && active(self.output) {
            self.cursor += 1;
        }
    }

    pub fn whitespace(&mut self) {
        self.consume_while(|byte| byte.is_ascii_whitespace());
    }

    /// Moves past `end`. A construct left open hides the rest of the file, so the
    /// result is then marked incomplete.
    fn through(&mut self, end: &[u8]) {
        while self.current().is_some() && active(self.output) {
            if self.starts(end) {
                self.cursor += end.len();
                return;
            }
            self.cursor += 1;
        }
        self.output.truncate();
    }

    fn keyword(&self, token: &[u8]) -> bool {
        self.starts(token)
            && self
                .source
                .get(self.cursor + token.len())
                .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
    }

    pub fn skip_ignored(&mut self) -> bool {
        for (open, close) in [(b"{{--".as_slice(), b"--}}".as_slice()), (b"<!--", b"-->")] {
            if self.starts(open) {
                self.cursor += open.len();
                self.through(close);
                return true;
            }
        }
        if self.keyword(b"@verbatim") && self.starts_directive() {
            self.cursor += b"@verbatim".len();
            while self.current().is_some() && active(self.output) {
                if self.keyword(b"@endverbatim") {
                    self.cursor += b"@endverbatim".len();
                    return true;
                }
                self.cursor += 1;
            }
            self.output.truncate();
            return true;
        }
        if self.starts(b"<?php") || self.starts(b"<?=") {
            self.cursor += if self.starts(b"<?php") { 5 } else { 3 };
            self.php_block(b"?>");
            return true;
        }
        if self.keyword(b"@php") && self.starts_directive() {
            return self.php_directive();
        }
        false
    }

    /// Blade ignores an `@` inside a word, such as an email address.
    pub fn starts_directive(&self) -> bool {
        self.cursor
            .checked_sub(1)
            .and_then(|previous| self.source.get(previous))
            .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
    }

    fn php_directive(&mut self) -> bool {
        self.cursor += b"@php".len();
        self.whitespace();
        if self.current() == Some(b'(') {
            self.group();
        } else {
            self.php_block(b"@endphp");
        }
        true
    }

    fn php_block(&mut self, end: &[u8]) {
        while let Some(byte) = self.current().filter(|_| active(self.output)) {
            if (end == b"?>" && self.starts(end)) || (end != b"?>" && self.keyword(end)) {
                self.cursor += end.len();
                return;
            }
            match byte {
                b'\'' | b'"' | b'`' => self.quoted(byte),
                b'/' if self.starts(b"/*") => {
                    self.cursor += 2;
                    self.through(b"*/");
                }
                b'/' if self.starts(b"//") => self.line_comment(end),
                b'#' if !self.starts(b"#[") => self.line_comment(end),
                b'<' if self.starts(b"<<<") => self.heredoc(),
                _ => self.cursor += 1,
            }
        }
        // PHP allows the closing `?>` to be omitted at the end of a file.
        if end != b"?>" {
            self.output.truncate();
        }
    }

    fn heredoc(&mut self) {
        self.cursor += 3;
        self.consume_while(|byte| matches!(byte, b' ' | b'\t'));
        let quote = self.current().filter(|byte| matches!(byte, b'\'' | b'"'));
        self.cursor += usize::from(quote.is_some());
        let start = self.cursor;
        self.consume_while(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        let label = &self.source[start..self.cursor];
        if label.is_empty() {
            return;
        }
        while self.current().is_some() && active(self.output) {
            self.through(b"\n");
            self.consume_while(|byte| matches!(byte, b' ' | b'\t'));
            if self.keyword(label) {
                self.cursor += label.len();
                break;
            }
        }
    }

    fn line_comment(&mut self, end: &[u8]) {
        while self
            .current()
            .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
            && active(self.output)
            && !(end == b"?>" && self.starts(end))
        {
            self.cursor += 1;
        }
    }

    fn quoted(&mut self, delimiter: u8) {
        self.cursor += 1;
        while let Some(byte) = self.current().filter(|_| active(self.output)) {
            self.cursor += 1;
            if byte == delimiter {
                break;
            }
            if byte == b'\\' && self.current().is_some() {
                self.cursor += 1;
            }
        }
    }

    /// Returns the end of a parenthesized list and its first two arguments.
    pub fn group(&mut self) -> Option<(usize, Range<usize>, Option<Range<usize>>)> {
        if self.output.max_depth == 0 {
            self.output.truncate();
            self.cursor = self.source.len();
            return None;
        }
        self.cursor += 1;
        let arguments = self.arguments();
        if arguments.is_none() {
            self.output.truncate();
        }
        arguments
    }

    fn arguments(&mut self) -> Option<(usize, Range<usize>, Option<Range<usize>>)> {
        let first = self.segment(b')', 1)?;
        let mut second = None;
        while self.current() == Some(b',') {
            self.cursor += 1;
            let argument = self.segment(b')', 1)?;
            second.get_or_insert(argument);
        }
        self.cursor += 1;
        Some((self.cursor, first, second))
    }

    // Return a top-level argument or array entry while treating quoted bytes
    // and nested expressions as opaque.
    pub fn segment(&mut self, close: u8, depth: usize) -> Option<Range<usize>> {
        let start = self.cursor;
        let mut stack = Vec::new();
        while let Some(byte) = self.current().filter(|_| active(self.output)) {
            match byte {
                b'\'' | b'"' | b'`' => {
                    self.quoted(byte);
                    continue;
                }
                b'/' if self.starts(b"/*") => {
                    self.cursor += 2;
                    self.through(b"*/");
                    continue;
                }
                b'/' if self.starts(b"//") => {
                    self.line_comment(b"");
                    continue;
                }
                b'#' if !self.starts(b"#[") => {
                    self.line_comment(b"");
                    continue;
                }
                b',' | b')' | b']' | b'}' if stack.is_empty() => {
                    return (byte == b',' || byte == close).then_some(start..self.cursor);
                }
                b'(' | b'[' | b'{' => {
                    if depth + stack.len() >= self.output.max_depth {
                        self.output.truncate();
                        self.cursor = self.source.len();
                        return None;
                    }
                    stack.push(match byte {
                        b'(' => b')',
                        b'[' => b']',
                        _ => b'}',
                    });
                }
                b')' | b']' | b'}' if stack.pop() != Some(byte) => return None,
                _ => {}
            }
            self.cursor += 1;
        }
        None
    }
}
