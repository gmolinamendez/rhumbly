use super::Keys;
use toml_edit::{Document, Item, TableLike, Value};

pub(super) fn parse(source: &str, keys: &mut Keys<'_, '_>) -> bool {
    let Ok(document) = Document::parse(source) else {
        return false;
    };
    let Some(table) = document.as_item().as_table() else {
        return false;
    };
    walk(table, &mut Vec::new(), keys);
    true
}

fn walk(table: &dyn TableLike, parents: &mut Vec<String>, keys: &mut Keys<'_, '_>) {
    if !keys.out.depth_allowed(parents.len() + 1) {
        return;
    }
    for (name, _) in table.iter() {
        if keys.out.expired() {
            return;
        }
        let Some((key, item)) = table.get_key_value(name) else {
            continue;
        };
        if let Some(span) = key.span() {
            keys.add(parents, name, span);
        }
        parents.push(name.to_owned());
        match item {
            Item::Table(table) => walk(table, parents, keys),
            Item::ArrayOfTables(tables) => {
                for table in tables.iter() {
                    walk(table, parents, keys);
                }
            }
            Item::Value(value) => walk_value(value, parents, keys),
            Item::None => {}
        }
        parents.pop();
    }
}

fn walk_value(value: &Value, parents: &mut Vec<String>, keys: &mut Keys<'_, '_>) {
    if keys.out.expired() || !keys.out.depth_allowed(parents.len() + 1) {
        return;
    }
    match value {
        Value::InlineTable(table) => walk(table, parents, keys),
        Value::Array(array) => {
            parents.push("[]".to_owned());
            for entry in array.iter() {
                walk_value(entry, parents, keys);
            }
            parents.pop();
        }
        _ => {}
    }
}
