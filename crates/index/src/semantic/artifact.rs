use crate::scip_ingest::read_scip_bytes;
use std::{io, path::PathBuf};

pub(super) struct Artifact {
    output: PathBuf,
    digest: blake3::Hash,
    _temporary: tempfile::TempDir,
}

impl Artifact {
    pub fn capture(
        output: PathBuf,
        temporary: tempfile::TempDir,
    ) -> Result<Self, super::SemanticError> {
        let bytes = read_output(&output)?;
        if bytes.is_empty() {
            return Err(io::Error::other("indexer produced an empty SCIP file").into());
        }
        Ok(Self {
            output,
            digest: blake3::hash(&bytes),
            _temporary: temporary,
        })
    }

    pub fn verified_bytes(&self) -> Result<Vec<u8>, super::SemanticError> {
        let bytes = read_output(&self.output)?;
        if blake3::hash(&bytes) != self.digest {
            return Err(io::Error::other("SCIP artifact changed after the indexer exited").into());
        }
        Ok(bytes)
    }
}

fn read_output(output: &std::path::Path) -> Result<Vec<u8>, super::SemanticError> {
    if output.canonicalize()? != output {
        return Err(io::Error::other("SCIP artifact resolves through a symlink").into());
    }
    Ok(read_scip_bytes(output)?)
}
