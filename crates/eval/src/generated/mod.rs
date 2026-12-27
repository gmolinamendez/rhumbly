//! Generation and loading of development labels from an independent indexer.
mod build;
mod calls;
mod composer;
mod files;
mod labels;
mod resolve;
mod sample;
mod setup;
mod target;
mod tool;
mod worktree;

use crate::corpus::Repository;
pub use build::{TruthOptions, TruthRecord, TruthStatus, build_truth};
pub(crate) use files::load;
use labels::derive;

#[cfg(test)]
mod call_tests;
#[cfg(test)]
mod load_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod new_language_tests;
