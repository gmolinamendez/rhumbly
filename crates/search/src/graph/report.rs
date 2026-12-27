use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn terminal_growth(value: &str) -> usize {
    value
        .chars()
        .filter(|&character| rhumbly_core::needs_terminal_escape(character))
        .map(|character| character.escape_unicode().count() - character.len_utf8())
        .sum()
}

pub(super) fn pretty_cost(value: &impl serde::Serialize) -> usize {
    serde_json::to_vec_pretty(value).map_or(usize::MAX / 2, |bytes| {
        bytes.len() + 4 * bytes.split(|&byte| byte == b'\n').count() + 2
    })
}

pub(super) fn value_growth(row: &BTreeMap<String, Value>) -> usize {
    fn growth(value: &Value) -> usize {
        match value {
            Value::String(value) => terminal_growth(value),
            Value::Array(values) => values.iter().map(growth).sum(),
            Value::Object(object) => object.values().map(growth).sum(),
            _ => 0,
        }
    }
    row.values().map(growth).sum()
}
