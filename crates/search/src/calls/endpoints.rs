use super::{DefinitionCount, EndpointDefinition, PathEndpoint, Root, cost, state::State};
use crate::symbols::SymbolHit;

pub(super) struct Endpoint<'a> {
    name: &'a str,
    matched: DefinitionCount,
    definitions: Vec<EndpointDefinition>,
}

impl<'a> Endpoint<'a> {
    pub(super) fn new(name: &'a str, matched: DefinitionCount, roots: &[Root]) -> Self {
        let definitions = if matched.count > 1 {
            roots
                .iter()
                .take(10)
                .map(|(_, hit)| location(hit, false))
                .collect()
        } else {
            Vec::new()
        };
        Self {
            name,
            matched,
            definitions,
        }
    }

    pub(super) fn report(
        self,
        state: &mut State<'_, '_>,
        role: &'static str,
        used: Option<&SymbolHit>,
    ) {
        if self.matched.count <= 1 {
            return;
        }
        let used = used.map(|hit| location(hit, true));
        let on_path = used.is_some();
        let remaining = self.definitions.into_iter().filter(|candidate| {
            used.as_ref().is_none_or(|used| {
                candidate.path != used.path
                    || candidate.line != used.line
                    || candidate.column != used.column
            })
        });
        let format = state.request.format;
        let definitions = used
            .iter()
            .cloned()
            .chain(remaining)
            .take(10)
            .take_while(|definition| {
                state
                    .pack
                    .detail(cost::endpoint_definition(format, definition))
            })
            .collect();
        state.endpoints.push(PathEndpoint {
            role,
            name: self.name.to_owned(),
            matched: self.matched,
            definitions,
            on_path,
        });
    }
}

fn location(hit: &SymbolHit, used: bool) -> EndpointDefinition {
    EndpointDefinition {
        path: hit.path.clone(),
        line: hit.line,
        column: hit.column,
        qualified_name: hit.qualified_name.clone(),
        used,
    }
}
