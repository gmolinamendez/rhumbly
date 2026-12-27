use thiserror::Error;

/// Failure to negotiate, validate or frame a protocol message.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("unsupported protocol version {received}; supported version is {supported}")]
    UnsupportedVersion { received: u32, supported: u32 },
    #[error("unsupported payload schema version {received}; supported version is {supported}")]
    UnsupportedSchemaVersion { received: u32, supported: u32 },
    #[error("request ID must be a u64 or 1 to 128 printable ASCII bytes")]
    InvalidRequestId,
    #[error("invalid request option {0}")]
    InvalidOption(&'static str),
    #[error("invalid codec limits")]
    InvalidCodecLimits,
    #[error("frame exceeds {limit} bytes")]
    FrameTooLarge { limit: usize },
    #[error("frame header exceeds its byte or line limit")]
    HeaderTooLarge,
    #[error("malformed frame header: {0}")]
    InvalidHeader(&'static str),
    #[error("invalid IPC token format")]
    InvalidToken,
    #[error("frame is not UTF-8")]
    InvalidUtf8(#[from] std::str::Utf8Error),
    #[error("invalid JSON frame")]
    Json(#[from] serde_json::Error),
    #[error("frame I/O failed")]
    Io(#[from] std::io::Error),
}
