use super::{LiveArgs, verify_source_unchanged};
use anyhow::{Context, ensure};
use rhumbly_adapters::lsp_live::{
    LiveLspClient, LspClientConfig, LspServerPreset, read_workspace_file,
};
use rhumbly_core::Language;
use rhumbly_workspace::Workspace;
use std::{path::Path, time::Duration};

impl LiveArgs {
    pub(super) fn preset(&self, allow_language_only: bool) -> anyhow::Result<LspServerPreset> {
        match (&self.path, self.language) {
            (Some(path), Some(language)) => {
                let requested: Language = language.into();
                if let Some(inferred) = Language::for_path(path) {
                    ensure!(
                        inferred == requested,
                        "--language `{}` conflicts with --path `{path}`",
                        requested.as_str()
                    );
                }
                Ok(LspServerPreset::for_path(path))
            }
            (Some(path), None) => Ok(LspServerPreset::for_path(path)),
            (None, Some(language)) if allow_language_only => {
                Ok(LspServerPreset::for_language(language.into()))
            }
            (None, None) if allow_language_only => {
                anyhow::bail!("supply --path or --language")
            }
            (None, _) => anyhow::bail!("--path is required for this operation"),
        }
    }

    pub(super) fn prepare(
        &self,
        repo: &Path,
        allow_language_only: bool,
        read_source: bool,
    ) -> anyhow::Result<(Workspace, LspClientConfig, Option<String>)> {
        ensure!(
            self.trust_lsp,
            "language server execution requires --trust-lsp"
        );
        let workspace = rhumbly_workspace::discover(repo)?;
        let preset = self.preset(allow_language_only)?;
        let mut config = LspClientConfig::new(preset.language_id);
        config.limits.request_timeout = Duration::from_secs(self.timeout);
        config.allow_external_targets = self.allow_external_targets;
        let source = if read_source {
            let path = self
                .path
                .as_ref()
                .context("--path is required for this operation")?;
            let text = read_workspace_file(&workspace.root, path, config.limits.max_message_bytes)
                .with_context(|| format!("could not read source {path}"))?;
            Some(text)
        } else {
            None
        };
        Ok((workspace, config, source))
    }

    pub(super) fn connect(
        &self,
        workspace: &Workspace,
        config: LspClientConfig,
        allow_language_only: bool,
        source: Option<&str>,
    ) -> anyhow::Result<LiveLspClient> {
        let preset = self.preset(allow_language_only)?;
        let trust = preset.approve(
            self.server.as_deref(),
            self.server_args.clone(),
            &workspace.root,
        )?;
        let mut client = LiveLspClient::spawn(config, &trust, &workspace.root)?;
        if let (Some(path), Some(text)) = (&self.path, source) {
            client.did_open(path, text)?;
        }
        Ok(client)
    }

    pub(super) fn finish(
        &self,
        client: LiveLspClient,
        source: Option<&str>,
        max_message_bytes: usize,
    ) -> anyhow::Result<()> {
        if let (Some(path), Some(text)) = (&self.path, source) {
            verify_source_unchanged(client.workspace_root(), path, text, max_message_bytes)?;
        }
        client.shutdown()?;
        Ok(())
    }

    pub(super) fn report_language(&self) -> Option<&'static str> {
        self.path
            .is_none()
            .then(|| self.language.map(|l| Language::from(l).as_str()))
            .flatten()
    }
}
