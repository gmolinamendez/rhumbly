use std::io::{self, Read, Write};

use crate::{Envelope, ProtocolError};

/// Default maximum serialized frame payload size in bytes (4 MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// Default maximum total header size in bytes (8 KiB).
pub const DEFAULT_MAX_HEADER_BYTES: usize = 8 * 1024;
/// Default maximum number of header lines before the blank separator.
pub const DEFAULT_MAX_HEADER_LINES: usize = 32;

/// Hard frame and header bounds enforced before allocating payload buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodecLimits {
    pub max_frame_bytes: usize,
    pub max_header_bytes: usize,
    pub max_header_lines: usize,
}

impl Default for CodecLimits {
    fn default() -> Self {
        Self {
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
            max_header_lines: DEFAULT_MAX_HEADER_LINES,
        }
    }
}

impl CodecLimits {
    /// Validate that all framing bounds are positive.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.max_frame_bytes == 0 || self.max_header_bytes == 0 || self.max_header_lines == 0 {
            return Err(ProtocolError::InvalidCodecLimits);
        }
        Ok(())
    }
}

/// Write a `Content-Length`-framed JSON envelope to `writer`.
pub fn write_content_length<W: Write + ?Sized>(
    writer: &mut W,
    envelope: &Envelope,
    limits: CodecLimits,
) -> Result<(), ProtocolError> {
    let body = encode_envelope(envelope, limits)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    if header.len() > limits.max_header_bytes {
        return Err(ProtocolError::HeaderTooLarge);
    }
    writer.write_all(header.as_bytes())?;
    writer.write_all(&body)?;
    writer.flush()?;
    Ok(())
}

/// Write a single newline-delimited JSON envelope to `writer`.
pub fn write_jsonl<W: Write + ?Sized>(
    writer: &mut W,
    envelope: &Envelope,
    limits: CodecLimits,
) -> Result<(), ProtocolError> {
    let body = encode_envelope(envelope, limits)?;
    writer.write_all(&body)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

/// Read one `Content-Length`-framed JSON envelope from `reader`, returning `None` at clean EOF.
pub fn read_content_length<R: Read + ?Sized>(
    reader: &mut R,
    limits: CodecLimits,
) -> Result<Option<Envelope>, ProtocolError> {
    limits.validate()?;
    let Some(len) = read_header_length(reader, limits)? else {
        return Ok(None);
    };
    if len > limits.max_frame_bytes {
        return Err(ProtocolError::FrameTooLarge {
            limit: limits.max_frame_bytes,
        });
    }
    let take_len = u64::try_from(len).map_err(|_| ProtocolError::FrameTooLarge {
        limit: limits.max_frame_bytes,
    })?;
    let mut body = Vec::with_capacity(len.min(8192));
    reader.take(take_len).read_to_end(&mut body)?;
    if body.len() != len {
        return Err(ProtocolError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated Content-Length frame",
        )));
    }
    decode_envelope(&body).map(Some)
}

