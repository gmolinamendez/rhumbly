use super::{DefinitionCount, INVOCABLE, Root, cost::definition_cost, count, state::State};
use crate::symbols::query::{QualifiedQuery, rank};
use rhumbly_store::{StoreError, SymbolQuery};

impl State<'_, '_> {
    pub(super) fn roots(&mut self, name: &QualifiedQuery) -> Result<Vec<Root>, StoreError> {
        let query = &self.request.query;
        Ok(self.resolve_roots(name, query, true)?.0)
    }

    pub(super) fn resolve_roots(
        &mut self,
        name: &QualifiedQuery,
        query_text: &str,
        pack: bool,
    ) -> Result<(Vec<Root>, DefinitionCount), StoreError> {
        let query = SymbolQuery {
            name: name.name(),
            ignore_case: self.request.ignore_case,
            kinds: INVOCABLE,
        };
        let cap = self.limits().candidate_cap;
        let found = self
            .snapshot
            .definitions(&query, self.request.language, cap + 1);
        let Some(scan) = self.guard(found)? else {
            return Ok((Vec::new(), count(0, 0, true)));
        };
        self.note_lookup(
            scan.cap_hit,
            "candidate_cap",
            scan.omitted_paths,
            scan.invalid,
        );
        let mut rows = scan.definitions;
        rows.truncate(cap);
        rows.retain(|row| name.matches(&row.symbol, self.request.ignore_case));
        let incomplete =
            scan.cap_hit || scan.omitted_paths > 0 || scan.invalid > 0 || self.stopped();
        let matched = count(rows.len(), cap, incomplete);
        if matched.count == 0 && !matched.at_least {
            self.unknown_names.push(query_text.to_owned());
        }
        rows.sort_by(|a, b| rank(&a.symbol, name).cmp(&rank(&b.symbol, name)));
        let mut roots = Vec::new();
        for row in rows {
            if roots.len() == self.limits().node_cap {
                self.reasons.insert("node_cap");
                self.pack.dropped(1);
                break;
            }
            if self.stopped() {
                break;
            }
            let Some(hit) = self.ground.definition(&row) else {
                continue;
            };
            if pack && !self.pack.root(definition_cost(self.request.format, &hit)) {
                break;
            }
            roots.push((row, hit));
        }
        Ok((roots, matched))
    }
}
