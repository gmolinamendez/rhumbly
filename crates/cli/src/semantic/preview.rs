//! Shared rendering for one-shot and warm edit preview results.

mod compact;

use super::{Operation, Report, SemanticArgs, completeness, outcome};
use crate::{Output, mcp::Session, output::OutputFormat};
use anyhow::{Context, ensure};
use rhumbly_adapters::lsp_live::{
    LiveLspClient, LspClientConfig, LspReason, byte_offset_to_utf16_position, validate_new_name,
};
use rhumbly_core::{Language, RelativePath};
use rhumbly_workspace::Workspace;
use serde_json::{Value, json};
use std::io::Write;

impl Operation {
    pub(super) fn preview_schema(self) -> Option<&'static str> {
        match self {
            Self::Rename => Some("rhumbly.semantic.rename.v1"),
            Self::CodeActions => Some("rhumbly.semantic.code_actions.v1"),
            Self::QuickFix => Some("rhumbly.semantic.quick_fix.v1"),
            Self::OrganizeImports => Some("rhumbly.semantic.organize_imports.v1"),
            Self::Format => Some("rhumbly.semantic.format.v1"),
            _ => None,
        }
    }
}

impl SemanticArgs {
    pub(super) fn validate_preview(&self) -> anyhow::Result<()> {
        ensure!(
            self.preview_path.is_none() || self.operation.preview_schema().is_some(),
            "use --path for this operation"
        );
        ensure!(
            (self.operation == Operation::Rename) == self.new_name.is_some(),
            "--new-name is required for rename and applies only to rename"
        );
        ensure!(
            self.end_byte_offset.is_none()
                || matches!(self.operation, Operation::CodeActions | Operation::QuickFix),
            "--end-offset applies only to code-actions or quick-fix"
        );
        if let Some(name) = &self.new_name {
            validate_new_name(name)?;
        }
        Ok(())
    }

    pub(super) fn validate_preview_end(
        &self,
        source: Option<&str>,
        offset: Option<usize>,
    ) -> anyhow::Result<()> {
        if let Some(end) = self.end_byte_offset {
            let start = offset.context("range requires a start position")?;
            ensure!(
                start <= end
                    && source
                        .and_then(|text| byte_offset_to_utf16_position(text, end))
                        .is_some(),
                "end offset precedes the start, is out of range, or splits a UTF-8 character"
            );
        }
        Ok(())
    }

    pub(super) fn run_preview(
        &self,
        output: &mut Output<impl Write>,
        mcp: Option<&Session>,
        workspace: &Workspace,
        config: LspClientConfig,
        source: Option<&str>,
        offset: Option<usize>,
    ) -> anyhow::Result<()> {
        let schema = self
            .operation
            .preview_schema()
            .context("invalid edit preview operation")?;
        let path = self
            .live
            .path
            .as_ref()
            .context("missing path for edit preview")?;
        let mut result = match self.try_warm(workspace, offset, mcp)? {
            Some(value) => value,
            None => outcome::describe(
                self.query_preview(workspace, config, source, offset),
                Some(self.operation.into()),
            )?,
        };
        if let (Operation::Rename, Some(source), Some(offset)) = (self.operation, source, offset) {
            completeness::describe(
                &mut result,
                workspace,
                path,
                source,
                offset,
                self.new_name.as_deref().context("missing --new-name")?,
            )?;
        }
        let format = output.format();
        if !matches!(format, OutputFormat::Compact) {
            remove_display_excerpts(&mut result);
        }
        outcome::emit(
            output,
            schema,
            Report {
                path: Some(path),
                language: None,
                revision: workspace.revision.as_ref(),
                operation: Some(self.operation),
                result,
            },
            |value| {
                if matches!(format, OutputFormat::Compact) {
                    self.compact_preview(value)
                } else {
                    Ok(String::new())
                }
            },
        )
    }

