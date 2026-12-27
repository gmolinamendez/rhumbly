use super::{MAX_HEADER_BYTES, MAX_HEADERS, Request, Response, StatusCode};
use std::{io::Read, net::TcpStream};

/// Request parsing failure mapped directly to an HTTP error response.
#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Malformed HTTP request line, headers, target, or smuggling indicator.
    BadRequest(&'static str),
    /// Method other than `GET`.
    MethodNotAllowed,
    /// Head exceeded `MAX_HEADER_BYTES` or `MAX_HEADERS`.
    HeadersTooLarge,
}

impl ParseError {
    /// Converts a parse failure into a hardened HTTP error response.
    pub fn into_response(self) -> Response {
        match self {
            Self::BadRequest(msg) => Response::json_error(StatusCode::BadRequest, msg),
            Self::MethodNotAllowed => {
                Response::json_error(StatusCode::MethodNotAllowed, "method not allowed")
            }
            Self::HeadersTooLarge => {
                Response::json_error(StatusCode::HeadersTooLarge, "request headers too large")
            }
        }
    }
}

/// Reads and validates one bounded HTTP/1.x request head from `stream`.
/// Returns `Ok(None)` when the peer closes before sending any bytes.
pub fn read_request(stream: &mut TcpStream) -> Result<Option<Request>, ParseError> {
    let Some(head) = read_head_bytes(stream)? else {
        return Ok(None);
    };
    parse_head(&head)
}

fn read_head_bytes(stream: &mut TcpStream) -> Result<Option<Vec<u8>>, ParseError> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    loop {
        if buf.len() > MAX_HEADER_BYTES {
            return Err(ParseError::HeadersTooLarge);
        }
        let read = match stream.read(&mut chunk) {
            Ok(0) => {
                return if buf.is_empty() {
                    Ok(None)
                } else {
                    Err(ParseError::BadRequest("truncated request"))
                };
            }
            Ok(n) => n,
            Err(_) => return Err(ParseError::BadRequest("request read failed")),
        };
        buf.extend_from_slice(&chunk[..read]);
        if let Some(end) = find_head_end(&buf) {
            if end > MAX_HEADER_BYTES {
                return Err(ParseError::HeadersTooLarge);
            }
            buf.truncate(end);
            return Ok(Some(buf));
        }
    }
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

/// Parses a raw HTTP request head (ending with `\r\n\r\n`).
pub fn parse_head(raw: &[u8]) -> Result<Option<Request>, ParseError> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| ParseError::BadRequest("request head must be UTF-8"))?;
    let trimmed = text
        .strip_suffix("\r\n\r\n")
        .ok_or(ParseError::BadRequest("missing header terminator"))?;
    let mut lines = trimmed.split("\r\n");
    let request_line = lines
        .next()
        .ok_or(ParseError::BadRequest("missing request line"))?;
    let target = parse_request_line(request_line)?;
    let headers = parse_headers(lines)?;
    validate_get_body_headers(&headers)?;
    let (path, query) = parse_target(target)?;
    Ok(Some(Request {
        path,
        query,
        headers,
    }))
}

fn parse_request_line(line: &str) -> Result<&str, ParseError> {
    let mut parts = line.split(' ');
    let method = parts
        .next()
        .ok_or(ParseError::BadRequest("missing method"))?;
    let target = parts
        .next()
        .ok_or(ParseError::BadRequest("missing target"))?;
    let version = parts
        .next()
        .ok_or(ParseError::BadRequest("missing HTTP version"))?;
    if parts.next().is_some() {
        return Err(ParseError::BadRequest("malformed request line"));
    }
    if !is_http_token(method) {
        return Err(ParseError::BadRequest("invalid HTTP method"));
    }
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(ParseError::BadRequest("unsupported HTTP version"));
    }
    if method != "GET" {
        return Err(ParseError::MethodNotAllowed);
    }
    Ok(target)
}

fn parse_headers<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> Result<Vec<(String, String)>, ParseError> {
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() >= MAX_HEADERS {
            return Err(ParseError::HeadersTooLarge);
        }
        if line.starts_with([' ', '\t']) {
            return Err(ParseError::BadRequest("obsolete line folding rejected"));
        }
        let (name, value) = line
            .split_once(':')
            .ok_or(ParseError::BadRequest("malformed header line"))?;
        if !is_http_token(name) || value.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
            return Err(ParseError::BadRequest("invalid header"));
        }
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    Ok(headers)
}

