use super::errors::{map_context, map_search};
use crate::wire::{
    ContextParams, ErrorCode, ResponseEnvelope, ResponsePayload, SearchParams, SnapshotMeta,
    SymbolParams, WireByteRange, WireContextItem, WireProvenance, WireSearchHit, WireSymbolHit,
};
use rhumbly_context::{ContextReport, ContextRequest};
use rhumbly_core::{Language, SymbolKind};
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_LIMIT, MAX_TIMEOUT_SECS, SearchReport,
    SearchRequest,
    symbols::{SymbolHit, SymbolReport, SymbolRequest, find_symbols},
};
use std::{path::Path, str::FromStr, time::Duration};

pub(super) fn run_search(
    req_id: &str,
    root: &Path,
    params: SearchParams,
    default_timeout: Duration,
) -> ResponseEnvelope {
    let request = SearchRequest {
        pattern: params.pattern,
        mode: params.mode.into(),
        language: None,
        path: None,
        ignore_case: params.ignore_case,
        limit: params.limit.unwrap_or(DEFAULT_LIMIT),
        budget_bytes: params.budget_bytes.unwrap_or(DEFAULT_BUDGET_BYTES),
        format: BudgetFormat::Jsonl,
        strict: params.strict,
        timeout: effective_timeout(params.timeout_ms, default_timeout),
    };
    match rhumbly_search::search(root, &request) {
        Ok(report) => search_response(req_id, report),
        Err(err) => ResponseEnvelope::error(req_id, map_search(&err), err.to_string()),
    }
}

fn search_response(req_id: &str, report: SearchReport) -> ResponseEnvelope {
    let snapshot = SnapshotMeta {
        generation: Some(report.generation),
        revision: report.revision.as_ref().map(|r| r.as_str().to_owned()),
        freshness: report.freshness.as_str().to_owned(),
    };
    let hits = report
        .hits
        .iter()
        .map(|hit| WireSearchHit {
            kind: hit.kind.as_str().to_owned(),
            path: hit.path.as_str().to_owned(),
            line: hit.line,
            column: hit.column,
            byte_range: hit.byte_range.map(WireByteRange::from),
            snippet: hit.snippet.as_ref().map(|s| s.text.clone()),
            snippet_truncated: hit.snippet.as_ref().map(|s| s.truncated),
            provenance: WireProvenance {
                revision: hit
                    .provenance
                    .revision
                    .as_ref()
                    .map(|r| r.as_str().to_owned()),
                file_hash: hit.provenance.file_hash.map(|h| h.to_string()),
                extractor: hit.provenance.extractor.to_owned(),
                certainty: hit.provenance.certainty.as_str().to_owned(),
            },
        })
        .collect();
    let payload = ResponsePayload::Search {
        hits,
        examined_files: report.coverage.examined_files,
        unexamined_files: report.coverage.unexamined_files,
        truncated: report.truncation.reason.is_some(),
        truncation_reason: report.truncation.reason.map(|r| r.as_str().to_owned()),
        omitted_results: report.truncation.omitted_results,
        budget_used: report.budget_used,
        first_result_cost: report.first_result_cost,
        stale_files: report.skipped.stale_files,
    };
    ResponseEnvelope::success(req_id, Some(snapshot), payload)
}

pub(super) fn run_symbol(
    req_id: &str,
    root: &Path,
    params: SymbolParams,
    default_timeout: Duration,
) -> ResponseEnvelope {
    let kinds = match parse_kinds(&params.kinds) {
        Ok(kinds) => kinds,
        Err(msg) => return ResponseEnvelope::error(req_id, ErrorCode::InvalidRequest, msg),
    };
    let language = match parse_language(params.language.as_deref()) {
        Ok(lang) => lang,
        Err(msg) => return ResponseEnvelope::error(req_id, ErrorCode::InvalidRequest, msg),
    };
    let request = SymbolRequest {
        query: params.query,
        kinds,
        language,
        ignore_case: params.ignore_case,
        limit: params.limit.unwrap_or(DEFAULT_LIMIT),
        budget_bytes: params.budget_bytes.unwrap_or(DEFAULT_BUDGET_BYTES),
        format: BudgetFormat::Jsonl,
        strict: params.strict,
        timeout: effective_timeout(params.timeout_ms, default_timeout),
    };
    match find_symbols(root, &request) {
        Ok(report) => symbol_response(req_id, report),
        Err(err) => ResponseEnvelope::error(req_id, map_search(&err), err.to_string()),
    }
}

