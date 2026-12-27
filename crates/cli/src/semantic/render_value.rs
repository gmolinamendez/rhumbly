use super::{
    Operation,
    render::{
        DisplayLoc, finish_diag, finish_nav, finish_truncated, trim_newline, write_call_site_line,
        write_diag_line, write_hierarchy_line, write_hover, write_nav_line, write_symbol_line,
        write_workspace_symbol_line,
    },
};
use crate::output::OutputFormat;
use anyhow::Context;
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Write as _;

pub(super) fn semantic_value(
    operation: Operation,
    value: &Value,
    format: OutputFormat,
) -> anyhow::Result<String> {
    let mut text = String::new();
    if !matches!(format, OutputFormat::Compact) {
        return Ok(text);
    }
    match operation {
        Operation::Rename
        | Operation::CodeActions
        | Operation::QuickFix
        | Operation::OrganizeImports
        | Operation::Format => {
            anyhow::bail!("previews have a dedicated renderer")
        }
        Operation::Hover => {
            let view: HoverResultView =
                serde_json::from_value(value.clone()).context("invalid daemon hover payload")?;
            write_hover(&mut text, view.hover.as_ref().map(|h| h.text.as_str()))?;
        }
        Operation::Symbols => {
            let view: SymbolsResultView =
                serde_json::from_value(value.clone()).context("invalid daemon symbols payload")?;
            write_symbol_views(&mut text, &view.symbols, 0)?;
            finish_truncated(&mut text, view.truncated)?;
        }
        Operation::CallHierarchy => {
            let view: CallHierarchyResultView = serde_json::from_value(value.clone())
                .context("invalid daemon call_hierarchy payload")?;
            write_call_views(&mut text, "incoming", &view.incoming)?;
            write_call_views(&mut text, "outgoing", &view.outgoing)?;
            finish_nav(&mut text, &view.certainty, view.truncated)?;
        }
        Operation::TypeHierarchy => {
            let view: TypeHierarchyResultView = serde_json::from_value(value.clone())
                .context("invalid daemon type_hierarchy payload")?;
            write_hierarchy_views(&mut text, "supertype", &view.supertypes)?;
            write_hierarchy_views(&mut text, "subtype", &view.subtypes)?;
            finish_nav(&mut text, &view.certainty, view.truncated)?;
        }
        Operation::WorkspaceSymbols => {
            let view: WorkspaceSymbolsResultView = serde_json::from_value(value.clone())
                .context("invalid daemon workspace_symbols payload")?;
            for sym in &view.symbols {
                write_workspace_symbol_line(
                    &mut text,
                    &sym.name,
                    sym.container_name.as_deref(),
                    sym.location.display_path(),
                    sym.location.external,
                    sym.location.line,
                    sym.location.column,
                )?;
            }
            finish_truncated(&mut text, view.truncated)?;
        }
        Operation::Definition
        | Operation::References
        | Operation::Implementation
        | Operation::TypeDefinition => {
            let view: NavResultView = serde_json::from_value(value.clone())
                .context("invalid daemon navigation payload")?;
            for location in &view.locations {
                write_nav_line(
                    &mut text,
                    location.display_path(),
                    location.external,
                    location.line,
                    location.column,
                    &location.certainty,
                )?;
            }
            finish_nav(&mut text, &view.certainty, view.truncated)?;
        }
    }
    trim_newline(&mut text);
    Ok(text)
}

pub(super) fn diagnostics_value(value: &Value, format: OutputFormat) -> anyhow::Result<String> {
    let mut text = String::new();
    if !matches!(format, OutputFormat::Compact) {
        return Ok(text);
    }
    let view: DiagnosticsResultView =
        serde_json::from_value(value.clone()).context("invalid daemon diagnostics payload")?;
    for item in &view.diagnostics {
        write_diag_line(
            &mut text,
            DisplayLoc {
                path: item.location.display_path(),
                external: item.location.external,
                line: item.location.line,
                column: item.location.column,
            },
            &item.severity,
            item.code.as_deref(),
            &item.message,
            item.note.as_deref(),
        )?;
    }
    if view.diagnostics.is_empty() && view.source.is_some() && !view.truncated && !view.unsupported
    {
        text.push_str("0 diagnostics");
        if view.rejected_diagnostics > 0 {
            write!(text, " ({} rejected)", view.rejected_diagnostics)?;
        }
        text.push('\n');
    }
    finish_diag(
        &mut text,
        view.source.is_some(),
        view.truncated,
        view.unsupported,
    )?;
    trim_newline(&mut text);
    Ok(text)
}

