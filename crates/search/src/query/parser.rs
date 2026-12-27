use super::pattern::{MAX_ALIAS_BYTES, MAX_FILTER_BYTES, ParseError};

pub(super) struct Parser<'a> {
    pub(super) input: &'a str,
    pub(super) rest: &'a str,
}

impl<'a> Parser<'a> {
    pub(super) fn error(&self, expected: &'static str) -> ParseError {
        ParseError::Syntax {
            offset: self.input.len() - self.rest.len(),
            expected,
        }
    }

    pub(super) fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            return true;
        }
        false
    }

    pub(super) fn require(&mut self, token: &'static str) -> Result<(), ParseError> {
        self.eat(token)
            .then_some(())
            .ok_or_else(|| self.error(token))
    }

    pub(super) fn identifier(&mut self) -> Result<&'a str, ParseError> {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        let (name, rest) = self.rest.split_at(end);
        if !name
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
            || name.len() > MAX_ALIAS_BYTES
        {
            return Err(self.error("an ASCII identifier of at most 32 bytes"));
        }
        self.rest = rest;
        Ok(name)
    }

    pub(super) fn peek_keyword(&self, keyword: &str) -> bool {
        let rest = self.rest.trim_start();
        let Some(prefix) = rest.get(..keyword.len()) else {
            return false;
        };
        let tail = &rest[keyword.len()..];
        prefix.eq_ignore_ascii_case(keyword)
            && !tail
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    }

    pub(super) fn keyword(&mut self, keyword: &str) -> bool {
        let rest = self.rest.trim_start();
        let Some(prefix) = rest.get(..keyword.len()) else {
            return false;
        };
        let tail = &rest[keyword.len()..];
        if !prefix.eq_ignore_ascii_case(keyword)
            || tail
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            return false;
        }
        self.rest = tail;
        true
    }

    pub(super) fn require_keyword(&mut self, keyword: &'static str) -> Result<(), ParseError> {
        self.keyword(keyword)
            .then_some(())
            .ok_or_else(|| self.error(keyword))
    }

    pub(super) fn number(&mut self) -> Result<usize, ParseError> {
        self.rest = self.rest.trim_start();
        let end = self.rest.bytes().take_while(u8::is_ascii_digit).count();
        let value = self.rest[..end]
            .parse()
            .map_err(|_| self.error("a bounded integer"))?;
        self.rest = &self.rest[end..];
        Ok(value)
    }

    pub(super) fn signed_integer(&mut self) -> Result<i64, ParseError> {
        self.rest = self.rest.trim_start();
        let sign = usize::from(self.rest.starts_with('-'));
        let digits = self.rest[sign..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        if digits == 0 {
            return Err(self.error("an integer literal"));
        }
        let end = sign + digits;
        let value = self.rest[..end]
            .parse()
            .map_err(|_| self.error("a 64-bit integer literal"))?;
        self.rest = &self.rest[end..];
        Ok(value)
    }

    pub(super) fn string(&mut self) -> Result<String, ParseError> {
        self.rest = self.rest.trim_start();
        let value = if self.eat("'") {
            self.single_quoted()?
        } else {
            let mut values = serde_json::Deserializer::from_str(self.rest).into_iter::<String>();
            let value = values
                .next()
                .and_then(Result::ok)
                .ok_or_else(|| self.error("a quoted string"))?;
            self.rest = &self.rest[values.byte_offset()..];
            value
        };
        if value.len() > MAX_FILTER_BYTES || value.chars().any(char::is_control) {
            return Err(self.error("a string of at most 256 bytes without control characters"));
        }
        Ok(value)
    }

    fn single_quoted(&mut self) -> Result<String, ParseError> {
        let mut value = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((index, character)) = chars.next() {
            match character {
                '\'' => {
                    self.rest = &self.rest[index + 1..];
                    return Ok(value);
                }
                '\\' => match chars.next() {
                    Some((_, escaped @ ('\'' | '\\'))) => value.push(escaped),
                    _ => return Err(self.error("an escaped quote or backslash")),
                },
                _ => value.push(character),
            }
        }
        Err(self.error("a closing quote"))
    }
}