/// Read one newline-delimited JSON envelope from `reader`, returning `None` at clean EOF.
pub fn read_jsonl<R: Read + ?Sized>(
    reader: &mut R,
    limits: CodecLimits,
) -> Result<Option<Envelope>, ProtocolError> {
    limits.validate()?;
    let mut line = Vec::new();
    loop {
        let Some(byte) = read_byte(reader)? else {
            if line.is_empty() {
                return Ok(None);
            }
            break;
        };
        if byte == b'\n' {
            break;
        }
        if line.len() >= limits.max_frame_bytes {
            return Err(ProtocolError::FrameTooLarge {
                limit: limits.max_frame_bytes,
            });
        }
        line.push(byte);
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    decode_envelope(&line).map(Some)
}

fn encode_envelope(envelope: &Envelope, limits: CodecLimits) -> Result<Vec<u8>, ProtocolError> {
    limits.validate()?;
    envelope.validate()?;
    let body = serde_json::to_vec(envelope)?;
    if body.len() > limits.max_frame_bytes {
        return Err(ProtocolError::FrameTooLarge {
            limit: limits.max_frame_bytes,
        });
    }
    Ok(body)
}

fn decode_envelope(bytes: &[u8]) -> Result<Envelope, ProtocolError> {
    let text = std::str::from_utf8(bytes)?;
    let envelope: Envelope = serde_json::from_str(text)?;
    envelope.validate()?;
    Ok(envelope)
}

fn read_header_length<R: Read + ?Sized>(
    reader: &mut R,
    limits: CodecLimits,
) -> Result<Option<usize>, ProtocolError> {
    let mut total_bytes = 0_usize;
    let mut line_count = 0_usize;
    let mut content_length = None;
    let mut line = Vec::new();

    loop {
        line.clear();
        let saw_eof = read_crlf_line(reader, &mut line, &mut total_bytes, limits.max_header_bytes)?;
        if saw_eof {
            return if total_bytes == 0 {
                Ok(None)
            } else {
                Err(ProtocolError::InvalidHeader("unexpected EOF in header"))
            };
        }
        if line.is_empty() {
            return content_length
                .ok_or(ProtocolError::InvalidHeader(
                    "missing Content-Length header",
                ))
                .map(Some);
        }
        line_count += 1;
        if line_count > limits.max_header_lines {
            return Err(ProtocolError::HeaderTooLarge);
        }
        parse_header_line(&line, &mut content_length, limits.max_frame_bytes)?;
    }
}

fn read_crlf_line<R: Read + ?Sized>(
    reader: &mut R,
    line: &mut Vec<u8>,
    total_bytes: &mut usize,
    max_header_bytes: usize,
) -> Result<bool, ProtocolError> {
    loop {
        let Some(byte) = read_byte(reader)? else {
            return Ok(true);
        };
        advance_header_bytes(total_bytes, max_header_bytes)?;
        if byte == b'\n' {
            return Err(ProtocolError::InvalidHeader("bare LF in header"));
        }
        if byte == b'\r' {
            let Some(next) = read_byte(reader)? else {
                return Err(ProtocolError::InvalidHeader(
                    "unexpected EOF after CR in header",
                ));
            };
            advance_header_bytes(total_bytes, max_header_bytes)?;
            if next != b'\n' {
                return Err(ProtocolError::InvalidHeader("bare CR in header"));
            }
            return Ok(false);
        }
        line.push(byte);
    }
}

fn advance_header_bytes(
    total_bytes: &mut usize,
    max_header_bytes: usize,
) -> Result<(), ProtocolError> {
    *total_bytes += 1;
    if *total_bytes > max_header_bytes {
        return Err(ProtocolError::HeaderTooLarge);
    }
    Ok(())
}

fn parse_header_line(
    line: &[u8],
    content_length: &mut Option<usize>,
    max_frame_bytes: usize,
) -> Result<(), ProtocolError> {
    let text = std::str::from_utf8(line)
        .map_err(|_| ProtocolError::InvalidHeader("header is not UTF-8"))?;
    if text.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(ProtocolError::InvalidHeader("control byte in header"));
    }
    let Some((name, raw_value)) = text.split_once(':') else {
        return Err(ProtocolError::InvalidHeader("missing colon in header"));
    };
    if name.is_empty() || !name.bytes().all(is_header_name_byte) {
        return Err(ProtocolError::InvalidHeader("invalid header name"));
    }
    if name.eq_ignore_ascii_case("transfer-encoding") {
        return Err(ProtocolError::InvalidHeader(
            "unsupported Transfer-Encoding header",
        ));
    }
    if name.eq_ignore_ascii_case("content-length") {
        if content_length.is_some() {
            return Err(ProtocolError::InvalidHeader(
                "duplicate Content-Length header",
            ));
        }
        *content_length = Some(parse_content_length_value(raw_value, max_frame_bytes)?);
    }
    Ok(())
}

fn parse_content_length_value(
    raw_value: &str,
    max_frame_bytes: usize,
) -> Result<usize, ProtocolError> {
    let value = raw_value.trim_matches(|ch| ch == ' ' || ch == '\t');
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ProtocolError::InvalidHeader("invalid Content-Length value"));
    }
    value
        .parse::<usize>()
        .map_err(|_| ProtocolError::FrameTooLarge {
            limit: max_frame_bytes,
        })
}

const fn is_header_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

fn read_byte<R: Read + ?Sized>(reader: &mut R) -> Result<Option<u8>, ProtocolError> {
    let mut byte = [0_u8; 1];
    loop {
        match reader.read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => return Ok(Some(byte[0])),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(ProtocolError::Io(err)),
        }
    }
}
