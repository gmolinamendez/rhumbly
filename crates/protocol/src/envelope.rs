use serde::{Deserialize, Serialize};

use crate::{Freshness, ProtocolError, RequestPayload, ResponsePayload};

pub const MAX_REQUEST_ID_BYTES: usize = 128;
pub const MAX_TIMEOUT_MS: u64 = 300_000;
pub const MAX_REQUEST_LIMIT: usize = 10_000;
pub const MAX_REQUEST_BUDGET_BYTES: usize = 1_048_576;
const MAX_SCOPE_BYTES: usize = 4096;

/// A numeric ID or a bounded printable ASCII string. Numeric and text IDs are distinct.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "IdValue")]
pub struct RequestId(IdValue);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
enum IdValue {
    Number(u64),
    Text(String),
}

impl RequestId {
    pub fn text(value: impl Into<String>) -> Result<Self, ProtocolError> {
        Self::try_from(IdValue::Text(value.into()))
    }
}

impl From<u64> for RequestId {
    fn from(value: u64) -> Self {
        Self(IdValue::Number(value))
    }
}

impl TryFrom<IdValue> for RequestId {
    type Error = ProtocolError;

    fn try_from(value: IdValue) -> Result<Self, Self::Error> {
        if let IdValue::Text(text) = &value
            && (text.is_empty()
                || text.len() > MAX_REQUEST_ID_BYTES
                || !text.bytes().all(|byte| matches!(byte, b' '..=b'~')))
        {
            return Err(ProtocolError::InvalidRequestId);
        }
        Ok(Self(value))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RequestOptions {
    pub repo: Option<String>,
    pub rev: Option<String>,
    pub strict: bool,
    pub timeout_ms: Option<u64>,
    pub limit: Option<usize>,
    /// Hard output budget in bytes.
    pub budget: Option<usize>,
}

impl RequestOptions {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        for (field, value) in [("repo", &self.repo), ("rev", &self.rev)] {
            if value.as_ref().is_some_and(|value| {
                value.trim().is_empty() || value.len() > MAX_SCOPE_BYTES || value.contains('\0')
            }) {
                return Err(ProtocolError::InvalidOption(field));
            }
        }
        if self
            .timeout_ms
            .is_some_and(|value| !(1..=MAX_TIMEOUT_MS).contains(&value))
        {
            return Err(ProtocolError::InvalidOption("timeout_ms"));
        }
        if self
            .limit
            .is_some_and(|value| !(1..=MAX_REQUEST_LIMIT).contains(&value))
        {
            return Err(ProtocolError::InvalidOption("limit"));
        }
        if self
            .budget
            .is_some_and(|value| !(1..=MAX_REQUEST_BUDGET_BYTES).contains(&value))
        {
            return Err(ProtocolError::InvalidOption("budget"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotHeader {
    /// Resolved revision, absent when no revision is available.
    pub revision: Option<String>,
    /// Published generation, absent when no generation is available.
    pub generation: Option<u64>,
    #[serde(with = "FreshnessWire")]
    pub freshness: Freshness,
    pub strict_refused: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Freshness", rename_all = "snake_case")]
enum FreshnessWire {
    Fresh,
    Partial,
    Stale,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    UnsupportedVersion,
    Unauthorized,
    StaleSnapshot,
    Timeout,
    Cancelled,
    LimitExceeded,
    NotFound,
    Internal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorPayload {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResponseResult {
    Ok { payload: ResponsePayload },
    Error { error: ErrorPayload },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Envelope {
    Request {
        id: RequestId,
        #[serde(default)]
        options: RequestOptions,
        payload: RequestPayload,
    },
    Response {
        id: RequestId,
        snapshot: Option<SnapshotHeader>,
        result: ResponseResult,
    },
    Notification {
        payload: ResponsePayload,
    },
    /// Cancels the active request with this ID on the same connection.
    Cancel {
        id: RequestId,
    },
}

impl Envelope {
    /// Validate semantics after direct Serde deserialization. The frame codecs call this.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Request {
                options, payload, ..
            } => {
                options.validate()?;
                payload.validate()
            }
            Self::Response {
                result: ResponseResult::Ok { payload },
                ..
            }
            | Self::Notification { payload } => payload.validate(),
            Self::Response { .. } | Self::Cancel { .. } => Ok(()),
        }
    }
}
