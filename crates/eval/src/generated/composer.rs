//! Scratch-worktree manifest adjustments that let scip-php resolve dependencies.
use crate::{EvalError, corpus::cache::regular_or_missing};
use serde_json::{Map, Value};
use std::{fs, io::Read, path::Path};

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Drops development requirements and enables the lock file in the throwaway worktree.
///
/// Development requirements of the pinned repositories conflict with the root package or are
/// blocked by security advisories, and scip-php needs `composer.lock`. The pinned checkout is
/// never modified.
pub(super) fn prepare(work: &Path) -> Result<(), EvalError> {
    let path = work.join("composer.json");
    if !regular_or_missing(&path)? {
        return Err(EvalError::Invalid("composer.json is missing".into()));
    }
    let mut text = String::new();
    fs::File::open(&path)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(EvalError::Invalid(
            "composer.json exceeds its size limit".into(),
        ));
    }
    let adjusted = adjust(serde_json::from_str(&text)?)?;
    fs::write(&path, serde_json::to_vec_pretty(&adjusted)?)?;
    Ok(())
}

fn adjust(mut manifest: Value) -> Result<Value, EvalError> {
    let Some(root) = manifest.as_object_mut() else {
        return Err(EvalError::Invalid("composer.json must be an object".into()));
    };
    for key in ["require-dev", "scripts", "repositories"] {
        root.remove(key);
    }
    let config = root
        .entry("config")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(config) = config.as_object_mut() else {
        return Err(EvalError::Invalid(
            "composer.json config must be an object".into(),
        ));
    };
    for key in ["vendor-dir", "bin-dir", "cache-dir", "data-dir", "home"] {
        config.remove(key);
    }
    config.insert("lock".into(), Value::Bool(true));
    Ok(manifest)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::adjust;
    use serde_json::json;

    #[test]
    fn strips_dev_requirements_scripts_repositories_and_path_overrides() {
        let adjusted = adjust(json!({
            "require": {"php": "^8.1"},
            "require-dev": {"predis/predis": "^2"},
            "scripts": {"post-install-cmd": "touch /tmp/pwned"},
            "repositories": [{"type": "path", "url": "/etc"}],
            "config": {
                "lock": false,
                "sort-packages": true,
                "vendor-dir": "/tmp/vendor",
                "bin-dir": "../bin",
                "cache-dir": "/tmp/cache",
                "data-dir": "/tmp/data",
                "home": "/tmp/home"
            }
        }))
        .expect("valid manifest");
        assert_eq!(
            adjusted,
            json!({"require": {"php": "^8.1"}, "config": {"lock": true, "sort-packages": true}})
        );
    }

    #[test]
    fn rejects_a_non_object_config() {
        assert!(adjust(json!({"config": []})).is_err());
    }
}
