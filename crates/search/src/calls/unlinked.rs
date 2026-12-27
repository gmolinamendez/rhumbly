//! Calls that share the queried method name but give no evidence of their receiver's class.

use super::{DefinitionCount, UnlinkedCall, UnlinkedCalls, cost, state::State};
use rhumbly_core::RelativePath;
use rhumbly_store::CallReference;
use std::collections::BTreeSet;

const EXAMPLES: usize = 3;

#[derive(Default)]
pub(super) struct Unlinked {
    sites: BTreeSet<(RelativePath, u64)>,
    examples: Vec<CallReference>,
}

impl State<'_, '_> {
    pub(super) fn note_unknown_receiver(&mut self, row: &CallReference) {
        let site = (row.path.clone(), row.reference.name_range.start());
        if self.unlinked.sites.insert(site) && self.unlinked.examples.len() < EXAMPLES {
            self.unlinked.examples.push(row.clone());
        }
    }

    /// `at_least` says that some rows were never examined.
    pub(super) fn unlinked_calls(&mut self, at_least: bool) -> UnlinkedCalls {
        let unlinked = std::mem::take(&mut self.unlinked);
        let mut examples = Vec::new();
        for row in &unlinked.examples {
            let Some((site, _)) = self.reference(row) else {
                continue;
            };
            let call = UnlinkedCall {
                path: site.path,
                line: site.line,
                column: site.column,
            };
            if self
                .pack
                .detail(cost::unlinked_call(self.request.format, &call))
            {
                examples.push(call);
            }
        }
        UnlinkedCalls {
            count: DefinitionCount {
                count: unlinked.sites.len(),
                at_least,
            },
            examples,
        }
    }
}
