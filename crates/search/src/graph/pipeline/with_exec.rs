use super::{PipelineRow, PipelineVal, RowBindings};
use crate::{
    deadline::Deadline,
    query::{
        ValueSource,
        clauses::{Expression, Order, OrderKey, Projection, Property},
        projection::MEMORY_CAP,
        values::compare,
    },
};
use rhumbly_core::Revision;
use rhumbly_graph::GraphProjection;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct WithContext<'a> {
    pub(super) graph: &'a GraphProjection,
    pub(super) revision: Option<&'a Revision>,
    pub(super) deadline: Deadline,
    pub(super) row_cap: usize,
    pub(super) reasons: &'a mut BTreeSet<&'static str>,
    pub(super) timed_out: &'a mut bool,
}

#[derive(Default)]
struct Acc {
    count: u64,
    collected: Vec<Value>,
    distinct: BTreeSet<String>,
}

struct WithGroup {
    pipeline_vals: Vec<PipelineVal>,
    sort_vals: Vec<Value>,
    accs: Vec<Acc>,
}

struct WithRecord {
    pipeline_vals: Vec<PipelineVal>,
    sort_vals: Vec<Value>,
    order_vals: Vec<Value>,
}

pub(super) fn run_with_stage(
    ctx: &mut WithContext<'_>,
    rows: Vec<PipelineRow>,
    projection: &Projection,
    order: &[Order],
    limit: Option<usize>,
    predicate: Option<&crate::query::predicate::Predicate>,
) -> Vec<PipelineRow> {
    let mut records = if projection.aggregates() {
        eval_grouped(ctx, &rows, projection)
    } else {
        eval_flat(ctx, &rows, projection, order)
    };
    if !order.is_empty() {
        records.sort_by(|left, right| compare_with_records(projection, order, left, right));
    }
    if let Some(lim) = limit {
        records.truncate(lim);
    }
    let mut out = Vec::with_capacity(records.len().min(ctx.row_cap));
    for record in records {
        if out.len() >= ctx.row_cap {
            ctx.reasons.insert("row_cap");
            break;
        }
        let bindings: BTreeMap<String, PipelineVal> = projection
            .items
            .iter()
            .map(|(name, _)| name.clone())
            .zip(record.pipeline_vals)
            .collect();
        let candidate = PipelineRow {
            bindings,
            last_chain: None,
        };
        let keep = predicate.is_none_or(|pred| {
            let view = RowBindings {
                graph: ctx.graph,
                revision: ctx.revision,
                row: &candidate,
            };
            pred.matches(&view)
        });
        if keep {
            out.push(candidate);
        }
    }
    out
}

fn eval_flat(
    ctx: &mut WithContext<'_>,
    rows: &[PipelineRow],
    projection: &Projection,
    order: &[Order],
) -> Vec<WithRecord> {
    let mut records = Vec::new();
    let mut seen = BTreeSet::new();
    let mut used = 0usize;
    for row in rows {
        if ctx.deadline.expired() {
            *ctx.timed_out = true;
            break;
        }
        if records.len() >= ctx.row_cap {
            ctx.reasons.insert("row_cap");
            break;
        }
        let view = RowBindings {
            graph: ctx.graph,
            revision: ctx.revision,
            row,
        };
        let sort_vals = projection.values(&view);
        if projection.distinct {
            let key = serde_json::to_string(&sort_vals).unwrap_or_default();
            if seen.contains(&key) {
                continue;
            }
            if used.saturating_add(key.len() + 64) > MEMORY_CAP {
                ctx.reasons.insert("query_memory_cap");
                break;
            }
            used += key.len() + 64;
            seen.insert(key);
        }
        let pipeline_vals: Vec<PipelineVal> = projection
            .items
            .iter()
            .zip(&sort_vals)
            .map(|((_, expr), val)| preserve_val(row, expr, val))
            .collect();
        let order_vals = order
            .iter()
            .filter_map(|item| match &item.key {
                OrderKey::Column(_) => None,
                OrderKey::Expression(access) => Some(view.value(access)),
            })
            .collect();
        let cost = 128 + serde_json::to_string(&sort_vals).map_or(256, |s| s.len() * 3);
        if used.saturating_add(cost) > MEMORY_CAP {
            ctx.reasons.insert("query_memory_cap");
            break;
        }
        used += cost;
        records.push(WithRecord {
            pipeline_vals,
            sort_vals,
            order_vals,
        });
    }
    records
}

