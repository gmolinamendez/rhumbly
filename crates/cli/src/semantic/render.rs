use crate::output::escaped;
use rhumbly_adapters::lsp_live::{
    LspCallHierarchyResult, LspDocumentSymbol, LspDocumentSymbolResult, LspHoverResult,
    LspNavigationResult, LspTypeHierarchyResult, LspWorkspaceSymbolResult,
};
use serde::Serialize;
use std::fmt::Write;

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Semantic {
    Navigation(LspNavigationResult),
    Hover(LspHoverResult),
    Symbols(LspDocumentSymbolResult),
    CallHierarchy(LspCallHierarchyResult),
    TypeHierarchy(LspTypeHierarchyResult),
    WorkspaceSymbols(LspWorkspaceSymbolResult),
}

impl Semantic {
    pub(super) fn limit(&mut self, mut remaining: usize) {
        match self {
            Self::Navigation(result) => {
                if result.locations.len() > remaining {
                    result.truncated = true;
                    result.locations.truncate(remaining);
                }
            }
            Self::Symbols(result) => {
                if limit_symbols(&mut result.symbols, &mut remaining) {
                    result.truncated = true;
                }
            }
            Self::CallHierarchy(result) => {
                limit_pair(
                    &mut result.incoming,
                    &mut result.outgoing,
                    &mut result.truncated,
                    remaining,
                );
            }
            Self::TypeHierarchy(result) => {
                limit_pair(
                    &mut result.supertypes,
                    &mut result.subtypes,
                    &mut result.truncated,
                    remaining,
                );
            }
            Self::WorkspaceSymbols(result) => {
                if result.symbols.len() > remaining {
                    result.truncated = true;
                    result.symbols.truncate(remaining);
                }
            }
            Self::Hover(_) => {}
        }
    }
}

fn limit_pair<A, B>(first: &mut Vec<A>, second: &mut Vec<B>, truncated: &mut bool, limit: usize) {
    if first.len() > limit {
        first.truncate(limit);
        second.clear();
        *truncated = true;
    } else {
        let rem = limit - first.len();
        if second.len() > rem {
            second.truncate(rem);
            *truncated = true;
        }
    }
}

fn limit_symbols(symbols: &mut Vec<LspDocumentSymbol>, remaining: &mut usize) -> bool {
    let mut truncated = false;
    symbols.retain_mut(|symbol| {
        if *remaining == 0 {
            truncated = true;
            return false;
        }
        *remaining -= 1;
        if limit_symbols(&mut symbol.children, remaining) {
            truncated = true;
        }
        true
    });
    truncated
}

pub(super) fn write_nav_line(
    text: &mut String,
    path: &str,
    external: bool,
    line: usize,
    column: usize,
    certainty: &str,
) -> std::fmt::Result {
    write!(
        text,
        "{}:{line}:{column} [{}]",
        escaped(path),
        escaped(certainty)
    )?;
    if external {
        text.push_str(" [external]");
    }
    writeln!(text)
}

pub(super) fn finish_nav(text: &mut String, certainty: &str, truncated: bool) -> std::fmt::Result {
    if text.is_empty() {
        writeln!(text, "{}", escaped(certainty))?;
    }
    finish_truncated(text, truncated)
}

pub(super) fn write_hover(text: &mut String, hover: Option<&str>) -> std::fmt::Result {
    match hover {
        Some(content) => {
            for line in content.lines() {
                writeln!(text, "{}", escaped(line))?;
            }
        }
        None => text.push_str("unresolved"),
    }
    Ok(())
}

pub(super) fn write_symbol_line(
    text: &mut String,
    name: &str,
    path: &str,
    external: bool,
    line: usize,
    column: usize,
    depth: usize,
) -> std::fmt::Result {
    write!(
        text,
        "{:indent$}{} {}:{line}:{column}",
        "",
        escaped(name),
        escaped(path),
        indent = depth * 2
    )?;
    if external {
        text.push_str(" [external]");
    }
    writeln!(text)
}

pub(super) fn write_workspace_symbol_line(
    text: &mut String,
    name: &str,
    container: Option<&str>,
    path: &str,
    external: bool,
    line: usize,
    column: usize,
) -> std::fmt::Result {
    write!(text, "{}", escaped(name))?;
    if let Some(container) = container {
        write!(text, " ({})", escaped(container))?;
    }
    write!(text, " {}:{line}:{column}", escaped(path))?;
    if external {
        text.push_str(" [external]");
    }
    writeln!(text)
}

