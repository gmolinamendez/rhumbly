//! Holdout integrity checks. Keep references to the held-out data in this module.
use crate::{EvalError, data_file};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    path::Path,
};

/// Evaluation dataset.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Suite {
    /// Development fixture queries.
    Dev,
    /// Locked, held-out queries.
    Holdout,
}

impl Suite {
    pub(crate) fn ensure_development(self) -> Result<(), EvalError> {
        match self {
            Self::Dev => Ok(()),
            Self::Holdout => Err(EvalError::HoldoutUnavailable),
        }
    }
}

const HOLDOUT_FILE: &str = "holdout.jsonl";

/// Verifies the BLAKE3 lock against the exact committed query bytes.
pub fn check_holdout(root: &Path) -> Result<(), EvalError> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let queries = Path::new("eval/queries");
    let expected = read_lock(root, &queries.join("holdout.lock"))?;
    let mut hash = blake3::Hasher::new();
    let bytes = io::copy(
        &mut data_file(root, &queries.join(HOLDOUT_FILE))?.take(LIMIT + 1),
        &mut hash,
    )?;
    if bytes > LIMIT {
        return Err(EvalError::Invalid("holdout exceeds its size limit".into()));
    }
    let actual = hash.finalize().to_hex().to_string();
    if actual != expected {
        return Err(EvalError::HoldoutMismatch { expected, actual });
    }
    Ok(())
}

fn read_lock(root: &Path, path: &Path) -> Result<String, EvalError> {
    let mut bytes = Vec::new();
    data_file(root, path)?.take(129).read_to_end(&mut bytes)?;
    let digest = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    if digest.len() != 64
        || !digest
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(EvalError::Invalid(
            "malformed lock: expected a lowercase BLAKE3 digest".into(),
        ));
    }
    std::str::from_utf8(digest)
        .map(str::to_owned)
        .map_err(|_| EvalError::Invalid("malformed lock: expected UTF-8".into()))
}
