use crate::output::escaped;
use rhumbly_search::calls::{EndpointDefinition, PathEndpoint};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct EndpointFields<'a> {
    role: &'static str,
    name: &'a str,
    matched: Matched,
    definitions: Vec<DefinitionFields<'a>>,
}

#[derive(Serialize)]
struct Matched {
    count: usize,
    at_least: bool,
}

#[derive(Serialize)]
struct DefinitionFields<'a> {
    path: &'a str,
    line: u64,
    column: u64,
    qualified_name: &'a str,
    used: bool,
}

impl<'a> From<&'a PathEndpoint> for EndpointFields<'a> {
    fn from(endpoint: &'a PathEndpoint) -> Self {
        Self {
            role: endpoint.role,
            name: &endpoint.name,
            matched: Matched {
                count: endpoint.matched.count,
                at_least: endpoint.matched.at_least,
            },
            definitions: endpoint
                .definitions
                .iter()
                .map(|definition| DefinitionFields {
                    path: definition.path.as_str(),
                    line: definition.line,
                    column: definition.column,
                    qualified_name: &definition.qualified_name,
                    used: definition.used,
                })
                .collect(),
        }
    }
}

/// `path_dropped` means a path was found and left out because it exceeds the budget.
pub(super) fn notice(endpoint: &PathEndpoint, path_dropped: bool) -> String {
    let count = endpoint.matched.count;
    let lower_bound = if endpoint.matched.at_least {
        "at least "
    } else {
        ""
    };
    let name = escaped(&endpoint.name);
    let chosen = match endpoint
        .definitions
        .first()
        .filter(|definition| definition.used)
    {
        Some(definition) => format!("used {}", label(definition)),
        None if endpoint.on_path => "one is on the reported path".to_owned(),
        None if path_dropped => "the path found does not fit the budget".to_owned(),
        None => "none is on a path that was found".to_owned(),
    };
    let mut others: Vec<_> = endpoint
        .definitions
        .iter()
        .filter(|definition| !definition.used)
        .take(3)
        .map(label)
        .collect();
    let remaining = count.saturating_sub(usize::from(endpoint.on_path) + others.len());
    if remaining > 0 && !others.is_empty() {
        others.push(format!("and {remaining} more"));
    }
    let alternatives = if others.is_empty() {
        String::new()
    } else {
        format!("; others: {}", others.join(", "))
    };
    format!(
        "`{name}` matches {lower_bound}{count} definitions; {chosen}{alternatives}; use a qualified name to choose"
    )
}

fn label(definition: &EndpointDefinition) -> String {
    format!(
        "{}:{}:{} {}",
        escaped(definition.path.as_str()),
        definition.line,
        definition.column,
        escaped(&definition.qualified_name)
    )
}
