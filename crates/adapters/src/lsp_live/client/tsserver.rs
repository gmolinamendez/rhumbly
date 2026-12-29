use super::LspClientConfig;
use rhumbly_core::{RelativePath, simplified};
use rhumbly_workspace::{LspSettingsError, open_regular_file};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) fn validate_workspace_options(
    options: &mut Value,
    root: &Path,
) -> Result<(), LspSettingsError> {
    let Some(tsserver) = options.get_mut("tsserver").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    for key in ["path", "fallbackPath"] {
        if let Some(value) = tsserver.get_mut(key) {
            let path = value
                .as_str()
                .and_then(|path| external_server_path(Path::new(path), root));
            let Some(path) = path.as_deref().and_then(|path| simplified(path).to_str()) else {
                return Err(LspSettingsError::Invalid(
                    "tsserver.path and tsserver.fallbackPath must be absolute paths to regular files outside the workspace",
                ));
            };
            *value = Value::from(path);
        }
    }
    Ok(())
}

fn external_server_path(path: &Path, root: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let candidate = path.canonicalize().ok()?;
    (!candidate.starts_with(root) && fs::symlink_metadata(&candidate).ok()?.is_file())
        .then_some(candidate)
}

fn has_workspace_server(root: &Path) -> bool {
    RelativePath::new("node_modules/typescript/lib/tsserver.js")
        .is_ok_and(|path| open_regular_file(root, &path).is_ok_and(|file| file.is_some()))
}

pub(super) fn is_script_language(language_id: &str) -> bool {
    matches!(
        language_id,
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact"
    )
}

pub(super) fn apply_fallback(config: &mut LspClientConfig, root: &Path, executable: &Path) {
    if !is_script_language(&config.language_id)
        || config
            .initialization_options
            .as_ref()
            .is_some_and(|options| {
                !options.is_object()
                    || options.pointer("/tsserver/path").is_some()
                    || options.pointer("/tsserver/fallbackPath").is_some()
            })
        || has_workspace_server(root)
    {
        return;
    }
    let Some(dir) = executable.parent() else {
        return;
    };
    let Some(path) = [
        dir.join("../lib/node_modules/typescript/lib/tsserver.js"),
        dir.join("../../typescript/lib/tsserver.js"),
    ]
    .into_iter()
    .find_map(|candidate| {
        let path = external_server_path(&candidate, root)?;
        simplified(&path).to_str().map(str::to_owned)
    }) else {
        return;
    };
    let options = config
        .initialization_options
        .get_or_insert_with(|| json!({}));
    if let Some(object) = options.as_object_mut()
        && let Some(tsserver) = object
            .entry("tsserver")
            .or_insert_with(|| json!({}))
            .as_object_mut()
    {
        tsserver.insert("path".to_owned(), Value::from(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_options_require_external_regular_files() -> Result<(), Box<dyn std::error::Error>>
    {
        let sandbox = tempfile::tempdir()?;
        let base = sandbox.path().canonicalize()?;
        let root = base.join("workspace");
        fs::create_dir(&root)?;
        let local = root.join("tsserver.js");
        let external = base.join("tsserver.js");
        fs::write(&local, "")?;
        fs::write(&external, "")?;
        let mut options = json!({"tsserver": {"path": local}});
        assert!(validate_workspace_options(&mut options, &root).is_err());
        let mut options = json!({"tsserver": {"fallbackPath": "./tsserver.js"}});
        assert!(validate_workspace_options(&mut options, &root).is_err());
        let mut options = json!({"tsserver": {"path": external}});
        validate_workspace_options(&mut options, &root)?;
        assert_eq!(
            options,
            json!({"tsserver": {"path": simplified(&external)}})
        );
        Ok(())
    }

    #[test]
    fn fallback_uses_external_installation_layout() -> Result<(), Box<dyn std::error::Error>> {
        let sandbox = tempfile::tempdir()?;
        let base = sandbox.path().canonicalize()?;
        let root = base.join("workspace");
        fs::create_dir(&root)?;
        for directory in [&root, &base] {
            let bin = directory.join("bin");
            fs::create_dir(&bin)?;
            let script_dir = directory.join("lib/node_modules/typescript/lib");
            fs::create_dir_all(&script_dir)?;
            let script = script_dir.join("tsserver.js");
            fs::write(&script, "")?;
            let mut config = LspClientConfig::new("typescript");
            apply_fallback(&mut config, &root, &bin.join("typescript-language-server"));
            let expected =
                (directory != &root).then(|| json!({"tsserver": {"path": simplified(&script)}}));
            assert_eq!(config.initialization_options, expected);
        }
        Ok(())
    }
}
