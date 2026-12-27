use super::{
    bindings::Bindings,
    scan::{Allowance, Path, Range, field_text, range_of, walk},
};
use crate::names;
use tree_sitter::Node;

pub(super) fn collect(
    root: Node<'_>,
    source: &[u8],
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let regions = namespace_regions(root, allowance)?;
    walk(
        root,
        |_| false,
        allowance,
        |path, node, allowance| {
            let Some(region) = region_at(&regions, node.start_byte()) else {
                return Some(());
            };
            match node.kind() {
                "function_definition" => {
                    if let Some(name) = field_text(node, "name", source) {
                        let proven = is_unconditional(path);
                        bindings.add_function(name, region, node.start_byte(), proven);
                    }
                }
                "namespace_use_declaration" => {
                    function_imports(node, source, region, allowance, bindings)?;
                }
                _ => {}
            }
            Some(())
        },
    )
}

/// The part of the file that each namespace covers, in source order.
fn namespace_regions(root: Node<'_>, allowance: &mut Allowance) -> Option<Vec<Range>> {
    let mut regions = vec![range_of(root)];
    for child in root.named_children(&mut root.walk()) {
        allowance.charge()?;
        if child.kind() != "namespace_definition" {
            continue;
        }
        if let Some(previous) = regions.last_mut() {
            previous.1 = previous.1.min(child.start_byte());
        }
        regions.push(match child.child_by_field_name("body") {
            Some(body) => range_of(body),
            None => (child.start_byte(), root.end_byte()),
        });
    }
    Some(regions)
}

fn region_at(regions: &[Range], position: usize) -> Option<Range> {
    let index = regions.partition_point(|region| region.0 <= position);
    regions
        .get(index.checked_sub(1)?)
        .copied()
        .filter(|region| position < region.1)
}

/// A function inside `if (!function_exists(..))` or another function may never be declared.
fn is_unconditional(path: &Path<'_>) -> bool {
    path.depth() == 1
        || path.ancestor_is(1, "compound_statement") && path.ancestor_is(2, "namespace_definition")
}

fn function_imports(
    node: Node<'_>,
    source: &[u8],
    region: Range,
    allowance: &mut Allowance,
    bindings: &mut Bindings,
) -> Option<()> {
    let declared_kind = field_text(node, "type", source);
    let clauses = node.child_by_field_name("body").unwrap_or(node);
    for clause in clauses.named_children(&mut clauses.walk()) {
        allowance.charge()?;
        let kind = field_text(clause, "type", source).or(declared_kind);
        if clause.kind() != "namespace_use_clause"
            || !kind.is_some_and(|kind| kind.eq_ignore_ascii_case("function"))
        {
            continue;
        }
        let name =
            field_text(clause, "alias", source).or_else(|| imported_function(clause, source));
        if let Some(name) = name {
            bindings.add_binding(name, region);
        }
    }
    Some(())
}

fn imported_function<'source>(clause: Node<'_>, source: &'source [u8]) -> Option<&'source str> {
    let name = clause
        .named_children(&mut clause.walk())
        .find(|part| matches!(part.kind(), "name" | "qualified_name"))?;
    names::source_text(source, name)?.rsplit('\\').next()
}
