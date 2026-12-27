use super::{CompactImplementationsBudget, Implementation};
use crate::{
    BudgetFormat, MAX_PATTERN_BYTES, SearchError,
    budget::Collector,
    calls::source::Grounder,
    deadline::Deadline,
    symbols::{SymbolHit, query::QualifiedQuery, result_cost},
};
use rhumbly_core::{ByteRange, Certainty, RelativePath, SymbolKind, language_for_path};
use rhumbly_store::{CallDefinition, CallSnapshot, DefinitionScan, StoreError, SymbolQuery};
use std::collections::{BTreeSet, VecDeque};

const ROW_CAP: usize = 1024;
const NODE_CAP: usize = 1024;
const TARGET_EXAMPLES: usize = 8;

pub(super) enum TargetQuery {
    Name(QualifiedQuery),
    Location(RelativePath, u64),
}

impl TargetQuery {
    pub(super) fn location(query: &str) -> Result<Self, SearchError> {
        if query.len() > MAX_PATTERN_BYTES {
            return Err(SearchError::PatternTooLong);
        }
        let (path, offset) = query[1..]
            .rsplit_once(':')
            .ok_or(SearchError::InvalidSymbolQuery)?;
        let path = RelativePath::new(path).map_err(|_| SearchError::InvalidSymbolQuery)?;
        let offset = offset
            .parse()
            .map_err(|_| SearchError::InvalidSymbolQuery)?;
        Ok(Self::Location(path, offset))
    }
}

pub(super) struct Walk<'a, 'db, 'source> {
    pub(super) snapshot: &'a CallSnapshot<'db>,
    pub(super) ground: Grounder<'source>,
    deadline: Deadline,
    compact_budget: CompactImplementationsBudget,
    pub(super) timed_out: bool,
    pub(super) capped: bool,
}

const TARGET_KINDS: &[SymbolKind] = &[
    SymbolKind::Class,
    SymbolKind::Struct,
    SymbolKind::Record,
    SymbolKind::Interface,
    SymbolKind::Trait,
    SymbolKind::Enum,
    SymbolKind::Method,
];

impl<'a, 'db, 'source> Walk<'a, 'db, 'source> {
    pub(super) fn new(
        snapshot: &'a CallSnapshot<'db>,
        ground: Grounder<'source>,
        deadline: Deadline,
    ) -> Self {
        Self {
            snapshot,
            ground,
            deadline,
            compact_budget: CompactImplementationsBudget::new(),
            timed_out: false,
            capped: false,
        }
    }

    pub(super) fn targets(
        &mut self,
        query: TargetQuery,
    ) -> Result<Vec<(CallDefinition, SymbolHit)>, StoreError> {
        if self.stopped() {
            return Ok(Vec::new());
        }
        let scan = match &query {
            TargetQuery::Name(name) => self.snapshot.definitions(
                &SymbolQuery {
                    name: name.name(),
                    ignore_case: true,
                    kinds: TARGET_KINDS,
                },
                None,
                ROW_CAP,
            ),
            TargetQuery::Location(path, _) => {
                let Some(language) = language_for_path(path) else {
                    return Ok(Vec::new());
                };
                self.snapshot.file_definitions(path, language, ROW_CAP)
            }
        };
        let mut targets = Vec::new();
        for row in self.scan(scan)? {
            if self.stopped() || targets.len() == TARGET_EXAMPLES {
                break;
            }
            let matches = match &query {
                TargetQuery::Name(name) => {
                    let fold = row.symbol.language == "php";
                    (row.symbol.name == name.name()
                        || fold && row.symbol.name.eq_ignore_ascii_case(name.name()))
                        && name.matches(&row.symbol, fold)
                }
                TargetQuery::Location(_, start) => {
                    row.symbol.name_range.map(ByteRange::start) == Some(*start)
                }
            };
            if matches && let Some(hit) = self.ground.definition(&row) {
                targets.push((row, hit));
            }
        }
        Ok(targets)
    }

