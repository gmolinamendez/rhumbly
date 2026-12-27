use super::ContextSelection;
use crate::output::{search::RangeFields, search::SkippedFields};
use rhumbly_context::{
    ChannelStats, ContextItem, ContextReport, Evidence, Omission, TOKEN_ESTIMATE_METHOD, Term,
    token_estimate,
};
use rhumbly_core::{Freshness, Revision};
use rhumbly_index::GenerationId;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub(super) struct ContextFields<'a> {
    snapshot: SnapshotFields<'a>,
    task: TaskFields<'a>,
    items: Vec<ItemFields<'a>>,
    omissions: Vec<OmissionFields<'a>>,
    truncation: TruncationFields<'a>,
    budget: BudgetFields,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<BTreeMap<&'static str, ChannelFields>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skipped: Option<SkippedFields<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<CoverageFields>,
}

impl<'a> ContextFields<'a> {
    pub(super) fn new(
        budget: usize,
        report: &'a ContextReport,
        selection: &'a ContextSelection<'a>,
    ) -> Self {
        Self {
            snapshot: SnapshotFields {
                generation: report.generation,
                revision: report.revision.as_ref(),
                freshness: report.freshness,
                verification: "emitted_items",
                partial_reasons: &report.partial_reasons,
            },
            task: TaskFields {
                text_bytes: report.text_bytes,
                terms: if selection.include_task_terms {
                    report.terms.iter().take(4).map(TermFields::from).collect()
                } else {
                    Vec::new()
                },
                terms_capped: report.terms_capped
                    || report.terms.len() > 4
                    || !selection.include_task_terms,
            },
            items: selection.items.iter().map(ItemFields::from).collect(),
            omissions: selection
                .omissions
                .iter()
                .map(OmissionFields::from)
                .collect(),
            truncation: TruncationFields {
                truncated: selection.truncation.reason.is_some(),
                metadata_reduced: !selection.include_channels
                    || !selection.include_task_terms
                    || !selection.include_diagnostics,
                reason: selection.truncation.reason,
                reasons: &selection.truncation.reasons,
                omitted_units: selection.truncation.omitted_units,
                omitted_total: selection.truncation.omitted_units,
                omitted_by_reason: &selection.truncation.omitted_by_reason,
                omitted_is_lower_bound: selection.truncation.omitted_is_lower_bound,
            },
            budget: BudgetFields {
                unit: "bytes",
                limit: budget,
                used: selection.bytes_used,
                token_estimate: TokenEstimate::new(selection.bytes_used),
            },
            channels: selection.include_channels.then(|| {
                report
                    .channels
                    .iter()
                    .map(|(channel, stats)| (channel.as_str(), ChannelFields::from(stats)))
                    .collect()
            }),
            skipped: selection
                .include_diagnostics
                .then(|| SkippedFields::from(&report.skipped)),
            coverage: selection.include_diagnostics.then_some(CoverageFields {
                examined_files: report.coverage.examined_files,
                unexamined_files: report.coverage.unexamined_files,
                missing_extractions: report.coverage.missing_extractions,
                partial_extractions: report.coverage.partial_extractions,
            }),
        }
    }
}

#[derive(Serialize)]
struct SnapshotFields<'a> {
    generation: GenerationId,
    revision: Option<&'a Revision>,
    freshness: Freshness,
    verification: &'static str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    partial_reasons: &'a [&'static str],
}

#[derive(Serialize)]
struct TaskFields<'a> {
    text_bytes: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    terms: Vec<TermFields<'a>>,
    terms_capped: bool,
}

#[derive(Serialize)]
struct TermFields<'a> {
    text: &'a str,
    kind: &'static str,
}

impl<'a> From<&'a Term> for TermFields<'a> {
    fn from(term: &'a Term) -> Self {
        Self {
            text: &term.text,
            kind: term.kind.as_str(),
        }
    }
}

#[derive(Serialize)]
pub(super) struct ItemFields<'a> {
    rank: usize,
    path: &'a str,
    byte_range: RangeFields,
    line: u64,
    view: &'static str,
    unit: UnitFields<'a>,
    text: &'a str,
    score: f64,
    evidence: Vec<EvidenceFields<'a>>,
    provenance: ProvenanceFields<'a>,
    handle: Option<&'a str>,
}

