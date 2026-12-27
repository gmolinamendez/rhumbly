use super::{
    QueryEdge, QueryMatch, QueryNode,
    clauses::{Access, Property},
    predicate::certainty,
};
use serde_json::Value;
use std::cmp::Ordering;

pub(crate) trait ValueSource {
    fn value(&self, access: &Access) -> Value;
    fn path(&self) -> Option<&QueryMatch>;
}

#[cfg(test)]
pub(crate) struct Bindings<'a> {
    pub(crate) path: &'a QueryMatch,
    // Each boundary names the node at the end of a segment. The same index
    // is the exclusive end of that segment's edge slice.
    pub(crate) boundaries: &'a [usize],
    pub(crate) variable: &'a [bool],
}

#[cfg(test)]
impl ValueSource for Bindings<'_> {
    fn value(&self, access: &Access) -> Value {
        use super::pattern::Binding;
        match access.binding {
            Binding::Node(index) => {
                node_value(&self.path.nodes[self.boundaries[index]], access.property)
            }
            Binding::Edge(index) | Binding::VariableEdge(index) => {
                let edges = &self.path.edges[self.boundaries[index]..self.boundaries[index + 1]];
                if self.variable[index] {
                    Value::Array(
                        edges
                            .iter()
                            .map(|link| edge_value(link, access.property))
                            .collect(),
                    )
                } else {
                    edge_value(&edges[0], access.property)
                }
            }
            Binding::Value => Value::Null,
        }
    }

    fn path(&self) -> Option<&QueryMatch> {
        Some(self.path)
    }
}

pub(crate) fn node_value(node: &QueryNode, property: Option<Property>) -> Value {
    match property {
        Some(Property::Name) => node.name.as_str().into(),
        Some(Property::QualifiedName) => node.qualified_name.as_str().into(),
        Some(Property::Category) => node.category.as_deref().into(),
        Some(Property::Target) => node.target.as_deref().into(),
        Some(Property::Language) => node.language.into(),
        Some(Property::Kind) => node.kind.as_str().into(),
        Some(Property::Path) => node
            .path
            .as_ref()
            .map_or(Value::Null, |path| path.as_str().into()),
        _ => serde_json::to_value(node).unwrap_or(Value::Null),
    }
}

pub(crate) fn edge_value(edge: &QueryEdge, property: Option<Property>) -> Value {
    match property {
        Some(Property::Kind) => edge.kind.as_str().into(),
        Some(Property::Path) => edge.path.as_str().into(),
        Some(Property::Certainty) => edge.provenance.certainty.as_str().into(),
        _ => {
            let mut value = serde_json::to_value(edge).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.remove("reversed");
            }
            value
        }
    }
}

pub(crate) fn compare(left: &Value, right: &Value, by_certainty: bool) -> Ordering {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_u64().cmp(&right.as_u64()),
        (Value::String(left), Value::String(right)) if by_certainty => {
            certainty(left).cmp(&certainty(right))
        }
        (Value::String(left), Value::String(right)) => left.cmp(right),
        (Value::Array(left), Value::Array(right)) => left
            .iter()
            .zip(right)
            .map(|(left, right)| compare(left, right, by_certainty))
            .find(|order| !order.is_eq())
            .unwrap_or_else(|| left.len().cmp(&right.len())),
        (Value::Object(left), Value::Object(right)) => left
            .iter()
            .zip(right)
            .map(|((left_key, left), (right_key, right))| {
                left_key
                    .cmp(right_key)
                    .then_with(|| compare(left, right, false))
            })
            .find(|order| !order.is_eq())
            .unwrap_or_else(|| left.len().cmp(&right.len())),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        _ => sort_type(left).cmp(&sort_type(right)),
    }
}

fn sort_type(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}