pub(super) struct DisplayLoc<'a> {
    pub(super) path: &'a str,
    pub(super) external: bool,
    pub(super) line: usize,
    pub(super) column: usize,
}

pub(super) fn write_hierarchy_line(
    text: &mut String,
    role: &str,
    name: &str,
    loc: DisplayLoc<'_>,
    certainty: &str,
) -> std::fmt::Result {
    write!(
        text,
        "{role} {} {}:{}:{} [{}]",
        escaped(name),
        escaped(loc.path),
        loc.line,
        loc.column,
        escaped(certainty)
    )?;
    if loc.external {
        text.push_str(" [external]");
    }
    writeln!(text)
}

pub(super) fn write_call_site_line(
    text: &mut String,
    path: &str,
    external: bool,
    line: usize,
    column: usize,
) -> std::fmt::Result {
    write!(text, "  at {}:{line}:{column}", escaped(path))?;
    if external {
        text.push_str(" [external]");
    }
    writeln!(text)
}

pub(super) fn write_diag_line(
    text: &mut String,
    location: DisplayLoc<'_>,
    severity: &str,
    code: Option<&str>,
    message: &str,
    note: Option<&str>,
) -> std::fmt::Result {
    write!(
        text,
        "{}:{}:{} [{}]",
        escaped(location.path),
        location.line,
        location.column,
        escaped(severity)
    )?;
    if let Some(code) = code {
        write!(text, " ({})", escaped(code))?;
    }
    if location.external {
        text.push_str(" [external]");
    }
    write!(text, ": {}", escaped(message))?;
    if let Some(note) = note {
        write!(text, " [{}]", escaped(note))?;
    }
    writeln!(text)
}

pub(super) fn finish_diag(
    text: &mut String,
    has_source: bool,
    truncated: bool,
    unsupported: bool,
) -> std::fmt::Result {
    if unsupported {
        writeln!(text, "workspace diagnostics unsupported by server")?;
    } else if !has_source {
        writeln!(text, "diagnostics unavailable")?;
    }
    finish_truncated(text, truncated)
}

pub(super) fn finish_truncated(text: &mut String, truncated: bool) -> std::fmt::Result {
    if truncated {
        writeln!(text, "truncated")?;
    }
    Ok(())
}