impl<'a> From<&'a ContextItem> for ItemFields<'a> {
    fn from(item: &'a ContextItem) -> Self {
        Self {
            rank: item.rank,
            path: item.path.as_str(),
            byte_range: RangeFields {
                start: item.byte_range.start(),
                end: item.byte_range.end(),
            },
            line: item.line,
            view: item.view.as_str(),
            unit: UnitFields {
                kind: item.unit_kind.as_str(),
                symbol: item.symbol.as_ref().map(|symbol| SymbolFields {
                    kind: symbol.kind.as_str(),
                    qualified_name: &symbol.qualified_name,
                }),
            },
            text: &item.text,
            score: item.score,
            evidence: item.evidence.iter().map(EvidenceFields::from).collect(),
            provenance: ProvenanceFields {
                revision: item.provenance.revision.as_ref(),
                file_hash: item.provenance.file_hash.to_string(),
                extractor: &item.provenance.extractor,
                certainty: item.provenance.certainty.as_str(),
            },
            handle: item.handle.as_deref(),
        }
    }
}

#[derive(Serialize)]
struct UnitFields<'a> {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    symbol: Option<SymbolFields<'a>>,
}

#[derive(Serialize)]
struct SymbolFields<'a> {
    kind: &'static str,
    qualified_name: &'a str,
}

#[derive(Serialize)]
struct EvidenceFields<'a> {
    channel: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    term: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    via: Option<&'a str>,
    certainty: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolution: Option<&'static str>,
    weight: f64,
}

impl<'a> From<&'a Evidence> for EvidenceFields<'a> {
    fn from(entry: &'a Evidence) -> Self {
        Self {
            channel: entry.channel.as_str(),
            term: entry.term.as_deref(),
            via: entry.via.as_deref(),
            certainty: entry.certainty.as_str(),
            resolution: entry.resolution,
            weight: entry.weight,
        }
    }
}

#[derive(Serialize)]
pub(super) struct ProvenanceFields<'a> {
    pub(super) revision: Option<&'a Revision>,
    pub(super) file_hash: String,
    pub(super) extractor: &'a str,
    pub(super) certainty: &'static str,
}

#[derive(Serialize)]
struct OmissionFields<'a> {
    path: &'a str,
    byte_range: RangeFields,
    score: f64,
    reason: &'static str,
    handle: Option<&'a str>,
}

impl<'a> From<&'a Omission> for OmissionFields<'a> {
    fn from(omission: &'a Omission) -> Self {
        Self {
            path: omission.path.as_str(),
            byte_range: RangeFields {
                start: omission.byte_range.start(),
                end: omission.byte_range.end(),
            },
            score: omission.score,
            reason: omission.reason.as_str(),
            handle: omission.handle.as_deref(),
        }
    }
}

#[derive(Serialize)]
struct TruncationFields<'a> {
    truncated: bool,
    metadata_reduced: bool,
    reason: Option<&'static str>,
    reasons: &'a [&'static str],
    omitted_units: usize,
    omitted_total: usize,
    omitted_by_reason: &'a BTreeMap<&'static str, usize>,
    omitted_is_lower_bound: bool,
}

#[derive(Serialize)]
struct BudgetFields {
    unit: &'static str,
    limit: usize,
    used: usize,
    token_estimate: TokenEstimate,
}

#[derive(Serialize)]
struct TokenEstimate {
    value: usize,
    method: &'static str,
    exact: bool,
}

impl TokenEstimate {
    fn new(bytes: usize) -> Self {
        Self {
            value: token_estimate(bytes),
            method: TOKEN_ESTIMATE_METHOD,
            exact: false,
        }
    }
}

#[derive(Serialize)]
struct ChannelFields {
    candidates: usize,
    capped: bool,
    skipped_generic: usize,
}

impl From<&ChannelStats> for ChannelFields {
    fn from(stats: &ChannelStats) -> Self {
        Self {
            candidates: stats.candidates,
            capped: stats.capped,
            skipped_generic: stats.skipped_generic,
        }
    }
}

#[derive(Serialize)]
struct CoverageFields {
    examined_files: usize,
    unexamined_files: usize,
    missing_extractions: usize,
    partial_extractions: usize,
}