    fn query_preview(
        &self,
        workspace: &Workspace,
        config: LspClientConfig,
        source: Option<&str>,
        offset: Option<usize>,
    ) -> anyhow::Result<Value> {
        let path = self
            .live
            .path
            .as_ref()
            .context("missing path for edit preview")?;
        let max_message_bytes = config.limits.max_message_bytes;
        let rename = self.operation == Operation::Rename;
        let mut client =
            self.live
                .connect(workspace, config.clone(), false, source.filter(|_| !rename))?;
        if !rename {
            return self.preview_on_client(client, path, source, offset, max_message_bytes);
        }
        let result = if client.supports_rename() {
            if let Some(text) = source {
                client.did_open(path, text)?;
            }
            outcome::describe(
                self.preview_on_client(client, path, source, offset, max_message_bytes),
                Some(self.operation.into()),
            )?
        } else {
            // The unused session can be reaped without waiting for workspace indexing.
            drop(client);
            rhumbly_daemon::unavailable_lsp_result(
                Some(self.operation.into()),
                LspReason::UnsupportedMethod,
            )
        };
        if result["unsupported"] != true {
            return Ok(result);
        }
        let preset = self.live.preset(false)?;
        let Some(trust) =
            preset.php_rename_fallback(self.live.server.as_deref(), &workspace.root)?
        else {
            return Ok(result);
        };
        let fallback = (|| {
            let mut client = LiveLspClient::spawn(config, &trust, &workspace.root)?;
            if let Some(text) = source {
                client.did_open(path, text)?;
            }
            self.preview_on_client(client, path, source, offset, max_message_bytes)
        })();
        let mut result = outcome::describe(fallback, Some(self.operation.into()))?;
        result["server"] = json!("phpactor");
        Ok(result)
    }

    fn preview_on_client(
        &self,
        mut client: LiveLspClient,
        path: &RelativePath,
        source: Option<&str>,
        offset: Option<usize>,
        max_message_bytes: usize,
    ) -> anyhow::Result<Value> {
        let result = match self.operation {
            Operation::Rename => serde_json::to_value(client.rename_preview(
                path,
                offset.context("missing preview position")?,
                self.new_name.as_deref().context("missing --new-name")?,
                self.live.limit,
            )?)?,
            Operation::CodeActions => serde_json::to_value(
                client.code_actions_preview(
                    path,
                    offset.context("missing preview position")?,
                    self.end_byte_offset
                        .or(offset)
                        .context("missing preview position")?,
                    self.live.limit,
                )?,
            )?,
            Operation::QuickFix => serde_json::to_value(
                client.quick_fix_preview(
                    path,
                    offset.context("missing preview position")?,
                    self.end_byte_offset
                        .or(offset)
                        .context("missing preview position")?,
                    self.live.limit,
                )?,
            )?,
            Operation::OrganizeImports => {
                serde_json::to_value(client.organize_imports_preview(path, self.live.limit)?)?
            }
            Operation::Format => {
                serde_json::to_value(client.format_preview(path, self.live.limit)?)?
            }
            _ => anyhow::bail!("invalid edit preview operation"),
        };
        let no_project = client.server_reported_no_project();
        self.live.finish(client, source, max_message_bytes)?;
        Ok(rhumbly_daemon::annotate_lsp_result(result, no_project))
    }

    fn compact_preview(&self, result: &Value) -> anyhow::Result<String> {
        if result["unsupported"] == true {
            return Ok(self.unsupported_reason(result));
        }
        let queried = self.live.path.as_ref().map_or("", RelativePath::as_str);
        compact::edits(result, queried)
    }

    fn unsupported_reason(&self, result: &Value) -> String {
        let mut text =
            String::from("unsupported: the language server does not support this operation");
        let is_php = self.live.path.as_ref().and_then(Language::for_path) == Some(Language::Php);
        let uses_phpactor = self
            .live
            .server
            .as_deref()
            .is_some_and(|server| server.contains("phpactor"));
        if result["server"] == "phpactor" {
            text.push_str(" (server: phpactor)");
        } else if self.operation == Operation::Rename && is_php && !uses_phpactor {
            text.push_str("; Phpactor renames PHP methods and variables: --server phpactor");
        }
        text
    }
}

fn remove_display_excerpts(result: &mut Value) {
    for (list, excerpt) in [
        ("/preview/edits", "resulting_line"),
        ("/completeness/possible_uses", "text"),
    ] {
        if let Some(entries) = result.pointer_mut(list).and_then(Value::as_array_mut) {
            for entry in entries.iter_mut().filter_map(Value::as_object_mut) {
                entry.remove(excerpt);
            }
        }
    }
    if let Some(completeness) = result
        .get_mut("completeness")
        .and_then(Value::as_object_mut)
    {
        completeness.remove("edited_lines");
    }
}
