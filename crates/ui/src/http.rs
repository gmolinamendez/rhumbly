//! Bounded HTTP/1.1 request parser and hardened response writer (§6).

mod parse;

pub use parse::{ParseError, parse_head, read_request};

use std::{
    io::{self, BufWriter, Write},
    net::TcpStream,
    time::Duration,
};

/// Maximum accepted HTTP request head size (8 KiB).
pub const MAX_HEADER_BYTES: usize = 8 * 1024;
/// Maximum number of HTTP headers accepted per request.
pub const MAX_HEADERS: usize = 32;
/// Maximum socket read wait for one HTTP request.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum socket write wait for one HTTP response.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Strict Content-Security-Policy applied to every response.
pub const CSP_HEADER: &str = "default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'";

/// HTTP response status codes emitted by the local explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusCode {
    /// 200 OK.
    Ok,
    /// 400 Bad Request.
    BadRequest,
    /// 401 Unauthorized.
    Unauthorized,
    /// 404 Not Found.
    NotFound,
    /// 405 Method Not Allowed.
    MethodNotAllowed,
    /// 409 Conflict.
    Conflict,
    /// 422 Unprocessable Entity.
    UnprocessableEntity,
    /// 431 Request Header Fields Too Large.
    HeadersTooLarge,
    /// 500 Internal Server Error.
    InternalServerError,
    /// 503 Service Unavailable.
    ServiceUnavailable,
}

impl StatusCode {
    /// Numeric status code.
    pub const fn code(self) -> u16 {
        match self {
            Self::Ok => 200,
            Self::BadRequest => 400,
            Self::Unauthorized => 401,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::Conflict => 409,
            Self::UnprocessableEntity => 422,
            Self::HeadersTooLarge => 431,
            Self::InternalServerError => 500,
            Self::ServiceUnavailable => 503,
        }
    }

    /// Standard HTTP reason phrase.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::BadRequest => "Bad Request",
            Self::Unauthorized => "Unauthorized",
            Self::NotFound => "Not Found",
            Self::MethodNotAllowed => "Method Not Allowed",
            Self::Conflict => "Conflict",
            Self::UnprocessableEntity => "Unprocessable Entity",
            Self::HeadersTooLarge => "Request Header Fields Too Large",
            Self::InternalServerError => "Internal Server Error",
            Self::ServiceUnavailable => "Service Unavailable",
        }
    }
}

/// Validated HTTP/1.x GET request.
#[derive(Debug)]
pub struct Request {
    /// Normalized request path (e.g. `"/api/graph"`).
    pub path: String,
    /// Percent-decoded query parameters in appearance order.
    pub query: Vec<(String, String)>,
    /// Parsed HTTP headers as `(name, value)`.
    pub headers: Vec<(String, String)>,
}

impl Request {
    /// Returns the first query parameter value matching `key`, if present.
    pub fn query_param(&self, key: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Returns whether the query string contains `key`.
    pub fn has_query_param(&self, key: &str) -> bool {
        self.query.iter().any(|(name, _)| name == key)
    }
}

/// HTTP response carrying mandatory security headers.
#[derive(Debug)]
pub struct Response {
    /// Status code.
    pub status: StatusCode,
    /// MIME content type.
    pub content_type: &'static str,
    /// Optional extra headers (`Allow`, `WWW-Authenticate`, `Retry-After`).
    pub extra_headers: Vec<(&'static str, &'static str)>,
    /// Response body bytes.
    pub body: Vec<u8>,
}

impl Response {
    /// Builds a 200 OK response with a static asset body.
    pub fn asset(content_type: &'static str, body: &'static str) -> Self {
        Self {
            status: StatusCode::Ok,
            content_type,
            extra_headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    /// Builds a JSON response with the given status code.
    pub fn json(status: StatusCode, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8",
            extra_headers: Vec::new(),
            body,
        }
    }

    /// Builds a JSON error response with standard protocol hints where required.
    pub fn json_error(status: StatusCode, message: &str) -> Self {
        let payload = serde_json::json!({ "error": message }).to_string();
        let mut response = Self::json(status, payload.into_bytes());
        if status == StatusCode::Unauthorized {
            response
                .extra_headers
                .push(("WWW-Authenticate", "Bearer realm=\"rhumbly-ui\""));
        } else if status == StatusCode::MethodNotAllowed {
            response.extra_headers.push(("Allow", "GET"));
        } else if status == StatusCode::ServiceUnavailable {
            response.extra_headers.push(("Retry-After", "1"));
        }
        response
    }

    /// Writes status line, mandatory security headers, and body to `stream`.
    pub fn write_to(&self, stream: &mut TcpStream) -> io::Result<()> {
        let mut writer = BufWriter::new(stream);
        write!(
            writer,
            "HTTP/1.1 {} {}\r\n\
             Content-Security-Policy: {CSP_HEADER}\r\n\
             X-Content-Type-Options: nosniff\r\n\
             X-Frame-Options: DENY\r\n\
             Referrer-Policy: no-referrer\r\n\
             Cache-Control: no-store\r\n\
             Connection: close\r\n\
             Content-Type: {}\r\n\
             Content-Length: {}\r\n",
            self.status.code(),
            self.status.reason(),
            self.content_type,
            self.body.len(),
        )?;
        for (name, value) in &self.extra_headers {
            write!(writer, "{name}: {value}\r\n")?;
        }
        writer.write_all(b"\r\n")?;
        writer.write_all(&self.body)?;
        writer.flush()
    }
}
