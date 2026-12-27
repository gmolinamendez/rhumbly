use crate::output::{search::RangeFields, symbols::ProvenanceFields};
use rhumbly_core::RelativePath;
use rhumbly_search::calls::TextReference;
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct TextFields<'a> {
    path: &'a RelativePath,
    language: &'static str,
    line: u64,
    column: u64,
    byte_range: RangeFields,
    syntax_filtered: bool,
    provenance: ProvenanceFields<'a>,
}

impl<'a> From<&'a TextReference> for TextFields<'a> {
    fn from(hit: &'a TextReference) -> Self {
        Self {
            path: &hit.path,
            language: hit.language.as_str(),
            line: hit.line,
            column: hit.column,
            byte_range: RangeFields {
                start: hit.range.start(),
                end: hit.range.end(),
            },
            syntax_filtered: hit.syntax_filtered,
            provenance: ProvenanceFields::from(&hit.provenance),
        }
    }
}
