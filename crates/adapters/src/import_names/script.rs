use super::{
    Collector, ExtractedImportNames, new_allowance, node_range, node_text, script_dynamic,
    script_export, script_exports, script_require, string_specifier,
};
use crate::calls::plain_scope::scan::{Allowance, Path, Range, range_of, walk};
use rhumbly_core::{ByteRange, ExtractedImportName, MAX_IMPORT_NAMES};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use tree_sitter::Node;

pub(super) enum PendingRow {
    Direct {
        row: ExtractedImportName,
        binding: Option<(Range, usize)>,
    },
    ExportIdent {
        exported: String,
        local_ref: String,
        range: ByteRange,
    },
}

pub(super) struct ScriptState<'a> {
    pub(super) source: &'a [u8],
    pub(super) pending: Vec<PendingRow>,
    pub(super) complete: bool,
    /// Names exported with a value that is no plain name, so nothing can link to them.
    opaque: HashSet<String>,
    /// Top-level local import bindings: `Some((imported, module))` if unique, `None` if ambiguous.
    pub(super) top_imports: HashMap<String, Option<(String, String)>>,
}

impl<'a> ScriptState<'a> {
    /// Whether another row may be kept. The cap applies here and not only to the result,
    /// because a small file can repeat a long module name many times.
    fn has_room(&mut self) -> bool {
        let room = self.pending.len() + self.opaque.len() < MAX_IMPORT_NAMES;
        self.complete &= room;
        room
    }

    /// Records `exports.name = <expression>`.
    pub(super) fn export_opaque(&mut self, name: &str) {
        if self.has_room() {
            self.opaque.insert(name.to_owned());
        }
    }

    pub(super) fn record_import(
        &mut self,
        local: String,
        exported: Option<String>,
        imported: String,
        module: String,
        range: ByteRange,
        binding: (Range, usize),
    ) {
        if !self.has_room() {
            return;
        }
        self.top_imports
            .entry(local.clone())
            .and_modify(|slot| *slot = None)
            .or_insert_with(|| Some((imported.clone(), module.clone())));
        self.pending.push(PendingRow::Direct {
            row: ExtractedImportName {
                local: Some(local),
                exported,
                imported,
                module: Some(module),
                range,
            },
            binding: Some(binding),
        });
    }

    pub(super) fn push_direct(&mut self, row: ExtractedImportName) {
        if self.has_room() {
            self.pending.push(PendingRow::Direct { row, binding: None });
        }
    }

    pub(super) fn push_export_ident(
        &mut self,
        exported: String,
        local_ref: String,
        range: ByteRange,
    ) {
        if self.has_room() {
            self.pending.push(PendingRow::ExportIdent {
                exported,
                local_ref,
                range,
            });
        }
    }
}

pub(super) fn extract(
    root: Node<'_>,
    source: &[u8],
    started: Instant,
    timeout: Duration,
) -> ExtractedImportNames {
    let mut allowance = new_allowance(started, timeout);
    let mut state = ScriptState {
        source,
        pending: Vec::new(),
        complete: !root.has_error(),
        opaque: HashSet::new(),
        top_imports: HashMap::new(),
    };
    let finished = walk(
        root,
        |_| false,
        &mut allowance,
        |path, node, allowance| visit(path, node, allowance, &mut state),
    )
    .is_some();
    state.complete &= finished;
    finalize(root, state)
}

fn finalize(root: Node<'_>, state: ScriptState<'_>) -> ExtractedImportNames {
    let mut collector = Collector::new(root);
    if !state.complete {
        collector.mark_incomplete();
    }
    for item in state.pending {
        match item {
            PendingRow::Direct { row, binding } => {
                collector.push(row, binding);
            }
            PendingRow::ExportIdent {
                exported,
                local_ref,
                range,
            } => {
                let (imported, module) = match state.top_imports.get(&local_ref) {
                    Some(Some((imp, module))) => (imp.clone(), Some(module.clone())),
                    _ => (local_ref, None),
                };
                collector.push(
                    ExtractedImportName {
                        local: None,
                        exported: Some(exported),
                        imported,
                        module,
                        range,
                    },
                    None,
                );
            }
        }
    }
    // The last write wins at run time, and the order of the writes is not followed.
    let overwritten = collector
        .rows
        .iter()
        .filter_map(|row| row.exported.as_ref())
        .any(|name| state.opaque.contains(name));
    if overwritten {
        collector.mark_incomplete();
    }
    collector.finish()
}

