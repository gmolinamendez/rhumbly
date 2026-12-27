//! JSON-RPC 2.0 framing for the MCP stdio transport: bounded line reads and message shapes.
use serde_json::{Value, json};
use std::io::{self, BufRead};

/// Longest accepted input line, excluding the newline.
pub(super) const MAX_LINE_BYTES: usize = 1 << 20;

pub(super) const PARSE_ERROR: i64 = -32700;
pub(super) const INVALID_REQUEST: i64 = -32600;
pub(super) const METHOD_NOT_FOUND: i64 = -32601;
pub(super) const INVALID_PARAMS: i64 = -32602;

pub(super) struct RpcError {
    pub(super) code: i64,
    pub(super) message: String,
}

impl RpcError {
    pub(super) fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(super) fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }
}

pub(super) enum Frame {
    Eof,
    Line,
    TooLong,
}

/// Reads one newline-delimited frame into `line`. An oversized frame is discarded as it is read,
/// so memory stays bounded and the following frame is still served.
pub(super) fn read_frame(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Frame> {
    line.clear();
    let mut overflowed = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(match (overflowed, line.is_empty()) {
                (true, _) => Frame::TooLong,
                (false, true) => Frame::Eof,
                (false, false) => Frame::Line,
            });
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let chunk = &available[..newline.unwrap_or(available.len())];
        if !overflowed {
            if line.len() + chunk.len() > MAX_LINE_BYTES {
                overflowed = true;
                line.clear();
            } else {
                line.extend_from_slice(chunk);
            }
        }
        let consumed = chunk.len() + usize::from(newline.is_some());
        reader.consume(consumed);
        if newline.is_some() {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(if overflowed {
                Frame::TooLong
            } else {
                Frame::Line
            });
        }
    }
}

pub(super) struct Request {
    /// `None` for a notification.
    pub(super) id: Option<Value>,
    pub(super) method: String,
    pub(super) params: Value,
}

/// Parses one frame. The error is a ready-to-send JSON-RPC error response.
pub(super) fn parse(line: &[u8]) -> Result<Request, Value> {
    let value: Value = serde_json::from_slice(line)
        .map_err(|error| error_response(&Value::Null, PARSE_ERROR, &error.to_string()))?;
    let Value::Object(mut object) = value else {
        return Err(error_response(
            &Value::Null,
            INVALID_REQUEST,
            "request must be a JSON object; batches are not supported",
        ));
    };
    // Echo the id when it is a valid one, even if the rest of the request is not.
    let id = object.remove("id");
    let echo = match &id {
        Some(valid @ (Value::String(_) | Value::Number(_))) => valid.clone(),
        _ => Value::Null,
    };
    let invalid = |message: &str| error_response(&echo, INVALID_REQUEST, message);
    if object.get("jsonrpc") != Some(&json!("2.0")) {
        return Err(invalid("jsonrpc must be \"2.0\""));
    }
    if !matches!(id, None | Some(Value::Null)) && echo.is_null() {
        return Err(invalid("id must be a string, number or null"));
    }
    let Some(Value::String(method)) = object.remove("method") else {
        return Err(invalid("method must be a string"));
    };
    Ok(Request {
        id,
        method,
        params: object.remove("params").unwrap_or(Value::Null),
    })
}

pub(super) fn result_response(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub(super) fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}
