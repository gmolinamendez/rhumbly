mod grouping;

use super::{
    Pattern, QueryMatch,
    clauses::{Expression, Order, OrderKey, Projection, Property},
    values::{ValueSource, compare},
};
use grouping::Group;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    mem::size_of,
};

pub(crate) type Row = BTreeMap<String, Value>;
pub(crate) const MEMORY_CAP: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Evaluation {
    records: Vec<Record>,
    groups: BTreeMap<String, Group>,
    seen: BTreeSet<String>,
    used: usize,
    capped: bool,
}

#[derive(Default)]
struct Record {
    values: Vec<Value>,
    order: Vec<Value>,
    path: Option<QueryMatch>,
}

pub(crate) enum OutputRow {
    Path(QueryMatch),
    Projected(Row),
}

impl Pattern {
    pub(crate) fn limit(&self, cli: usize) -> usize {
        self.clauses.limit.map_or(cli, |limit| cli.min(limit))
    }

    pub(crate) fn columns(&self) -> Option<Vec<String>> {
        self.clauses.projection.as_ref().map(|projection| {
            projection
                .items
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        })
    }

    #[cfg(test)]
    pub(crate) fn matches(&self, bindings: &dyn ValueSource) -> bool {
        match self.stages.first() {
            Some(super::Stage::Match { predicate, .. }) => predicate
                .as_ref()
                .is_none_or(|predicate| predicate.matches(bindings)),
            _ => true,
        }
    }

    pub(crate) fn buffers(&self) -> bool {
        !self.clauses.order.is_empty()
            || self
                .clauses
                .projection
                .as_ref()
                .is_some_and(|p| p.distinct || p.aggregates())
    }

    pub(crate) fn project(&self, bindings: &dyn ValueSource) -> Option<Row> {
        self.clauses
            .projection
            .as_ref()
            .map(|projection| projection.row(projection.values(bindings)))
    }
}

impl Projection {
    pub(crate) fn aggregates(&self) -> bool {
        self.items.iter().any(|(_, expression)| {
            matches!(
                expression,
                Expression::Count { .. } | Expression::Collect { .. }
            )
        })
    }

    pub(crate) fn values(&self, bindings: &dyn ValueSource) -> Vec<Value> {
        self.items
            .iter()
            .map(|(_, expression)| match expression {
                Expression::Value(access) => bindings.value(access),
                Expression::Count { .. } | Expression::Collect { .. } => Value::Null,
            })
            .collect()
    }

    pub(crate) fn row(&self, values: Vec<Value>) -> Row {
        self.items
            .iter()
            .map(|(name, _)| name.clone())
            .zip(values)
            .collect()
    }
}

impl Evaluation {
    #[cfg(test)]
    pub(crate) fn set_used_for_test(&mut self, used: usize) {
        self.used = used;
    }

    pub(crate) fn collect_with(
        &mut self,
        projection: Option<&Projection>,
        order_clauses: &[Order],
        bindings: &dyn ValueSource,
    ) -> bool {
        if self.capped {
            return false;
        }
        let values = projection.map_or_else(Vec::new, |p| p.values(bindings));
        if let Some(projection) = projection.filter(|p| p.aggregates()) {
            if !self.group(projection, bindings, values) {
                self.capped = true;
                return false;
            }
            return true;
        }
        if projection.is_some_and(|p| p.distinct) {
            let key = key(&values);
            if self.seen.contains(&key) {
                return true;
            }
            if !reserve(&mut self.used, key.len() + 64) {
                self.capped = true;
                return false;
            }
            self.seen.insert(key);
        }
        let order: Vec<_> = order_clauses
            .iter()
            .filter_map(|order| match &order.key {
                OrderKey::Column(_) => None,
                OrderKey::Expression(access) => Some(bindings.value(access)),
            })
            .collect();
        let path = if projection.is_none() {
            bindings.path().cloned()
        } else {
            None
        };
        let path_cost = path.as_ref().map_or(0, |p| {
            serde_json::to_vec(p).map_or(MEMORY_CAP, |bytes| bytes.len() * 2)
        });
        if !reserve(
            &mut self.used,
            size_of::<Record>() + value_cost(&values) + value_cost(&order) + path_cost,
        ) {
            self.capped = true;
            return false;
        }
        self.records.push(Record {
            values,
            order,
            path,
        });
        true
    }