fn symbol_response(req_id: &str, report: SymbolReport) -> ResponseEnvelope {
    let snapshot = SnapshotMeta {
        generation: Some(report.generation),
        revision: report.revision.as_ref().map(|r| r.as_str().to_owned()),
        freshness: report.freshness.as_str().to_owned(),
    };
    let results = report.results.iter().map(wire_symbol_hit).collect();
    let payload = ResponsePayload::Symbol {
        results,
        truncated: report.truncation.reason.is_some(),
        truncation_reason: report.truncation.reason.map(|r| r.as_str().to_owned()),
        omitted_results: report.truncation.omitted_results,
        candidate_cap_hit: report.candidate_cap_hit,
        unexamined_candidates: report.unexamined_candidates,
        missing_extractions: report.missing_extractions,
        partial_extractions: report.partial_extractions,
        budget_used: report.budget_used,
        first_result_cost: report.first_result_cost,
        stale_files: report.skipped.stale_files,
    };
    ResponseEnvelope::success(req_id, Some(snapshot), payload)
}

fn wire_symbol_hit(hit: &SymbolHit) -> WireSymbolHit {
    WireSymbolHit {
        path: hit.path.as_str().to_owned(),
        kind: hit.kind.as_str().to_owned(),
        name: hit.name.clone(),
        qualified_name: hit.qualified_name.clone(),
        language: hit.language.as_str().to_owned(),
        line: hit.line,
        column: hit.column,
        byte_range: WireByteRange::from(hit.byte_range),
        name_range: WireByteRange::from(hit.name_range),
        signature: hit.signature.clone(),
        provenance: WireProvenance {
            revision: hit
                .provenance
                .revision
                .as_ref()
                .map(|r| r.as_str().to_owned()),
            file_hash: Some(hit.provenance.file_hash.to_string()),
            extractor: hit.provenance.extractor.clone(),
            certainty: hit.provenance.certainty.as_str().to_owned(),
        },
    }
}

pub(super) fn run_context(
    req_id: &str,
    root: &Path,
    params: ContextParams,
    default_timeout: Duration,
) -> ResponseEnvelope {
    let language = match parse_language(params.language.as_deref()) {
        Ok(lang) => lang,
        Err(msg) => return ResponseEnvelope::error(req_id, ErrorCode::InvalidRequest, msg),
    };
    let request = ContextRequest {
        task: params.task,
        budget_bytes: params
            .budget_bytes
            .unwrap_or(rhumbly_context::DEFAULT_BUDGET_BYTES),
        limit: params.limit.unwrap_or(rhumbly_context::DEFAULT_LIMIT),
        language,
        strict: params.strict,
        timeout: effective_timeout(params.timeout_ms, default_timeout),
    };
    match rhumbly_context::compile(root, &request) {
        Ok(report) => context_response(req_id, report),
        Err(err) => ResponseEnvelope::error(req_id, map_context(&err), err.to_string()),
    }
}

fn context_response(req_id: &str, report: ContextReport) -> ResponseEnvelope {
    let snapshot = SnapshotMeta {
        generation: Some(report.generation),
        revision: report.revision.as_ref().map(|r| r.as_str().to_owned()),
        freshness: report.freshness.as_str().to_owned(),
    };
    let items = report
        .items
        .iter()
        .map(|item| WireContextItem {
            rank: item.rank,
            path: item.path.as_str().to_owned(),
            byte_range: WireByteRange::from(item.byte_range),
            line: item.line,
            view: item.view.as_str().to_owned(),
            unit_kind: item.unit_kind.as_str().to_owned(),
            symbol_qualified_name: item.symbol.as_ref().map(|s| s.qualified_name.clone()),
            text: item.text.clone(),
            score: item.score,
            handle: item.handle.clone(),
            provenance: WireProvenance {
                revision: item
                    .provenance
                    .revision
                    .as_ref()
                    .map(|r| r.as_str().to_owned()),
                file_hash: Some(item.provenance.file_hash.to_string()),
                extractor: item.provenance.extractor.clone(),
                certainty: item.provenance.certainty.as_str().to_owned(),
            },
        })
        .collect();
    let payload = ResponsePayload::Context {
        items,
        omitted_units: report.truncation.omitted_units,
        truncated: report.truncation.reason.is_some(),
        budget_used: report.budget_used,
        estimated_tokens: rhumbly_context::token_estimate(report.budget_used),
        token_estimate_method: rhumbly_context::TOKEN_ESTIMATE_METHOD.to_owned(),
    };
    ResponseEnvelope::success(req_id, Some(snapshot), payload)
}

fn parse_kinds(raw: &[String]) -> Result<Vec<SymbolKind>, String> {
    raw.iter()
        .map(|kind| SymbolKind::from_str(kind).map_err(|_| format!("unknown symbol kind {kind:?}")))
        .collect()
}

fn parse_language(raw: Option<&str>) -> Result<Option<Language>, String> {
    raw.map(|lang| Language::from_str(lang).map_err(|_| format!("unknown language {lang:?}")))
        .transpose()
}

fn effective_timeout(requested_ms: Option<u64>, default_timeout: Duration) -> Duration {
    let cap = default_timeout.min(Duration::from_secs(MAX_TIMEOUT_SECS));
    match requested_ms {
        Some(ms) if ms > 0 => Duration::from_millis(ms).min(cap),
        _ => cap,
    }
}
