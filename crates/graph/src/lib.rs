//! Bounded, read-only relationship views over Rhumbly source and build evidence.
#![forbid(unsafe_code)]

mod aggregate;
mod builder;
mod cycles;
mod health;
mod model;
mod paths;
mod project;
mod traversal;

pub use aggregate::{AggregatedEdge, AggregatedView};
pub use builder::{GraphBuilder, GraphError, GraphLimits, INCLUDE_DEPENDENCIES_SETTING};
pub use cycles::Cycles;
pub use model::{
    Edge, EdgeKind, Evidence, GraphFilter, GraphProjection, MAX_NODE_ID_BYTES, Node, NodeId,
    NodeKind,
};
pub use paths::Paths;
pub use project::rust_import_file;
pub use traversal::{Direction, Neighbor, Neighborhood};
