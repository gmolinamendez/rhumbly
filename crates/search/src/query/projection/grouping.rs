use super::{Expression, Projection, Record, ValueSource, reserve, value_cost};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) struct Group {
    values: Vec<Value>,
    accs: Vec<Accumulator>,
}

#[derive(Default)]
struct Accumulator {
    count: u64,
    collected: Vec<Value>,
    distinct: BTreeSet<String>,
}

impl Group {
    pub(super) fn new(values: Vec<Value>) -> Self {
        let accs = (0..values.len()).map(|_| Accumulator::default()).collect();
        Self { values, accs }
    }

    pub(super) fn memory_cost(&self) -> usize {
        value_cost(&self.values) + size_of_val(self.accs.as_slice()) + 128
    }

    pub(super) fn add(
        &mut self,
        used: &mut usize,
        projection: &Projection,
        bindings: &dyn ValueSource,
    ) -> bool {
        enum Pending {
            Count(Option<String>),
            Collect(Value, Option<String>),
        }
        // Stage distinct keys and collected items so a memory cap cannot partially mutate a row.
        let mut updates = Vec::new();
        let mut cost = 0usize;
        for (index, (_, expression)) in projection.items.iter().enumerate() {
            match expression {
                Expression::Count { value, distinct } => {
                    let value = value.as_ref().map(|access| bindings.value(access));
                    if value.as_ref().is_some_and(Value::is_null) {
                        continue;
                    }
                    let key = value.filter(|_| *distinct).map(|value| value.to_string());
                    if let Some(key) = &key {
                        if self.accs[index].distinct.contains(key) {
                            continue;
                        }
                        cost += key.len() + 64;
                    }
                    updates.push((index, Pending::Count(key)));
                }
                Expression::Collect { value, distinct } => {
                    let val = bindings.value(value);
                    if val.is_null() {
                        continue;
                    }
                    let serialized = val.to_string();
                    let key = if *distinct {
                        if self.accs[index].distinct.contains(&serialized) {
                            continue;
                        }
                        cost += serialized.len() + 64;
                        Some(serialized)
                    } else {
                        cost += serialized.len() + size_of::<Value>() + 16;
                        None
                    };
                    updates.push((index, Pending::Collect(val, key)));
                }
                Expression::Value(_) => {}
            }
        }
        if !reserve(used, cost) {
            return false;
        }
        for (index, item) in updates {
            match item {
                Pending::Count(key) => {
                    self.accs[index].count += 1;
                    if let Some(key) = key {
                        self.accs[index].distinct.insert(key);
                    }
                }
                Pending::Collect(val, key) => {
                    self.accs[index].collected.push(val);
                    if let Some(key) = key {
                        self.accs[index].distinct.insert(key);
                    }
                }
            }
        }
        true
    }

    pub(super) fn record(self, projection: &Projection) -> Record {
        let mut values = self.values;
        for ((index, (_, expression)), acc) in projection.items.iter().enumerate().zip(self.accs) {
            match expression {
                Expression::Count { .. } => values[index] = acc.count.into(),
                Expression::Collect { .. } => values[index] = Value::Array(acc.collected),
                Expression::Value(_) => {}
            }
        }
        Record {
            values,
            ..Record::default()
        }
    }
}
