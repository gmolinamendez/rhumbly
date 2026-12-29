//! Bounded, workspace-scoped settings for trusted language server sessions.

use crate::{open_regular_file, open_regular_path_no_follow};
use rhumbly_core::{CoreError, Language, RelativePath};
use serde::Deserialize;
use serde_json::{Map, Number, Value};
use std::{
    collections::BTreeMap,
    io::{self, Read},
    path::{Path, PathBuf},
};
use thiserror::Error;

const MAX_CONFIG_BYTES: usize = 64 * 1024;
const MAX_SETTINGS_BYTES: usize = 8 * 1024;
const MAX_SETTINGS_DEPTH: usize = 16;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WorkspaceConfig {
    lsp: LspConfig,
    #[serde(rename = "semantic")]
    _ignored_semantic: Option<serde::de::IgnoredAny>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct UserConfig {
    semantic: SemanticConfig,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SemanticConfig {
    tools: BTreeMap<String, PathBuf>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LspConfig {
    settings: BTreeMap<String, toml::Table>,
    init_options: BTreeMap<String, toml::Table>,
}

/// Failure while loading workspace LSP settings.
#[derive(Debug, Error)]
pub enum LspSettingsError {
    /// Workspace-scoped file access failed.
    #[error("could not read .rhumbly/config.toml")]
    Io(#[from] io::Error),
    /// The workspace-relative config path could not be constructed.
    #[error("invalid workspace config path")]
    Path(#[from] CoreError),
    /// TOML, the schema, or a setting value was invalid.
    #[error("invalid .rhumbly/config.toml: {0}")]
    Invalid(&'static str),
    /// The user-level semantic configuration could not be read.
    #[error(
        "could not read user Rhumbly config {:?}",
        rhumbly_core::simplified(path)
    )]
    UserConfigIo {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// The user-level semantic configuration is malformed or oversized.
    #[error("invalid user Rhumbly config {:?}", rhumbly_core::simplified(.0))]
    InvalidUserConfig(PathBuf),
}

/// Loads the selected language's settings from a canonical workspace root.
/// Symlinks and non-regular files are excluded by the workspace file reader.
pub fn load_lsp_settings(
    root: &Path,
    language_id: &str,
) -> Result<Option<Value>, LspSettingsError> {
    Ok(load_lsp_config(root, language_id)?.settings)
}

/// Validated JSON payloads for the selected workspace language.
#[derive(Default)]
pub struct WorkspaceLspConfig {
    pub settings: Option<Value>,
    pub init_options: Option<Value>,
}

/// Loads the selected language's settings and initialization options.
pub fn load_lsp_config(
    root: &Path,
    language_id: &str,
) -> Result<WorkspaceLspConfig, LspSettingsError> {
    select_lsp_config(read_config(root)?, language_id)
}

/// Reads bounded semantic settings from an already scoped user configuration file.
pub fn load_semantic_tools(path: &Path) -> Result<BTreeMap<String, PathBuf>, LspSettingsError> {
    let mut bytes = Vec::new();
    open_regular_path_no_follow(path)
        .and_then(|file| {
            file.take(MAX_CONFIG_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|source| LspSettingsError::UserConfigIo {
            path: path.to_owned(),
            source,
        })?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(LspSettingsError::InvalidUserConfig(path.to_owned()));
    }
    let config: UserConfig = toml::from_slice(&bytes)
        .map_err(|_| LspSettingsError::InvalidUserConfig(path.to_owned()))?;
    Ok(config.semantic.tools)
}

fn read_config(root: &Path) -> Result<WorkspaceConfig, LspSettingsError> {
    let path = RelativePath::new(".rhumbly/config.toml")?;
    let Some(file) = open_regular_file(root, &path)? else {
        return Ok(WorkspaceConfig::default());
    };
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    parse_config(&bytes)
}

/// Validates a bounded workspace config and returns the selected language's JSON object.
pub fn parse_lsp_settings(
    bytes: &[u8],
    language_id: &str,
) -> Result<Option<Value>, LspSettingsError> {
    Ok(select_lsp_config(parse_config(bytes)?, language_id)?.settings)
}

fn parse_config(bytes: &[u8]) -> Result<WorkspaceConfig, LspSettingsError> {
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(LspSettingsError::Invalid("file exceeds 64 KiB"));
    }
    toml::from_slice(bytes)
        .map_err(|_| LspSettingsError::Invalid("invalid workspace configuration tables"))
}

fn select_lsp_config(
    config: WorkspaceConfig,
    language_id: &str,
) -> Result<WorkspaceLspConfig, LspSettingsError> {
    let language = canonical_settings_language(language_id);
    Ok(WorkspaceLspConfig {
        settings: select_language(config.lsp.settings, language)?,
        init_options: select_language(config.lsp.init_options, language)?,
    })
}

fn select_language(
    tables: BTreeMap<String, toml::Table>,
    target_language: &str,
) -> Result<Option<Value>, LspSettingsError> {
    let mut selected = None;
    for (language, table) in tables {
        if !Language::ALL.iter().any(|known| known.as_str() == language) {
            return Err(LspSettingsError::Invalid("unknown LSP settings language"));
        }
        let settings = json_value(toml::Value::Table(table), 0)?;
        let size = serde_json::to_vec(&settings)
            .map_err(|_| LspSettingsError::Invalid("settings must be JSON-compatible"))?
            .len();
        if size > MAX_SETTINGS_BYTES {
            return Err(LspSettingsError::Invalid(
                "language settings exceed 8 KiB of JSON",
            ));
        }
        if language == target_language {
            selected = Some(settings);
        }
    }
    Ok(selected)
}

fn canonical_settings_language(language_id: &str) -> &str {
    match language_id {
        "typescriptreact" => "typescript",
        "javascriptreact" => "javascript",
        other => other,
    }
}

fn json_value(value: toml::Value, depth: usize) -> Result<Value, LspSettingsError> {
    if depth > MAX_SETTINGS_DEPTH {
        return Err(LspSettingsError::Invalid(
            "settings exceed maximum depth of 16",
        ));
    }
    Ok(match value {
        toml::Value::String(value) => Value::String(value),
        toml::Value::Integer(value) => Value::from(value),
        toml::Value::Float(value) => Value::Number(
            Number::from_f64(value).ok_or(LspSettingsError::Invalid("non-finite number"))?,
        ),
        toml::Value::Boolean(value) => Value::Bool(value),
        toml::Value::Datetime(_) => return Err(LspSettingsError::Invalid("use strings for dates")),
        toml::Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(|value| json_value(value, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        toml::Value::Table(table) => Value::Object(
            table
                .into_iter()
                .map(|(key, value)| Ok((key, json_value(value, depth + 1)?)))
                .collect::<Result<Map<_, _>, LspSettingsError>>()?,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn preserves_signed_integers_in_arrays(values in proptest::collection::vec(any::<i64>(), 0..32)) {
            let input = format!("[lsp.settings.rust]\nvalues = {values:?}");
            let expected = serde_json::json!({"values": values});
            let parsed = parse_lsp_settings(input.as_bytes(), "rust");
            prop_assert!(matches!(parsed, Ok(Some(value)) if value == expected));
        }
    }

    #[test]
    fn rejects_invalid_settings_schema_and_values() {
        for invalid in [
            "[lsp]\ntrust = true",
            "[lsp.settings.rusty]\nflag = true",
            "[lsp.settings]\nrust = []",
            "[lsp.settings.rust]\nnumber = nan",
            "[lsp.settings.go]\ndate = 2026-12-19",
        ] {
            assert!(
                parse_lsp_settings(invalid.as_bytes(), "rust").is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn maps_react_language_ids_to_base_language_settings() {
        let input =
            b"[lsp.settings.typescript]\nstrict = true\n[lsp.settings.javascript]\ncheckJs = true\n";
        assert!(matches!(
            parse_lsp_settings(input, "typescriptreact"),
            Ok(Some(value)) if value == serde_json::json!({"strict": true})
        ));
        assert!(matches!(
            parse_lsp_settings(input, "javascriptreact"),
            Ok(Some(value)) if value == serde_json::json!({"checkJs": true})
        ));
    }

    #[test]
    fn init_options_share_validation_and_react_language_mapping() -> Result<(), LspSettingsError> {
        let input = b"[lsp.init_options.typescript.tsserver]\npath = 'custom.js'";
        let config = select_lsp_config(parse_config(input)?, "typescriptreact")?;
        assert!(config.settings.is_none());
        assert_eq!(
            config.init_options,
            Some(serde_json::json!({"tsserver": {"path": "custom.js"}}))
        );
        for invalid in [
            "[lsp.init_options.typescriptreact]\nflag = true".to_owned(),
            format!(
                "[lsp.init_options.go]\ntext = \"{}\"",
                "x".repeat(MAX_SETTINGS_BYTES)
            ),
            format!(
                "[lsp.init_options.go.{}key]\nflag = true",
                "nested.".repeat(17)
            ),
        ] {
            assert!(
                parse_config(invalid.as_bytes())
                    .and_then(|config| select_lsp_config(config, "typescript"))
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn rejects_oversized_or_deep_settings() {
        let deep = format!(
            "[lsp.settings.rust.{}key]\nflag = true",
            "nested.".repeat(17)
        );
        let large = format!(
            "[lsp.settings.rust]\ntext = \"{}\"",
            "x".repeat(MAX_SETTINGS_BYTES)
        );
        for invalid in [deep, large] {
            assert!(parse_lsp_settings(invalid.as_bytes(), "rust").is_err());
        }
    }
}