    pub(super) fn implementations(
        &mut self,
        target: &CallDefinition,
        hit: &SymbolHit,
        depth: usize,
        collector: &mut Collector<Implementation>,
    ) -> Result<(), StoreError> {
        let (owner, member) = if hit.kind == SymbolKind::Method {
            let result = self.snapshot.implementation_owner(target);
            let Some(owner) = self.guard(result)?.flatten() else {
                return Ok(());
            };
            if self.ground.definition(&owner).is_none() {
                return Ok(());
            }
            (owner, Some(target))
        } else {
            (target.clone(), None)
        };
        if !SymbolKind::BASE_TYPES.contains(&owner.symbol.kind) {
            return Ok(());
        }
        let mut seen = BTreeSet::from([key(&owner)]);
        let mut queue = VecDeque::from([(owner, 0)]);
        while let Some((base, level)) = queue.pop_front() {
            if self.stopped() {
                break;
            }
            if collector.is_closed() {
                self.capped = true;
                break;
            }
            let scan = self.snapshot.derived_types(&base, hit.language, ROW_CAP);
            for row in self.scan(scan)? {
                if !self.visit(
                    row,
                    member,
                    level + 1,
                    collector,
                    &mut seen,
                    &mut queue,
                    depth,
                )? {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one breadth-first traversal step"
    )]
    fn visit(
        &mut self,
        row: CallDefinition,
        member: Option<&CallDefinition>,
        level: usize,
        collector: &mut Collector<Implementation>,
        seen: &mut BTreeSet<Key>,
        queue: &mut VecDeque<(CallDefinition, usize)>,
        depth: usize,
    ) -> Result<bool, StoreError> {
        if self.stopped() {
            return Ok(false);
        }
        if collector.is_closed() {
            self.capped = true;
            return Ok(false);
        }
        if seen.contains(&key(&row)) {
            return Ok(true);
        }
        if seen.len() == NODE_CAP {
            self.capped = true;
            return Ok(false);
        }
        seen.insert(key(&row));
        let Some(hit) = self.ground.definition(&row) else {
            return Ok(true);
        };
        if let Some(target) = member {
            self.members(&row, target, level, collector)?;
        } else {
            offer(collector, &mut self.compact_budget, hit, level);
        }
        // A Rust impl block is evidence for a written trait implementation. Its name is the
        // receiver spelling and does not itself introduce a type for later name matching.
        if level < depth && SymbolKind::BASE_TYPES.contains(&row.symbol.kind) {
            queue.push_back((row, level));
        }
        Ok(true)
    }

    fn members(
        &mut self,
        owner: &CallDefinition,
        target: &CallDefinition,
        depth: usize,
        collector: &mut Collector<Implementation>,
    ) -> Result<(), StoreError> {
        let scan = self
            .snapshot
            .implementation_members(owner, &target.symbol.name, ROW_CAP);
        for row in self.scan(scan)? {
            if self.stopped() {
                break;
            }
            if collector.is_closed() {
                self.capped = true;
                break;
            }
            if row.extension_receiver.is_some()
                || row.symbol.language == "csharp"
                    && matches!((row.param_max, target.param_max), (Some(left), Some(right)) if left != right)
            {
                continue;
            }
            if let Some(hit) = self.ground.definition(&row) {
                offer(collector, &mut self.compact_budget, hit, depth);
            }
        }
        Ok(())
    }

    fn scan(
        &mut self,
        result: Result<DefinitionScan, StoreError>,
    ) -> Result<Vec<CallDefinition>, StoreError> {
        let Some(scan) = self.guard(result)? else {
            return Ok(Vec::new());
        };
        self.capped |= scan.cap_hit || scan.omitted_paths > 0;
        self.ground.files.skipped.invalid_index_entries += scan.invalid;
        Ok(scan.definitions)
    }

    fn guard<T>(&mut self, result: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(StoreError::Interrupted) => {
                self.timed_out = true;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn stopped(&mut self) -> bool {
        self.timed_out |= self.deadline.expired();
        self.timed_out
    }
}

type Key = (RelativePath, i64, u32);

fn key(row: &CallDefinition) -> Key {
    (row.symbol.path.clone(), row.extraction_id, row.ordinal)
}

fn offer(
    collector: &mut Collector<Implementation>,
    compact_budget: &mut CompactImplementationsBudget,
    mut definition: SymbolHit,
    depth: usize,
) {
    definition.provenance.certainty = Certainty::Candidate;
    let item = Implementation { definition, depth };
    let format = collector.format();
    let cost = match format {
        BudgetFormat::Compact => compact_budget.cost(&item),
        format => result_cost(format, &item.definition) + 48,
    };
    if let Some(admitted) = collector.offer_costed(item, cost)
        && format == BudgetFormat::Compact
    {
        compact_budget.record(admitted);
    }
}
