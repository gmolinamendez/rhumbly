use crate::{Output, mcp::Session};
use anyhow::{Context, ensure};
use rhumbly_adapters::lsp_live::{
    HierarchyDirection, LiveLspClient, byte_offset_to_utf16_position, uri::read_workspace_file,
};
use rhumbly_core::{Language, RelativePath};
use rhumbly_daemon::{ResponsePayload, SemanticParams};
use rhumbly_workspace::Workspace;
use std::{io::Write, path::Path, time::Duration};

mod args;
mod completeness;
mod daemon_route;
mod diagnostics_command;
mod likely_false;
mod live_target;
pub(crate) mod outcome;
mod preview;
mod render;
mod render_value;
mod symbol_lookup;
mod workspace_diagnostics;

pub(crate) use args::{DiagnosticsArgs, MAX_RESULTS, SemanticArgs};
use args::{DirectionArg, LiveArgs, Operation, Report};

impl SemanticArgs {
    fn validate(&self) -> anyhow::Result<()> {
        ensure!(
            !self.include_declaration || self.operation == Operation::References,
            "--include-declaration applies only to references"
        );
        ensure!(
            self.query.is_none() || self.operation == Operation::WorkspaceSymbols,
            "--query applies only to workspace-symbols"
        );
        if self.symbol.is_some() {
            ensure!(
                !matches!(
                    self.operation,
                    Operation::Symbols
                        | Operation::WorkspaceSymbols
                        | Operation::OrganizeImports
                        | Operation::Format
                ),
                "--symbol applies only to point operations"
            );
            ensure!(
                self.byte_offset.is_none() && self.line.is_none() && self.col.is_none(),
                "--symbol conflicts with --byte-offset, --line, and --col"
            );
        }
        if let Some(dir) = self.direction {
            match self.operation {
                Operation::CallHierarchy => ensure!(
                    !matches!(dir, DirectionArg::Supertypes | DirectionArg::Subtypes),
                    "--direction for call-hierarchy must be incoming, outgoing, or both"
                ),
                Operation::TypeHierarchy => ensure!(
                    !matches!(dir, DirectionArg::Incoming | DirectionArg::Outgoing),
                    "--direction for type-hierarchy must be supertypes, subtypes, or both"
                ),
                _ => anyhow::bail!("--direction applies only to call-hierarchy and type-hierarchy"),
            }
        }
        Ok(())
    }

    fn position(&self, source: Option<&str>) -> anyhow::Result<Option<usize>> {
        if matches!(
            self.operation,
            Operation::Symbols
                | Operation::WorkspaceSymbols
                | Operation::OrganizeImports
                | Operation::Format
        ) {
            ensure!(
                self.byte_offset.is_none() && self.line.is_none(),
                "operation takes no position"
            );
            return Ok(None);
        }
        let source = source.context("source file is required for point operation")?;
        let offset = match (self.byte_offset, self.line, self.col) {
            (Some(offset), None, None) => Some(offset),
            (None, Some(line), Some(col)) => line_column_offset(source, line, col),
            _ => anyhow::bail!("supply --byte-offset or both --line and --col"),
        };
        let offset = offset
            .filter(|offset| byte_offset_to_utf16_position(source, *offset).is_some())
            .context("position is out of range or splits a UTF-8 character")?;
        Ok(Some(offset))
    }

    pub(crate) fn run(
        mut self,
        repo: &Path,
        output: &mut Output<impl Write>,
        mcp: Option<&Session>,
    ) -> anyhow::Result<()> {
        self.validate_preview()?;
        if let Some(path) = self.preview_path.take() {
            self.live.path = Some(path);
        }
        self.validate()?;
        ensure!(
            self.live.trust_lsp,
            "language server execution requires --trust-lsp"
        );
        let resolved_offset = if let Some(symbol) = self.symbol.as_deref() {
            let (path, offset) = symbol_lookup::resolve_symbol(
                repo,
                symbol,
                self.live.path.as_ref(),
                self.live.language.map(Into::into),
                Duration::from_secs(self.live.timeout),
            )?;
            self.live.path = Some(path);
            Some(offset)
        } else {
            None
        };
        let is_ws = self.operation == Operation::WorkspaceSymbols;
        let (workspace, config, source) = self.live.prepare(repo, is_ws, !is_ws)?;
        let offset = match resolved_offset {
            Some(offset) => {
                if let Some(text) = source.as_deref() {
                    ensure!(
                        byte_offset_to_utf16_position(text, offset).is_some(),
                        "symbol position is out of range or splits a UTF-8 character"
                    );
                }
                Some(offset)
            }
            None => self.position(source.as_deref())?,
        };
        self.validate_preview_end(source.as_deref(), offset)?;
        if self.operation.preview_schema().is_some() {
            return self.run_preview(output, mcp, &workspace, config, source.as_deref(), offset);
        }
        let path = self.live.path.as_ref();
        let language = self.live.report_language();
        let result = match self.try_warm(&workspace, offset, mcp)? {
            Some(result) => result,
            None => outcome::describe(
                self.query_cold(&workspace, config, is_ws, source.as_deref(), offset),
                Some(self.operation.into()),
            )?,
        };
        let format = output.format();
        outcome::emit(
            output,
            "rhumbly.semantic.v1",
            Report {
                path,
                language,
                revision: workspace.revision.as_ref(),
                operation: Some(self.operation),
                result,
            },
            |value| render_value::semantic_value(self.operation, value, format),
        )
    }