fn validate_get_body_headers(headers: &[(String, String)]) -> Result<(), ParseError> {
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ParseError::BadRequest(
                "transfer-encoding not allowed on GET",
            ));
        }
        if name.eq_ignore_ascii_case("content-length") && value != "0" {
            return Err(ParseError::BadRequest("non-zero content-length on GET"));
        }
    }
    Ok(())
}

fn parse_target(target: &str) -> Result<(String, Vec<(String, String)>), ParseError> {
    if !target.starts_with('/')
        || target.contains('#')
        || target.bytes().any(|b| b <= 0x1F || b == 0x7F)
    {
        return Err(ParseError::BadRequest("invalid request target"));
    }
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    let path = validate_path(raw_path)?;
    let query = parse_query_string(raw_query)?;
    Ok((path, query))
}

fn validate_path(raw_path: &str) -> Result<String, ParseError> {
    let lower = raw_path.to_ascii_lowercase();
    if raw_path.contains(['\\', '\0'])
        || raw_path.contains("//")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains("%00")
    {
        return Err(ParseError::BadRequest("forbidden path characters"));
    }
    let decoded = percent_decode(raw_path, false)?;
    if decoded != "/"
        && decoded
            .split('/')
            .skip(1)
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(ParseError::BadRequest("path traversal rejected"));
    }
    Ok(decoded)
}

fn parse_query_string(raw: &str) -> Result<Vec<(String, String)>, ParseError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut pairs = Vec::new();
    for part in raw.split('&') {
        if part.is_empty() {
            continue;
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let key = percent_decode(k, true)?;
        let val = percent_decode(v, true)?;
        pairs.push((key, val));
    }
    Ok(pairs)
}

fn percent_decode(input: &str, plus_as_space: bool) -> Result<String, ParseError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        match bytes[idx] {
            b'+' if plus_as_space => {
                out.push(b' ');
                idx += 1;
            }
            b'%' => {
                let hi = *bytes
                    .get(idx + 1)
                    .ok_or(ParseError::BadRequest("truncated percent escape"))?;
                let lo = *bytes
                    .get(idx + 2)
                    .ok_or(ParseError::BadRequest("truncated percent escape"))?;
                let byte = (hex_val(hi)? << 4) | hex_val(lo)?;
                if byte == 0 {
                    return Err(ParseError::BadRequest("NUL byte in URL"));
                }
                out.push(byte);
                idx += 3;
            }
            b => {
                out.push(b);
                idx += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| ParseError::BadRequest("invalid UTF-8 in URL"))
}

fn hex_val(byte: u8) -> Result<u8, ParseError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(ParseError::BadRequest("invalid hex escape")),
    }
}

fn is_http_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_get_with_method_not_allowed() {
        let err = parse_head(b"POST /api/graph HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .expect_err("POST should be rejected");
        assert_eq!(err, ParseError::MethodNotAllowed);
    }

    #[test]
    fn rejects_traversal_and_too_many_headers() {
        assert!(matches!(
            parse_head(b"GET /../secret HTTP/1.1\r\nHost: localhost\r\n\r\n"),
            Err(ParseError::BadRequest(_))
        ));
        let mut raw = String::from("GET / HTTP/1.1\r\n");
        for i in 0..=MAX_HEADERS {
            raw.push_str(&format!("X-H{i}: v\r\n"));
        }
        raw.push_str("\r\n");
        assert_eq!(
            parse_head(raw.as_bytes()).expect_err("excess headers rejected"),
            ParseError::HeadersTooLarge
        );
    }

    #[test]
    fn decodes_query_parameters() {
        let req = parse_head(
            b"GET /api/evidence?path=src%2Flib.rs&start=0&end=42 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .expect("valid")
        .expect("present");
        assert_eq!(req.path, "/api/evidence");
        assert_eq!(req.query_param("path"), Some("src/lib.rs"));
        assert_eq!(req.query_param("start"), Some("0"));
        assert_eq!(req.query_param("end"), Some("42"));
    }
}
