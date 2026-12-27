//! Calls that change the exports of a script without an assignment to them.

use super::{node_text, script::ScriptState, script_exports::rooted_in_exports, string_specifier};
use tree_sitter::Node;

/// `eval` and `Object.assign(exports, ...)` can replace any export. `Object.defineProperty` names
/// the one that it replaces.
pub(super) fn visit_call(call: Node<'_>, state: &mut ScriptState<'_>) {
    let Some(function) = call.child_by_field_name("function") else {
        return;
    };
    let name = match function.kind() {
        "identifier" | "member_expression" => node_text(state.source, function),
        _ => None,
    };
    let arguments = call.child_by_field_name("arguments");
    let argument = |index| arguments.and_then(|list| list.named_child(index));
    let on_exports = || argument(0).is_some_and(|target| rooted_in_exports(target, state.source));
    match name {
        Some("eval") => state.complete = false,
        Some("Object.assign" | "Object.defineProperties") if on_exports() => {
            state.complete = false;
        }
        Some("Object.defineProperty") if on_exports() => {
            match argument(1).and_then(|key| string_specifier(state.source, key)) {
                Some(key) => state.export_opaque(&key),
                None => state.complete = false,
            }
        }
        _ => {}
    }
}

/// `delete exports.name`
pub(super) fn deletes_export(node: Node<'_>, source: &[u8]) -> bool {
    node.child_by_field_name("operator")
        .is_some_and(|operator| operator.kind() == "delete")
        && node
            .child_by_field_name("argument")
            .is_some_and(|target| rooted_in_exports(target, source))
}
