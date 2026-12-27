//! Authenticated JSON API handlers for `/api/health`, `/api/graph`, and `/api/evidence`.

use crate::{
    UiError,
    http::{Request, Response, StatusCode},
    view::{
        DEFAULT_GRAPH_EDGES, DEFAULT_GRAPH_NODES, EvidenceError, EvidenceRequest, GraphMode,
        GraphQuery, KindFilter, MAX_EVIDENCE_BYTES, MAX_GRAPH_EDGES, MAX_GRAPH_NODES,
        load_evidence, load_graph, load_health,
    },
};
use rhumbly_core::{Certainty, RelativePath};
use serde::Serialize;
use std::{path::Path, time::Duration};

/// Dispatches an already-authenticated `/api/*` request.
pub fn handle_api(request: &Request, workspace_root: &Path, timeout: Duration) -> Response {
    match request.path.as_str() {
        "/api/health" => handle_health(workspace_root, timeout),
        "/api/graph" => handle_graph(request, workspace_root, timeout),
        "/api/evidence" => handle_evidence(request, workspace_root),
        _ => Response::json_error(StatusCode::NotFound, "unknown API endpoint"),
    }
}

fn handle_health(workspace_root: &Path, timeout: Duration) -> Response {
    match load_health(workspace_root, timeout) {
        Ok(view) => serialize_ok(&view),
        Err(err) => internal_error(&err),
    }
}

fn handle_graph(request: &Request, workspace_root: &Path, timeout: Duration) -> Response {
    let query = match parse_graph_query(request) {
        Ok(query) => query,
        Err(msg) => return Response::json_error(StatusCode::BadRequest, msg),
    };
    match load_graph(workspace_root, &query, timeout) {
        Ok(view) => serialize_ok(&view),
        Err(err) => internal_error(&err),
    }
}

fn handle_evidence(request: &Request, workspace_root: &Path) -> Response {
    let evidence_req = match parse_evidence_request(request) {
        Ok(req) => req,
        Err(msg) => return Response::json_error(StatusCode::BadRequest, msg),
    };
    match load_evidence(workspace_root, &evidence_req) {
        Ok(Ok(view)) => serialize_ok(&view),
        Ok(Err(EvidenceError::NotFound(msg))) => Response::json_error(StatusCode::NotFound, msg),
        Ok(Err(EvidenceError::InvalidRange(msg))) => {
            Response::json_error(StatusCode::BadRequest, msg)
        }
        Ok(Err(EvidenceError::NotHashed(msg))) => {
            Response::json_error(StatusCode::UnprocessableEntity, msg)
        }
        Ok(Err(EvidenceError::StaleOrUntrusted(msg))) => {
            Response::json_error(StatusCode::Conflict, msg)
        }
        Err(err) => internal_error(&err),
    }
}

fn serialize_ok<T: Serialize>(value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => Response::json(StatusCode::Ok, bytes),
        Err(err) => internal_error(&UiError::Json(err)),
    }
}

fn internal_error(error: &UiError) -> Response {
    eprintln!("rhumbly-ui internal error: {error}");
    Response::json_error(StatusCode::InternalServerError, "internal server error")
}

/// Validates and parses query parameters for `GET /api/graph`.
pub fn parse_graph_query(request: &Request) -> Result<GraphQuery, &'static str> {
    let mode = match request.query_param("mode") {
        Some(raw) => raw.parse::<GraphMode>()?,
        None => GraphMode::Aggregated,
    };
    let prefix = match request.query_param("prefix") {
        Some(raw) if !raw.is_empty() => Some(validate_prefix(raw)?),
        _ => None,
    };
    let kind = match request.query_param("kind") {
        Some(raw) if !raw.is_empty() => Some(raw.parse::<KindFilter>()?),
        _ => None,
    };
    let min_certainty = match request.query_param("min_certainty") {
        Some(raw) if !raw.is_empty() => raw
            .parse::<Certainty>()
            .map_err(|_| "invalid min_certainty")?,
        _ => Certainty::Candidate,
    };
    let max_nodes = parse_bounded_limit(
        request.query_param("max_nodes"),
        DEFAULT_GRAPH_NODES,
        MAX_GRAPH_NODES,
        "max_nodes must be a positive integer",
    )?;
    let max_edges = parse_bounded_limit(
        request.query_param("max_edges"),
        DEFAULT_GRAPH_EDGES,
        MAX_GRAPH_EDGES,
        "max_edges must be a positive integer",
    )?;
    Ok(GraphQuery {
        mode,
        prefix,
        kind,
        min_certainty,
        max_nodes,
        max_edges,
    })
}

fn validate_prefix(raw: &str) -> Result<String, &'static str> {
    if raw.contains(['\0', '\\', ':']) {
        return Err("invalid prefix characters");
    }
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("prefix must not be root slash");
    }
    RelativePath::new(trimmed).map_err(|_| "invalid path prefix")?;
    Ok(trimmed.to_owned())
}

fn parse_bounded_limit(
    raw: Option<&str>,
    default: usize,
    hard_cap: usize,
    err_msg: &'static str,
) -> Result<usize, &'static str> {
    let Some(value) = raw.filter(|v| !v.is_empty()) else {
        return Ok(default);
    };
    let parsed = value.parse::<usize>().map_err(|_| err_msg)?;
    if parsed == 0 {
        return Err(err_msg);
    }
    Ok(parsed.min(hard_cap))
}

/// Validates and parses query parameters for `GET /api/evidence`.
pub fn parse_evidence_request(request: &Request) -> Result<EvidenceRequest, &'static str> {
    let raw_path = request
        .query_param("path")
        .filter(|p| !p.is_empty())
        .ok_or("missing path query parameter")?;
    if raw_path.contains(['\\', ':', '\0']) {
        return Err("invalid repository-relative path");
    }
    let path = RelativePath::new(raw_path).map_err(|_| "invalid repository-relative path")?;
    let start = match request.query_param("start").filter(|v| !v.is_empty()) {
        Some(raw) => raw.parse::<u32>().map_err(|_| "invalid start offset")?,
        None => 0,
    };
    let end = match request.query_param("end").filter(|v| !v.is_empty()) {
        Some(raw) => raw.parse::<u32>().map_err(|_| "invalid end offset")?,
        None => start.saturating_add(MAX_EVIDENCE_BYTES as u32),
    };
    if start > end {
        return Err("start offset exceeds end offset");
    }
    Ok(EvidenceRequest { path, start, end })
}