    fn query_cold(
        &self,
        workspace: &Workspace,
        config: rhumbly_adapters::lsp_live::LspClientConfig,
        is_ws: bool,
        source: Option<&str>,
        offset: Option<usize>,
    ) -> anyhow::Result<serde_json::Value> {
        let max_message_bytes = config.limits.max_message_bytes;
        let mut client = self.live.connect(workspace, config, is_ws, source)?;
        let mut result = self.query(&mut client, offset)?;
        let no_project = client.server_reported_no_project();
        self.live.finish(client, source, max_message_bytes)?;
        result.limit(self.live.limit);
        Ok(rhumbly_daemon::annotate_lsp_result(
            serde_json::to_value(result)?,
            no_project,
        ))
    }

    fn try_warm(
        &self,
        workspace: &Workspace,
        offset: Option<usize>,
        mcp: Option<&Session>,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        let params = SemanticParams {
            path: self.live.path.as_ref().map(|p| p.as_str().to_owned()),
            language: self
                .live
                .language
                .map(|l| Language::from(l).as_str().to_owned()),
            operation: self.operation.into(),
            byte_offset: offset,
            end_byte_offset: self.end_byte_offset,
            new_name: self.new_name.clone(),
            include_declaration: self.include_declaration,
            direction: self.direction.map(Into::into),
            query: self.query.clone(),
            allow_external_targets: self.live.allow_external_targets,
            server: self.live.server.clone(),
            server_args: self.live.server_args.clone(),
            limit: Some(self.live.limit),
            timeout_ms: Some(self.live.timeout.saturating_mul(1000)),
        };
        daemon_route::route_lsp(
            workspace,
            Duration::from_secs(self.live.timeout),
            mcp,
            |client| client.semantic(params.clone()),
            |session, config| session.pool.execute_semantic(config, &params),
            |payload| match payload {
                ResponsePayload::Semantic { result } => Ok(result),
                _ => anyhow::bail!("unexpected daemon payload for semantic command"),
            },
        )
    }

    fn query(
        &self,
        client: &mut LiveLspClient,
        offset: Option<usize>,
    ) -> anyhow::Result<render::Semantic> {
        if self.operation == Operation::WorkspaceSymbols {
            let query = self.query.as_deref().unwrap_or("");
            return Ok(render::Semantic::WorkspaceSymbols(
                client.workspace_symbols(query)?,
            ));
        }
        let path = self.live.path.as_ref().context("missing --path")?;
        let result = match (self.operation, offset) {
            (Operation::Symbols, _) => render::Semantic::Symbols(client.document_symbols(path)?),
            (Operation::Hover, Some(offset)) => {
                render::Semantic::Hover(client.hover(path, offset)?)
            }
            (Operation::CallHierarchy, Some(offset)) => {
                let dir = self.direction.map_or(HierarchyDirection::Both, Into::into);
                render::Semantic::CallHierarchy(client.call_hierarchy(path, offset, dir)?)
            }
            (Operation::TypeHierarchy, Some(offset)) => {
                let dir = self.direction.map_or(HierarchyDirection::Both, Into::into);
                render::Semantic::TypeHierarchy(client.type_hierarchy(path, offset, dir)?)
            }
            (operation, Some(offset)) => {
                let result = match operation {
                    Operation::Definition => client.definition(path, offset)?,
                    Operation::References => {
                        client.references(path, offset, self.include_declaration)?
                    }
                    Operation::Implementation => client.implementation(path, offset)?,
                    Operation::TypeDefinition => client.type_definition(path, offset)?,
                    _ => anyhow::bail!("invalid point operation"),
                };
                render::Semantic::Navigation(result)
            }
            _ => anyhow::bail!("missing point position"),
        };
        Ok(result)
    }
}

/// Counts Unicode scalar values, accepting LF, CRLF and bare CR line terminators.
fn line_column_offset(source: &str, line: usize, column: usize) -> Option<usize> {
    let mut remaining_lines = line.checked_sub(1)?;
    let column = column.checked_sub(1)?;
    let mut lines = source.split_inclusive(['\r', '\n']).peekable();
    let mut offset = 0;
    while remaining_lines > 0 {
        let part = lines.next()?;
        if !part.ends_with(['\r', '\n']) {
            return None;
        }
        offset += part.len();
        if part.ends_with('\r') && matches!(lines.peek(), Some(&"\n")) {
            lines.next();
            offset += 1;
        }
        remaining_lines -= 1;
    }
    let line = lines
        .next()
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n']);
    if column == line.chars().count() {
        return Some(offset + line.len());
    }
    line.char_indices()
        .nth(column)
        .map(|(index, _)| offset + index)
}

fn verify_source_unchanged(
    workspace_root: &Path,
    path: &RelativePath,
    expected: &str,
    max_message_bytes: usize,
) -> anyhow::Result<()> {
    let current = read_workspace_file(workspace_root, path, max_message_bytes)?;
    ensure!(
        current == expected,
        "source changed during the language server request"
    );
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use rhumbly_adapters::lsp_live::{LspLimits, uri::canonicalize_workspace_root};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn verify_source_unchanged_reports_growth_cleanly() {
        let dir = tempdir().expect("tempdir");
        let root = canonicalize_workspace_root(dir.path()).expect("canon root");
        let rel = RelativePath::new("lib.rs").expect("rel path");
        let full = root.join(rel.as_str());
        let initial = "pub fn demo() {}\n";
        fs::write(&full, initial).expect("write initial");

        let max_bytes = LspLimits::default().max_message_bytes;
        verify_source_unchanged(&root, &rel, initial, max_bytes).expect("unchanged");

        fs::write(&full, format!("{initial} ")).expect("grow by 1 byte");
        let err = verify_source_unchanged(&root, &rel, initial, max_bytes)
            .expect_err("grown file must report source changed");
        assert!(
            err.to_string()
                .contains("source changed during the language server request"),
            "unexpected error: {err}"
        );
    }
}
