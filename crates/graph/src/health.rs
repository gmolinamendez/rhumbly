use crate::{Evidence, GraphProjection};

impl GraphProjection {
    pub fn unused_imports_truncated(&self) -> bool {
        self.imports_truncated
    }

    /// Source-grounded candidates from hash-matched files in this projection.
    pub fn unused_imports(&self) -> &[(Evidence, String)] {
        &self.unused_imports
    }
}
