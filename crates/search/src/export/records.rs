use rhumbly_core::{ByteRange, Certainty, ContentHash, Language, RelativePath};
use rhumbly_store::{ExportDetail, ExportFact, FileRecord};
use serde::Serialize;

/// File metadata, a syntactic definition or an observed call site.
#[derive(Serialize)]
pub struct ExportRecord {
    path: RelativePath,
    file_hash: Option<String>,
    language: Option<&'static str>,
    #[serde(flatten)]
    detail: Detail,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Detail {
    File {
        size: u64,
    },
    Symbol {
        id: String,
        qualified_name: String,
        #[serde(flatten)]
        evidence: Evidence,
    },
    Reference {
        name: String,
        enclosing_symbol: Option<String>,
        #[serde(flatten)]
        evidence: Evidence,
    },
}

#[derive(Serialize)]
struct Evidence {
    kind: String,
    extractor: String,
    certainty: Certainty,
    range: Range,
}

#[derive(Serialize)]
struct Range {
    start: u64,
    end: u64,
}

impl From<ByteRange> for Range {
    fn from(range: ByteRange) -> Self {
        Self {
            start: range.start(),
            end: range.end(),
        }
    }
}

impl ExportRecord {
    pub(super) fn file(file: &FileRecord, language: Option<Language>) -> Self {
        Self {
            path: file.path.clone(),
            file_hash: file.content_hash.map(|hash| hash.to_string()),
            language: language.map(Language::as_str),
            detail: Detail::File { size: file.size },
        }
    }

    pub(super) fn fact(
        path: &RelativePath,
        hash: ContentHash,
        language: Language,
        fact: ExportFact,
    ) -> Self {
        let id = |ordinal| {
            format!(
                "{}:{path}:{}:{ordinal}",
                path.as_str().len(),
                fact.extractor
            )
        };
        let evidence = Evidence {
            kind: fact.kind,
            extractor: fact.extractor.clone(),
            certainty: Certainty::Explicit,
            range: fact.range.into(),
        };
        let detail = match fact.detail {
            ExportDetail::Symbol { ordinal, container } => Detail::Symbol {
                id: id(ordinal),
                qualified_name: match container {
                    Some(container) => format!("{container}.{}", fact.name),
                    None => fact.name,
                },
                evidence,
            },
            ExportDetail::Reference { enclosing_ordinal } => Detail::Reference {
                name: fact.name,
                enclosing_symbol: enclosing_ordinal.map(id),
                evidence,
            },
        };
        Self {
            path: path.clone(),
            file_hash: Some(hash.to_string()),
            language: Some(language.as_str()),
            detail,
        }
    }
}
