//! Versioned Rhumbly messages for local integrations (FR-12 and FR-14).
//! Transport owners enforce OS access controls, repository scope and deadlines.

#![forbid(unsafe_code)]

pub mod auth;
pub mod codec;
pub mod envelope;
pub mod version;

mod error;
mod payload;

pub use auth::{MIN_TOKEN_BYTES, ct_eq, validate_token};
pub use codec::{CodecLimits, read_content_length, read_jsonl, write_content_length, write_jsonl};
pub use envelope::{
    Envelope, ErrorCode, ErrorPayload, MAX_REQUEST_BUDGET_BYTES, MAX_REQUEST_ID_BYTES,
    MAX_REQUEST_LIMIT, MAX_TIMEOUT_MS, RequestId, RequestOptions, ResponseResult, SnapshotHeader,
};
pub use error::ProtocolError;
pub use payload::{
    RequestOperation, RequestPayload, ResponseOperation, ResponsePayload, SCHEMA_VERSION,
};
pub use rhumbly_core::Freshness;
pub use version::{
    Capability, ClientInfo, HelloRequest, HelloResponse, PROTOCOL_VERSION, ServerInfo,
};
