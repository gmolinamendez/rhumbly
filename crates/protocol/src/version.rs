use serde::{Deserialize, Serialize};

use crate::ProtocolError;

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub capabilities: Vec<Capability>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Search,
    Symbol,
    Graph,
    Context,
    Impact,
    Knowledge,
    Application,
    CrossRepo,
    Watch,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloRequest {
    pub protocol_version: u32,
    pub client: ClientInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloResponse {
    pub protocol_version: u32,
    pub server: ServerInfo,
}

impl HelloRequest {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_version(self.protocol_version)
    }

    /// Negotiate an exact version before advertising supported capabilities.
    pub fn negotiate(&self, server: ServerInfo) -> Result<HelloResponse, ProtocolError> {
        self.validate()?;
        Ok(HelloResponse {
            protocol_version: PROTOCOL_VERSION,
            server,
        })
    }
}

impl HelloResponse {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        validate_version(self.protocol_version)
    }
}

fn validate_version(received: u32) -> Result<(), ProtocolError> {
    if received != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            received,
            supported: PROTOCOL_VERSION,
        });
    }
    Ok(())
}
