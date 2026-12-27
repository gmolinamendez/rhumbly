//! Bounded JSON-RPC 2.0 `Content-Length` framing and deadline-guarded reader transport.

use crate::lsp_live::LspLiveError;
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, BufWriter, Write},
    process::{ChildStdin, ChildStdout},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant},
};

/// Resource and timing limits enforced on the live LSP transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LspLimits {
    /// Maximum JSON-RPC message body size in bytes (default: 4 MiB).
    pub max_message_bytes: usize,
    /// Maximum total bytes across one header block (default: 8 KiB).
    pub max_header_bytes: usize,
    /// Maximum number of header lines per message (default: 32).
    pub max_header_lines: usize,
    /// Wall-clock deadline per request/response exchange (default: 5 seconds).
    pub request_timeout: Duration,
    /// Maximum number of unsolicited notifications/requests skipped while waiting.
    pub max_notifications_skipped: usize,
    /// Maximum number of target locations parsed from a single navigation response (default: 1024).
    pub max_targets: usize,
}

impl Default for LspLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: 4 * 1024 * 1024,
            max_header_bytes: 8 * 1024,
            max_header_lines: 32,
            request_timeout: Duration::from_secs(5),
            max_notifications_skipped: 256,
            max_targets: 1024,
        }
    }
}

pub(crate) struct LspWriter {
    tx: SyncSender<WriteRequest>,
}

struct WriteRequest {
    frame: Vec<u8>,
    ack: SyncSender<Result<(), LspLiveError>>,
}

impl LspWriter {
    pub(crate) fn send_frame(&self, frame: Vec<u8>, timeout: Duration) -> Result<(), LspLiveError> {
        if timeout.is_zero() {
            return Err(LspLiveError::Timeout);
        }
        let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
            LspLiveError::Protocol("request timeout overflows monotonic clock".to_owned())
        })?;
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        self.enqueue_frame(WriteRequest { frame, ack: ack_tx }, deadline)?;
        let remaining = remaining_until(deadline).ok_or(LspLiveError::Timeout)?;
        match ack_rx.recv_timeout(remaining) {
            Ok(res) => res,
            Err(RecvTimeoutError::Timeout) => Err(LspLiveError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(LspLiveError::ServerExited),
        }
    }

    fn enqueue_frame(&self, mut req: WriteRequest, deadline: Instant) -> Result<(), LspLiveError> {
        loop {
            match self.tx.try_send(req) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => return Err(LspLiveError::ServerExited),
                Err(TrySendError::Full(returned)) => {
                    let Some(remaining) = remaining_until(deadline) else {
                        return Err(LspLiveError::Timeout);
                    };
                    req = returned;
                    thread::sleep(remaining.min(Duration::from_millis(1)));
                }
            }
        }
    }
}

pub(crate) fn remaining_until(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
}

pub(crate) fn spawn_writer(stdin: ChildStdin) -> Result<LspWriter, LspLiveError> {
    let (tx, rx) = mpsc::sync_channel::<WriteRequest>(1);
    thread::Builder::new()
        .name("rhumbly-lsp-writer".to_owned())
        .spawn(move || {
            let mut writer = BufWriter::new(stdin);
            while let Ok(req) = rx.recv() {
                let result = write_all_and_flush(&mut writer, &req.frame);
                let failed = result.is_err();
                let _ = req.ack.send(result);
                if failed {
                    break;
                }
            }
        })?;
    Ok(LspWriter { tx })
}

fn write_all_and_flush<W: Write>(writer: &mut W, frame: &[u8]) -> Result<(), LspLiveError> {
    writer.write_all(frame)?;
    writer.flush()?;
    Ok(())
}

/// Spawns a background reader thread that yields framed JSON-RPC messages under `limits`.
pub fn spawn_reader(
    stdout: ChildStdout,
    limits: LspLimits,
) -> Receiver<Result<Value, LspLiveError>> {
    let (tx, rx) = mpsc::sync_channel(64);
    let spawn_result = thread::Builder::new()
        .name("rhumbly-lsp-reader".to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_frame(&mut reader, &limits) {
                    Ok(Some(msg)) => {
                        if tx.send(Ok(msg)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        let _ = tx.send(Err(err));
                        break;
                    }
                }
            }
        });

    if let Err(err) = spawn_result {
        let (err_tx, err_rx) = mpsc::sync_channel(1);
        let _ = err_tx.send(Err(LspLiveError::Io(err)));
        return err_rx;
    }
    rx
}

