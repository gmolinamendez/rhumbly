use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{HelloRequest, HelloResponse, ProtocolError, RequestId, SnapshotHeader};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestPayload {
    pub schema_version: u32,
    pub operation: RequestOperation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RequestOperation {
    Hello(HelloRequest),
    Ping,
    Status {
        #[serde(default)]
        coverage: bool,
    },
    Index,
    Search {
        query: String,
    },
    Symbol {
        query: String,
    },
    Refs {
        symbol_id: String,
    },
    Callers {
        symbol_id: String,
        depth: Option<u32>,
    },
    Callees {
        symbol_id: String,
        depth: Option<u32>,
    },
    Context {
        task: String,
    },
    Expand {
        handle: String,
    },
    Impact {
        diff: String,
    },
    Cancel {
        id: RequestId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponsePayload {
    pub schema_version: u32,
    pub operation: ResponseOperation,
}

/// Reports carry the producing operation's JSON schema, including its source evidence,
/// coverage, truncation, usage and expansion handles where applicable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ResponseOperation {
    Hello(HelloResponse),
    Ping,
    Status { report: Value },
    Index { report: Value },
    Search { report: Value },
    Symbol { report: Value },
    Refs { report: Value },
    Callers { report: Value },
    Callees { report: Value },
    Context { report: Value },
    Expand { report: Value },
    Impact { report: Value },
    Cancel { id: RequestId },
    SnapshotChanged { snapshot: SnapshotHeader },
}

impl RequestPayload {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_schema(self.schema_version)?;
        if let RequestOperation::Hello(hello) = &self.operation {
            hello.validate()?;
        }
        Ok(())
    }
}

impl ResponsePayload {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_schema(self.schema_version)?;
        if let ResponseOperation::Hello(hello) = &self.operation {
            hello.validate()?;
        }
        Ok(())
    }
}

fn validate_schema(received: u32) -> Result<(), ProtocolError> {
    if received != SCHEMA_VERSION {
        return Err(ProtocolError::UnsupportedSchemaVersion {
            received,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(())
}
