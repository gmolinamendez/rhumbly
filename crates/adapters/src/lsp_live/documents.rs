//! Canonical grounding shared by live document requests.

use super::{
    LIVE_LSP_EXTRACTOR, LspLocation, LspRange, encoding::lsp_range_to_byte_range,
    external::GroundedUri,
};
use rhumbly_core::{ByteRange, Certainty, RelativePath};

pub(super) struct LoadedSource {
    pub(super) text: String,
    pub(super) hash: String,
}

impl LoadedSource {
    pub(super) fn new(text: String) -> Self {
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        Self { text, hash }
    }

    pub(super) fn location(&self, path: RelativePath, range: LspRange) -> Option<LspLocation> {
        let byte_range = lsp_range_to_byte_range(&self.text, range)?;
        let (line, column) = self.coordinates(range, byte_range)?;
        Some(LspLocation {
            path: Some(path),
            external_path: None,
            external: false,
            byte_range,
            file_hash: self.hash.clone(),
            line,
            column,
            extractor: LIVE_LSP_EXTRACTOR,
            certainty: Certainty::VerifiedStatic,
        })
    }

    pub(super) fn external_location(
        &self,
        external_path: String,
        range: LspRange,
    ) -> Option<LspLocation> {
        let byte_range = lsp_range_to_byte_range(&self.text, range)?;
        let (line, column) = self.coordinates(range, byte_range)?;
        Some(LspLocation {
            path: None,
            external_path: Some(external_path),
            external: true,
            byte_range,
            file_hash: self.hash.clone(),
            line,
            column,
            extractor: LIVE_LSP_EXTRACTOR,
            certainty: Certainty::VerifiedStatic,
        })
    }

    pub(super) fn target_location(
        &self,
        target: &GroundedUri,
        range: LspRange,
    ) -> Option<LspLocation> {
        match target {
            GroundedUri::Workspace(path) => self.location(path.clone(), range),
            GroundedUri::External(path) => {
                let text = path.to_str()?.to_owned();
                self.external_location(text, range)
            }
        }
    }

    fn coordinates(&self, range: LspRange, byte_range: ByteRange) -> Option<(usize, usize)> {
        let start = usize::try_from(byte_range.start()).ok()?;
        let prefix = self.text.get(..start)?;
        let column = prefix.rsplit(['\r', '\n']).next()?.chars().count() + 1;
        let line = usize::try_from(range.start.line).ok()?.checked_add(1)?;
        Some((line, column))
    }
}

pub(super) fn bounded_text(text: &str, limit: usize) -> String {
    text.trim()
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .scan(0, |bytes, ch| {
            *bytes += ch.len_utf8();
            (*bytes <= limit).then_some(ch)
        })
        .collect()
}

#[derive(serde::Serialize)]
pub(super) struct RangeOutput {
    start: u64,
    end: u64,
}

impl From<&ByteRange> for RangeOutput {
    fn from(range: &ByteRange) -> Self {
        Self {
            start: range.start(),
            end: range.end(),
        }
    }
}

pub(super) fn serialize_range<S: serde::Serializer>(
    range: &ByteRange,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&RangeOutput::from(range), serializer)
}

pub(super) fn serialize_optional_range<S: serde::Serializer>(
    range: &Option<ByteRange>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&range.as_ref().map(RangeOutput::from), serializer)
}