fn write_symbol_views(text: &mut String, symbols: &[SymbolView], depth: usize) -> std::fmt::Result {
    for symbol in symbols {
        write_symbol_line(
            text,
            &symbol.name,
            symbol.location.display_path(),
            symbol.location.external,
            symbol.location.line,
            symbol.location.column,
            depth,
        )?;
        write_symbol_views(text, &symbol.children, depth + 1)?;
    }
    Ok(())
}

fn write_call_views(
    text: &mut String,
    role: &str,
    calls: &[CallHierarchyCallView],
) -> std::fmt::Result {
    for call in calls {
        write_hierarchy_line(
            text,
            role,
            &call.item.name,
            DisplayLoc {
                path: call.item.location.display_path(),
                external: call.item.location.external,
                line: call.item.location.line,
                column: call.item.location.column,
            },
            &call.certainty,
        )?;
        for site in &call.call_sites {
            write_call_site_line(
                text,
                site.display_path(),
                site.external,
                site.line,
                site.column,
            )?;
        }
    }
    Ok(())
}

fn write_hierarchy_views(
    text: &mut String,
    role: &str,
    items: &[HierarchyItemView],
) -> std::fmt::Result {
    for item in items {
        write_hierarchy_line(
            text,
            role,
            &item.name,
            DisplayLoc {
                path: item.location.display_path(),
                external: item.location.external,
                line: item.location.line,
                column: item.location.column,
            },
            &item.certainty,
        )?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct LocationView {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    external_path: Option<String>,
    #[serde(default)]
    external: bool,
    line: usize,
    column: usize,
}

impl LocationView {
    fn display_path(&self) -> &str {
        self.path
            .as_deref()
            .or(self.external_path.as_deref())
            .unwrap_or("")
    }
}

#[derive(Deserialize)]
struct NavLocationView {
    #[serde(flatten)]
    location: LocationView,
    certainty: String,
}

impl NavLocationView {
    fn display_path(&self) -> &str {
        self.location.display_path()
    }
}

impl std::ops::Deref for NavLocationView {
    type Target = LocationView;

    fn deref(&self) -> &Self::Target {
        &self.location
    }
}

#[derive(Deserialize)]
struct NavResultView {
    locations: Vec<NavLocationView>,
    certainty: String,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct HoverTextView {
    text: String,
}

#[derive(Deserialize)]
struct HoverResultView {
    hover: Option<HoverTextView>,
}

#[derive(Deserialize)]
struct SymbolView {
    #[serde(flatten)]
    location: LocationView,
    name: String,
    #[serde(default)]
    children: Vec<Self>,
}

#[derive(Deserialize)]
struct SymbolsResultView {
    symbols: Vec<SymbolView>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct HierarchyItemView {
    #[serde(flatten)]
    location: LocationView,
    name: String,
    certainty: String,
}

#[derive(Deserialize)]
struct CallHierarchyCallView {
    item: HierarchyItemView,
    #[serde(default)]
    call_sites: Vec<LocationView>,
    certainty: String,
}

#[derive(Deserialize)]
struct CallHierarchyResultView {
    #[serde(default)]
    incoming: Vec<CallHierarchyCallView>,
    #[serde(default)]
    outgoing: Vec<CallHierarchyCallView>,
    certainty: String,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct TypeHierarchyResultView {
    #[serde(default)]
    supertypes: Vec<HierarchyItemView>,
    #[serde(default)]
    subtypes: Vec<HierarchyItemView>,
    certainty: String,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct WorkspaceSymbolView {
    #[serde(flatten)]
    location: LocationView,
    name: String,
    #[serde(default)]
    container_name: Option<String>,
}

#[derive(Deserialize)]
struct WorkspaceSymbolsResultView {
    symbols: Vec<WorkspaceSymbolView>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct DiagnosticItemView {
    #[serde(flatten)]
    location: LocationView,
    severity: String,
    code: Option<String>,
    message: String,
    note: Option<String>,
}

#[derive(Deserialize)]
struct DiagnosticsResultView {
    diagnostics: Vec<DiagnosticItemView>,
    #[serde(default)]
    rejected_diagnostics: usize,
    source: Option<String>,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    unsupported: bool,
}
