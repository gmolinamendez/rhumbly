use super::ExtractError;
use serde_json::value::RawValue;
use std::{collections::BTreeMap, ops::Range};

pub(super) type Object<'a> = BTreeMap<String, &'a RawValue>;

pub(super) fn object(raw: &RawValue) -> Option<Object<'_>> {
    serde_json::from_str(raw.get()).ok()
}

pub(super) fn array(raw: &RawValue) -> Option<Vec<&RawValue>> {
    serde_json::from_str(raw.get()).ok()
}

pub(super) fn string(raw: &RawValue) -> Option<String> {
    serde_json::from_str(raw.get()).ok()
}

pub(super) fn field<'a>(object: &Object<'a>, key: &str) -> Option<&'a RawValue> {
    object.get(key).copied()
}

pub(super) fn text(object: &Object<'_>, key: &str) -> Option<String> {
    string(field(object, key)?)
}

pub(super) struct Document<'a> {
    source: &'a str,
    pub(super) root: Object<'a>,
}

impl<'a> Document<'a> {
    pub(super) fn parse(source: &'a str) -> Result<Self, ExtractError> {
        let root = serde_json::from_str(source.trim_start_matches('\u{feff}'))
            .map_err(|_| ExtractError::Invalid)?;
        Ok(Self { source, root })
    }

    pub(super) fn range(&self, raw: &RawValue) -> Range<usize> {
        // RawValue borrows its exact source token, including quotes and escapes.
        let start = raw.get().as_ptr() as usize - self.source.as_ptr() as usize;
        start..start + raw.get().len()
    }

    pub(super) fn entry(&self, raw: &RawValue) -> Range<usize> {
        let range = self.range(raw);
        let Some(key) = self.source[..range.start].trim_end().strip_suffix(':') else {
            return range;
        };
        let key = key.trim_end();
        let Some(body) = key.strip_suffix('"') else {
            return range;
        };
        for (offset, _) in body.match_indices('"').rev() {
            let escapes = body[..offset]
                .bytes()
                .rev()
                .take_while(|&byte| byte == b'\\')
                .count();
            if escapes % 2 == 0 {
                return offset..range.end;
            }
        }
        range
    }
}