fn eval_grouped(
    ctx: &mut WithContext<'_>,
    rows: &[PipelineRow],
    projection: &Projection,
) -> Vec<WithRecord> {
    let mut groups: BTreeMap<String, WithGroup> = BTreeMap::new();
    let mut used = 0usize;
    for row in rows {
        if ctx.deadline.expired() {
            *ctx.timed_out = true;
            break;
        }
        let view = RowBindings {
            graph: ctx.graph,
            revision: ctx.revision,
            row,
        };
        let sort_vals = projection.values(&view);
        let key = group_key(row, projection, &sort_vals);
        if let Some(group) = groups.get_mut(&key) {
            if !accumulate_group(group, projection, &view, &mut used) {
                ctx.reasons.insert("query_memory_cap");
                break;
            }
            continue;
        }
        if groups.len() >= ctx.row_cap {
            ctx.reasons.insert("row_cap");
            break;
        }
        let pipeline_vals: Vec<PipelineVal> = projection
            .items
            .iter()
            .zip(&sort_vals)
            .map(|((_, expr), val)| preserve_val(row, expr, val))
            .collect();
        let mut group = WithGroup {
            pipeline_vals,
            sort_vals,
            accs: (0..projection.items.len())
                .map(|_| Acc::default())
                .collect(),
        };
        let base_cost = key.len() + 256;
        if used.saturating_add(base_cost) > MEMORY_CAP
            || !accumulate_group(&mut group, projection, &view, &mut used)
        {
            ctx.reasons.insert("query_memory_cap");
            break;
        }
        used += base_cost;
        groups.insert(key, group);
    }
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
            WithGroup {
                pipeline_vals: vec![PipelineVal::Null; projection.items.len()],
                sort_vals: vec![Value::Null; projection.items.len()],
                accs: (0..projection.items.len())
                    .map(|_| Acc::default())
                    .collect(),
            },
        );
    }
    groups
        .into_values()
        .map(|mut group| {
            for ((index, (_, expr)), acc) in projection.items.iter().enumerate().zip(group.accs) {
                match expr {
                    Expression::Count { .. } => {
                        let val = Value::from(acc.count);
                        group.sort_vals[index] = val.clone();
                        group.pipeline_vals[index] = PipelineVal::Scalar(val);
                    }
                    Expression::Collect { .. } => {
                        let val = Value::Array(acc.collected);
                        group.sort_vals[index] = val.clone();
                        group.pipeline_vals[index] = PipelineVal::Scalar(val);
                    }
                    Expression::Value(_) => {}
                }
            }
            WithRecord {
                pipeline_vals: group.pipeline_vals,
                sort_vals: group.sort_vals,
                order_vals: Vec::new(),
            }
        })
        .collect()
}

fn accumulate_group(
    group: &mut WithGroup,
    projection: &Projection,
    view: &RowBindings<'_>,
    used: &mut usize,
) -> bool {
    for (index, (_, expr)) in projection.items.iter().enumerate() {
        match expr {
            Expression::Count { value, distinct } => {
                let val = value.as_ref().map(|access| view.value(access));
                if val.as_ref().is_some_and(Value::is_null) {
                    continue;
                }
                if *distinct && let Some(val) = val {
                    let key = val.to_string();
                    if group.accs[index].distinct.contains(&key) {
                        continue;
                    }
                    let cost = key.len() + 64;
                    if used.saturating_add(cost) > MEMORY_CAP {
                        return false;
                    }
                    *used += cost;
                    group.accs[index].distinct.insert(key);
                }
                group.accs[index].count += 1;
            }
            Expression::Collect { value, distinct } => {
                let val = view.value(value);
                if val.is_null() {
                    continue;
                }
                let serialized = val.to_string();
                if *distinct {
                    if group.accs[index].distinct.contains(&serialized) {
                        continue;
                    }
                    let cost = serialized.len() + 64;
                    if used.saturating_add(cost) > MEMORY_CAP {
                        return false;
                    }
                    *used += cost;
                    group.accs[index].distinct.insert(serialized);
                } else {
                    let cost = serialized.len() + 32;
                    if used.saturating_add(cost) > MEMORY_CAP {
                        return false;
                    }
                    *used += cost;
                }
                group.accs[index].collected.push(val);
            }
            Expression::Value(_) => {}
        }
    }
    true
}

fn group_key(row: &PipelineRow, projection: &Projection, sort_vals: &[Value]) -> String {
    let keys: Vec<Value> = projection
        .items
        .iter()
        .zip(sort_vals)
        .map(|((_, expr), val)| match expr {
            Expression::Value(access) if access.property.is_none() => {
                match row.bindings.get(&access.alias) {
                    Some(PipelineVal::Node(id)) => Value::String(id.as_str().to_owned()),
                    _ => val.clone(),
                }
            }
            _ => val.clone(),
        })
        .collect();
    serde_json::to_string(&keys).unwrap_or_default()
}

fn preserve_val(row: &PipelineRow, expr: &Expression, fallback: &Value) -> PipelineVal {
    match expr {
        Expression::Value(access) if access.property.is_none() => row
            .bindings
            .get(&access.alias)
            .cloned()
            .unwrap_or(PipelineVal::Null),
        _ => PipelineVal::Scalar(fallback.clone()),
    }
}

fn compare_with_records(
    projection: &Projection,
    order_clauses: &[Order],
    left: &WithRecord,
    right: &WithRecord,
) -> std::cmp::Ordering {
    let mut hidden = 0;
    for order in order_clauses {
        let (lval, rval, ranked) = match &order.key {
            OrderKey::Column(index) => {
                let ranked = matches!(
                    &projection.items[*index].1,
                    Expression::Value(access) if access.property == Some(Property::Certainty)
                );
                (&left.sort_vals[*index], &right.sort_vals[*index], ranked)
            }
            OrderKey::Expression(access) => {
                let index = hidden;
                hidden += 1;
                (
                    &left.order_vals[index],
                    &right.order_vals[index],
                    access.property == Some(Property::Certainty),
                )
            }
        };
        let result = compare(lval, rval, ranked);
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