    /// Returns false if retained sort, grouping or DISTINCT state exceeds its bound.
    pub(crate) fn collect(&mut self, pattern: &Pattern, bindings: &dyn ValueSource) -> bool {
        self.collect_with(
            pattern.clauses.projection.as_ref(),
            &pattern.clauses.order,
            bindings,
        )
    }

    fn group(
        &mut self,
        projection: &Projection,
        bindings: &dyn ValueSource,
        values: Vec<Value>,
    ) -> bool {
        let key = key(&values);
        if let Some(group) = self.groups.get_mut(&key) {
            return group.add(&mut self.used, projection, bindings);
        }
        let mut group = Group::new(values);
        if !reserve(&mut self.used, key.len() + group.memory_cost())
            || !group.add(&mut self.used, projection, bindings)
        {
            return false;
        }
        self.groups.insert(key, group);
        true
    }

    pub(crate) fn finish_with(
        self,
        projection: Option<&Projection>,
        order_clauses: &[Order],
    ) -> impl Iterator<Item = OutputRow> {
        let mut records = self.records;
        if let Some(projection) = projection.filter(|p| p.aggregates()) {
            let mut groups = self.groups;
            if groups.is_empty()
                && projection.items.iter().all(|(_, expression)| {
                    matches!(
                        expression,
                        Expression::Count { .. } | Expression::Collect { .. }
                    )
                })
            {
                groups.insert(
                    String::new(),
                    Group::new(vec![Value::Null; projection.items.len()]),
                );
            }
            records.extend(groups.into_values().map(|group| group.record(projection)));
        }
        if !order_clauses.is_empty() {
            records.sort_by(|left, right| compare_records(projection, order_clauses, left, right));
        }
        records.into_iter().filter_map(move |record| {
            if let Some(projection) = projection {
                Some(OutputRow::Projected(projection.row(record.values)))
            } else {
                record.path.map(OutputRow::Path)
            }
        })
    }

    pub(crate) fn finish(self, pattern: &Pattern) -> impl Iterator<Item = OutputRow> {
        self.finish_with(pattern.clauses.projection.as_ref(), &pattern.clauses.order)
    }
}

fn compare_records(
    projection: Option<&Projection>,
    order_clauses: &[Order],
    left: &Record,
    right: &Record,
) -> std::cmp::Ordering {
    let mut hidden = 0;
    for order in order_clauses {
        let (left, right, ranked) = match &order.key {
            OrderKey::Column(index) => {
                let ranked = projection.is_some_and(|p| {
                    matches!(
                        &p.items[*index].1,
                        Expression::Value(access) if access.property == Some(Property::Certainty)
                    )
                });
                (&left.values[*index], &right.values[*index], ranked)
            }
            OrderKey::Expression(access) => {
                let index = hidden;
                hidden += 1;
                (
                    &left.order[index],
                    &right.order[index],
                    access.property == Some(Property::Certainty),
                )
            }
        };
        let result = compare(left, right, ranked);
        if !result.is_eq() {
            return if order.descending {
                result.reverse()
            } else {
                result
            };
        }
    }
    std::cmp::Ordering::Equal
}

fn key(values: &[Value]) -> String {
    serde_json::to_string(values).unwrap_or_default()
}

fn value_cost(values: &[Value]) -> usize {
    size_of_val(values) + key(values).len() * 3
}

fn reserve(used: &mut usize, cost: usize) -> bool {
    if cost > MEMORY_CAP.saturating_sub(*used) {
        return false;
    }
    *used += cost;
    true
}