/// Reads a single `Content-Length`-framed JSON-RPC payload with pre-allocation bounds.
///
/// Returns `Ok(None)` on clean EOF before any header bytes are read.
pub fn read_frame<R: BufRead>(
    reader: &mut R,
    limits: &LspLimits,
) -> Result<Option<Value>, LspLiveError> {
    let Some(content_length) = read_headers(reader, limits)? else {
        return Ok(None);
    };
    if content_length == 0 {
        return Err(LspLiveError::Protocol(
            "LSP Content-Length must be positive".to_owned(),
        ));
    }
    if content_length > limits.max_message_bytes {
        return Err(LspLiveError::MessageTooLarge {
            size: content_length,
            max: limits.max_message_bytes,
        });
    }

    let mut body = vec![0_u8; content_length];
    reader.read_exact(&mut body).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            LspLiveError::Protocol("unexpected EOF reading LSP message body".to_owned())
        } else {
            LspLiveError::Io(err)
        }
    })?;
    let value: Value = serde_json::from_slice(&body)?;
    Ok(Some(value))
}

pub(crate) fn encode_frame(message: &Value, limits: &LspLimits) -> Result<Vec<u8>, LspLiveError> {
    let body = serde_json::to_vec(message)?;
    if body.len() > limits.max_message_bytes {
        return Err(LspLiveError::MessageTooLarge {
            size: body.len(),
            max: limits.max_message_bytes,
        });
    }
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Serializes and writes a single `Content-Length`-framed JSON-RPC payload.
pub fn write_frame<W: Write>(
    writer: &mut W,
    message: &Value,
    limits: &LspLimits,
) -> Result<(), LspLiveError> {
    let frame = encode_frame(message, limits)?;
    write_all_and_flush(writer, &frame)
}

fn read_headers<R: BufRead>(
    reader: &mut R,
    limits: &LspLimits,
) -> Result<Option<usize>, LspLiveError> {
    let mut header_bytes = 0_usize;
    let mut line_count = 0_usize;
    let mut content_length: Option<usize> = None;
    let mut line = Vec::new();

    loop {
        let got_line = read_bounded_line(
            reader,
            limits.max_header_bytes,
            &mut header_bytes,
            &mut line,
        )?;
        if !got_line {
            if line_count == 0 && line.is_empty() {
                return Ok(None);
            }
            return Err(LspLiveError::Protocol(
                "unexpected EOF inside LSP header block".to_owned(),
            ));
        }

        if line.is_empty() {
            if line_count == 0 {
                return Err(LspLiveError::Protocol("empty LSP header block".to_owned()));
            }
            return content_length
                .ok_or_else(|| LspLiveError::Protocol("missing Content-Length header".to_owned()))
                .map(Some);
        }

        line_count += 1;
        if line_count > limits.max_header_lines {
            return Err(LspLiveError::TooManyHeaderLines);
        }
        parse_header_line(&line, &mut content_length)?;
    }
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_header_bytes: usize,
    total_header_bytes: &mut usize,
    line: &mut Vec<u8>,
) -> Result<bool, LspLiveError> {
    line.clear();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(!line.is_empty());
        }
        let newline = available.iter().position(|&b| b == b'\n');
        let chunk = &available[..newline.unwrap_or(available.len())];
        let consumed = chunk.len() + usize::from(newline.is_some());

        *total_header_bytes = total_header_bytes
            .checked_add(consumed)
            .ok_or(LspLiveError::HeaderTooLarge)?;
        if *total_header_bytes > max_header_bytes {
            return Err(LspLiveError::HeaderTooLarge);
        }

        line.extend_from_slice(chunk);
        reader.consume(consumed);
        if newline.is_some() {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(true);
        }
    }
}

fn parse_header_line(line: &[u8], content_length: &mut Option<usize>) -> Result<(), LspLiveError> {
    let text = std::str::from_utf8(line)
        .map_err(|_| LspLiveError::Protocol("non-UTF-8 LSP header".to_owned()))?;
    let (name, value) = text
        .split_once(':')
        .ok_or_else(|| LspLiveError::Protocol(format!("malformed LSP header `{text}`")))?;
    if name.trim().eq_ignore_ascii_case("content-length") {
        if content_length.is_some() {
            return Err(LspLiveError::Protocol(
                "duplicate Content-Length header".to_owned(),
            ));
        }
        let digits = value.trim();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(LspLiveError::Protocol(format!(
                "invalid Content-Length `{value}`"
            )));
        }
        let parsed = digits
            .parse::<usize>()
            .map_err(|_| LspLiveError::Protocol(format!("invalid Content-Length `{value}`")))?;
        *content_length = Some(parsed);
    }
    Ok(())
}
