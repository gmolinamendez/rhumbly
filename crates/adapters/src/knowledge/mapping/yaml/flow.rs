//! Single-line YAML flow mappings and sequences.
use super::{Keys, mapping_entry, quoted};

pub(super) fn parse(
    text: &str,
    offset: usize,
    parents: Vec<String>,
    keys: &mut Keys<'_, '_>,
) -> bool {
    let mut flow = Flow {
        text,
        tail: text,
        offset,
        parents,
    };
    flow.value(keys, 0).is_some()
        && (flow.tail.trim_start().is_empty() || flow.tail.trim_start().starts_with('#'))
}

struct Flow<'a> {
    text: &'a str,
    tail: &'a str,
    offset: usize,
    parents: Vec<String>,
}

impl Flow<'_> {
    fn value(&mut self, keys: &mut Keys<'_, '_>, depth: usize) -> Option<()> {
        if keys.out.expired() {
            return None;
        }
        self.tail = self.tail.trim_start_matches([' ', '\t']);
        if depth >= 64 {
            return None;
        }
        match self.tail.as_bytes().first()? {
            b'{' => self.collection(keys, depth, true),
            b'[' => self.collection(keys, depth, false),
            b'"' | b'\'' => {
                self.tail = quoted(self.tail)?.1;
                Some(())
            }
            b'!' | b'&' | b'?' | b'#' => None,
            _ => {
                let end = self.tail.find([',', ']', '}', '\n', '\r'])?;
                let scalar = &self.tail[..end];
                if scalar.contains(['{', '[']) || scalar.contains(" #") || scalar.contains(": ") {
                    return None;
                }
                self.tail = &self.tail[end..];
                Some(())
            }
        }
    }

    fn collection(&mut self, keys: &mut Keys<'_, '_>, depth: usize, map: bool) -> Option<()> {
        self.tail = &self.tail[1..];
        let close = if map { '}' } else { ']' };
        loop {
            self.tail = self.tail.trim_start_matches([' ', '\t']);
            if let Some(rest) = self.tail.strip_prefix(close) {
                self.tail = rest;
                return Some(());
            }
            if map {
                let start = self.offset + self.text.len() - self.tail.len();
                let (name, width, value) = mapping_entry(self.tail, true)?;
                if keys.out.depth_allowed(self.parents.len() + 1) {
                    keys.add(&self.parents, &name, start..start + width);
                }
                self.tail = value;
                self.parents.push(name);
            } else {
                self.parents.push("[]".to_owned());
            }
            self.value(keys, depth + 1)?;
            self.parents.pop();
            self.tail = self.tail.trim_start_matches([' ', '\t']);
            if let Some(rest) = self.tail.strip_prefix(',') {
                self.tail = rest;
            } else {
                self.tail = self.tail.strip_prefix(close)?;
                return Some(());
            }
        }
    }
}
