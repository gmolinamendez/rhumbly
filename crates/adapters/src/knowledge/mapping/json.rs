//! Validate JSON with serde, then walk the original bytes to recover source spans.
use super::Keys;
use serde_json::Value;

pub(super) fn parse(source: &str, keys: &mut Keys<'_, '_>) -> bool {
    if serde_json::from_str::<Value>(source).is_err() {
        return false;
    }
    let mut parser = Parser {
        source,
        cursor: 0,
        parents: Vec::new(),
    };
    parser.value(keys, 0).is_some()
}

struct Parser<'a> {
    source: &'a str,
    cursor: usize,
    parents: Vec<String>,
}

impl Parser<'_> {
    fn next(&mut self) -> Option<u8> {
        let bytes = self.source.as_bytes();
        while bytes.get(self.cursor).is_some_and(u8::is_ascii_whitespace) {
            self.cursor += 1;
        }
        bytes.get(self.cursor).copied()
    }

    fn string(&mut self) -> Option<std::ops::Range<usize>> {
        let start = self.cursor;
        self.cursor += 1;
        let bytes = self.source.as_bytes();
        while let Some(&byte) = bytes.get(self.cursor) {
            self.cursor += 1;
            match byte {
                b'"' => return Some(start..self.cursor),
                b'\\' => self.cursor += 1,
                _ => {}
            }
        }
        None
    }

    fn value(&mut self, keys: &mut Keys<'_, '_>, depth: usize) -> Option<()> {
        if keys.out.expired() {
            return None;
        }
        match self.next()? {
            b'{' | b'[' if !keys.out.depth_allowed(depth + 1) => self.skip_container(),
            b'{' => self.container(keys, depth, b'}'),
            b'[' => self.container(keys, depth, b']'),
            b'"' => self.string().map(|_| ()),
            _ => {
                let bytes = self.source.as_bytes();
                while bytes
                    .get(self.cursor)
                    .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b',' | b'}' | b']'))
                {
                    self.cursor += 1;
                }
                Some(())
            }
        }
    }

    fn container(&mut self, keys: &mut Keys<'_, '_>, depth: usize, close: u8) -> Option<()> {
        self.cursor += 1;
        while self.next()? != close {
            if close == b'}' {
                let span = self.string()?;
                let name: String = serde_json::from_str(self.source.get(span.clone())?).ok()?;
                keys.add(&self.parents, &name, span.start + 1..span.end - 1);
                self.parents.push(name);
                self.next()?;
                self.cursor += 1; // Colon, already validated.
                self.value(keys, depth + 1)?;
                self.parents.pop();
            } else {
                // An array is not a root object and its entries cannot declare an OpenAPI root.
                self.parents.push("[]".to_owned());
                self.value(keys, depth + 1)?;
                self.parents.pop();
            }
            if self.next()? == b',' {
                self.cursor += 1;
            }
        }
        self.cursor += 1;
        Some(())
    }

    fn skip_container(&mut self) -> Option<()> {
        let mut depth = 0usize;
        while let Some(&byte) = self.source.as_bytes().get(self.cursor) {
            match byte {
                b'"' => {
                    self.string()?;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        self.cursor += 1;
                        return Some(());
                    }
                }
                _ => {}
            }
            self.cursor += 1;
        }
        None
    }
}