fn visit(
    path: &Path<'_>,
    node: Node<'_>,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    match node.kind() {
        "import_statement" if path.depth() == 1 => visit_import(node, false, allowance, state)?,
        "export_statement" if path.depth() == 1 => script_export::visit(node, allowance, state)?,
        "lexical_declaration" | "variable_declaration" if path.depth() == 1 => {
            script_require::visit_top_var(node, false, allowance, state)?;
        }
        "assignment_expression" | "augmented_assignment_expression" => {
            script_exports::visit_assignment(path, node, allowance, state)?;
        }
        "call_expression" => script_dynamic::visit_call(node, state),
        "unary_expression" if script_dynamic::deletes_export(node, state.source) => {
            state.complete = false;
        }
        _ => {}
    }
    Some(())
}

pub(super) fn has_token(node: Node<'_>, token: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| !child.is_named() && child.kind() == token)
}

pub(super) fn find_child<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| child.kind() == kind)
}

pub(super) fn visit_import(
    node: Node<'_>,
    is_export: bool,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    if node.has_error() {
        state.complete = false;
        return Some(());
    }
    if has_token(node, "type") {
        return Some(());
    }
    if let Some(req) = find_child(node, "import_require_clause") {
        return script_require::visit_ts_import_require(node, req, is_export, state);
    }
    let Some(source_node) = node.child_by_field_name("source") else {
        return Some(());
    };
    let Some(module) = string_specifier(state.source, source_node) else {
        state.complete = false;
        return Some(());
    };
    let Some(clause) = find_child(node, "import_clause") else {
        return Some(());
    };
    visit_import_clause(node.start_byte(), clause, &module, allowance, state)
}

fn visit_import_clause(
    stmt_start: usize,
    clause: Node<'_>,
    module: &str,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut cursor = clause.walk();
    for child in clause.named_children(&mut cursor) {
        allowance.charge()?;
        match child.kind() {
            "identifier" => {
                record_default_or_ns(stmt_start, child, child, "default", module, state)
            }
            "namespace_import" => match find_child(child, "identifier") {
                Some(ident) => record_default_or_ns(stmt_start, child, ident, "*", module, state),
                None => state.complete = false,
            },
            "named_imports" => visit_named_imports(stmt_start, child, module, allowance, state)?,
            _ => {}
        }
    }
    Some(())
}

fn record_default_or_ns(
    stmt_start: usize,
    span: Node<'_>,
    ident: Node<'_>,
    imported: &str,
    module: &str,
    state: &mut ScriptState<'_>,
) {
    let (Some(local), Some(range)) = (node_text(state.source, ident), node_range(span)) else {
        state.complete = false;
        return;
    };
    state.record_import(
        local.to_owned(),
        None,
        imported.to_owned(),
        module.to_owned(),
        range,
        (range_of(ident), stmt_start),
    );
}

fn visit_named_imports(
    stmt_start: usize,
    named: Node<'_>,
    module: &str,
    allowance: &mut Allowance,
    state: &mut ScriptState<'_>,
) -> Option<()> {
    let mut cursor = named.walk();
    for spec in named.named_children(&mut cursor) {
        allowance.charge()?;
        if spec.kind() != "import_specifier" || has_token(spec, "type") {
            continue;
        }
        let name_node = spec
            .child_by_field_name("name")
            .filter(|node| node.kind() == "identifier");
        let alias_node = spec.child_by_field_name("alias");
        let Some(name_node) =
            name_node.filter(|_| alias_node.is_none_or(|node| node.kind() == "identifier"))
        else {
            state.complete = false;
            continue;
        };
        let local_node = alias_node.unwrap_or(name_node);
        let (Some(imported), Some(local), Some(range)) = (
            node_text(state.source, name_node),
            node_text(state.source, local_node),
            node_range(spec),
        ) else {
            state.complete = false;
            continue;
        };
        state.record_import(
            local.to_owned(),
            None,
            imported.to_owned(),
            module.to_owned(),
            range,
            (range_of(local_node), stmt_start),
        );
    }
    Some(())
}