pub(super) fn trim_newline(text: &mut String) {
    if text.ends_with('\n') {
        text.pop();
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::{
        output::OutputFormat,
        semantic::{Operation, render_value},
    };
    use rhumbly_adapters::lsp_live::{LIVE_LSP_EXTRACTOR, LspDiagnosticsResult};
    use rhumbly_core::{ByteRange, Certainty, RelativePath};

    #[test]
    fn compact_appends_truncated_line_when_truncated() {
        let nav = Semantic::Navigation(LspNavigationResult {
            locations: vec![rhumbly_adapters::lsp_live::LspLocation {
                path: Some(RelativePath::new("src/lib.rs").expect("rel")),
                external_path: None,
                external: false,
                byte_range: ByteRange::new(0, 1).expect("range"),
                file_hash: "0".repeat(64),
                line: 1,
                column: 1,
                extractor: LIVE_LSP_EXTRACTOR,
                certainty: Certainty::Candidate,
            }],
            rejected_targets: 0,
            certainty: Certainty::Candidate,
            truncated: true,
        });
        let nav_json = serde_json::to_value(&nav).expect("nav json");
        assert_eq!(
            render_value::semantic_value(Operation::Definition, &nav_json, OutputFormat::Compact)
                .expect("compact value"),
            "src/lib.rs:1:1 [candidate]\ntruncated"
        );

        let diags = LspDiagnosticsResult {
            diagnostics: Vec::new(),
            rejected_diagnostics: 0,
            source: None,
            truncated: true,
            unsupported: false,
        };
        let diags_json = serde_json::to_value(&diags).expect("diags json");
        assert_eq!(
            render_value::diagnostics_value(&diags_json, OutputFormat::Compact)
                .expect("compact value"),
            "diagnostics unavailable\ntruncated"
        );

        let unsup = LspDiagnosticsResult {
            diagnostics: Vec::new(),
            rejected_diagnostics: 0,
            source: None,
            truncated: false,
            unsupported: true,
        };
        let unsup_json = serde_json::to_value(&unsup).expect("unsup json");
        assert_eq!(
            render_value::diagnostics_value(&unsup_json, OutputFormat::Compact)
                .expect("compact value"),
            "workspace diagnostics unsupported by server"
        );
    }

    #[test]
    fn compact_appends_the_note_of_a_diagnostic() {
        let report = serde_json::json!({
            "diagnostics": [{
                "path": "app/Sale.php", "line": 3, "column": 9, "certainty": "verified_static",
                "severity": "error", "code": "P1013", "message": "Undefined method 'user'.",
                "note": "likely false"
            }],
            "source": "push"
        });
        assert_eq!(
            render_value::diagnostics_value(&report, OutputFormat::Compact).expect("compact value"),
            "app/Sale.php:3:9 [error] (P1013): Undefined method 'user'. [likely false]"
        );
    }

    #[test]
    fn compact_escapes_certainty_and_severity_control_sequences() {
        let nav_json = serde_json::json!({
            "locations": [{
                "path": "src/lib.rs",
                "line": 1,
                "column": 2,
                "certainty": "cand\x1b[31m"
            }],
            "certainty": "cand\x1b[31m"
        });
        assert_eq!(
            render_value::semantic_value(Operation::Definition, &nav_json, OutputFormat::Compact)
                .expect("compact nav"),
            "src/lib.rs:1:2 [cand\\u{1b}[31m]"
        );

        let empty_nav_json = serde_json::json!({
            "locations": [],
            "certainty": "unres\x1b[31m\nnext"
        });
        assert_eq!(
            render_value::semantic_value(
                Operation::Definition,
                &empty_nav_json,
                OutputFormat::Compact
            )
            .expect("compact empty nav"),
            "unres\\u{1b}[31m\\u{a}next"
        );

        let diag_json = serde_json::json!({
            "diagnostics": [{
                "path": "src/lib.rs",
                "line": 1,
                "column": 2,
                "severity": "warn\x1b[31m",
                "code": "W1",
                "message": "msg"
            }],
            "source": "push"
        });
        assert_eq!(
            render_value::diagnostics_value(&diag_json, OutputFormat::Compact)
                .expect("compact diag"),
            "src/lib.rs:1:2 [warn\\u{1b}[31m] (W1): msg"
        );
    }

    fn sample_location(line: usize) -> rhumbly_adapters::lsp_live::LspLocation {
        rhumbly_adapters::lsp_live::LspLocation {
            path: Some(RelativePath::new("src/lib.rs").expect("rel")),
            external_path: None,
            external: false,
            byte_range: ByteRange::new(0, 1).expect("range"),
            file_hash: "0".repeat(64),
            line,
            column: 1,
            extractor: LIVE_LSP_EXTRACTOR,
            certainty: Certainty::Candidate,
        }
    }

    fn sample_symbol(
        name: &str,
        line: usize,
        children: Vec<LspDocumentSymbol>,
    ) -> LspDocumentSymbol {
        LspDocumentSymbol {
            location: sample_location(line),
            name: name.to_owned(),
            kind: 12,
            children,
        }
    }

    #[test]
    fn limit_marks_truncated_when_dropping_locations_or_symbols() {
        let mut nav_within = Semantic::Navigation(LspNavigationResult {
            locations: vec![sample_location(1), sample_location(2)],
            rejected_targets: 0,
            certainty: Certainty::Candidate,
            truncated: false,
        });
        nav_within.limit(2);
        assert!(matches!(
            nav_within,
            Semantic::Navigation(ref r) if r.locations.len() == 2 && !r.truncated
        ));

        let mut nav_over = Semantic::Navigation(LspNavigationResult {
            locations: vec![sample_location(1), sample_location(2)],
            rejected_targets: 0,
            certainty: Certainty::Candidate,
            truncated: false,
        });
        nav_over.limit(1);
        assert!(matches!(
            nav_over,
            Semantic::Navigation(ref r) if r.locations.len() == 1 && r.truncated
        ));

        let mut syms_nested = Semantic::Symbols(LspDocumentSymbolResult {
            symbols: vec![sample_symbol(
                "outer",
                1,
                vec![
                    sample_symbol("inner_a", 2, vec![]),
                    sample_symbol("inner_b", 3, vec![]),
                ],
            )],
            rejected_symbols: 0,
            truncated: false,
        });
        syms_nested.limit(2);
        match syms_nested {
            Semantic::Symbols(ref r) => {
                assert!(r.truncated);
                assert_eq!(r.symbols.len(), 1);
                assert_eq!(r.symbols[0].children.len(), 1);
                assert_eq!(r.symbols[0].children[0].name, "inner_a");
            }
            _ => unreachable!("expected symbols"),
        }
    }
}
