//! Bounded Tree-sitter query compilation and capture streaming.

use crate::{AdapterError, ExtractLimits, grammar::tree_sitter_language, parse_with_dialect};
use rhumbly_core::Language;
use std::{
    ops::{ControlFlow, Range},
    time::{Duration, Instant},
};
use thiserror::Error;
use tree_sitter::{Query, QueryCursor, QueryCursorOptions, QueryCursorState, StreamingIterator};

/// Maximum query size before invoking the grammar compiler.
pub const MAX_AST_QUERY_BYTES: usize = 4096;
/// Maximum number of patterns or named captures in a compiled query.
const MAX_QUERY_ITEMS: usize = 64;
/// Limits the capture lists the cursor can keep in progress.
const CURSOR_MATCH_LIMIT: u32 = 256;
/// Maximum captures examined in one source file.
const FILE_CAPTURE_LIMIT: usize = 4096;

/// An AST query could not be compiled.
#[derive(Debug, Error)]
pub enum AstQueryError {
    /// The input exceeds the compilation byte bound.
    #[error("AST query exceeds {MAX_AST_QUERY_BYTES} bytes")]
    TooLong,
    /// NUL bytes are reserved by the grammar compiler.
    #[error("AST query contains a NUL byte")]
    Nul,
    /// The grammar compiler rejected the query.
    #[error("invalid Tree-sitter query at {}:{}: {}", .0.row + 1, .0.column + 1, .0.message.escape_debug())]
    Invalid(tree_sitter::QueryError),
    /// The compiled query exceeds its structural bounds.
    #[error(
        "AST queries allow at most {MAX_QUERY_ITEMS} patterns and {MAX_QUERY_ITEMS} capture names"
    )]
    TooManyItems,
    /// No capture can produce a source range.
    #[error("AST query must name at least one capture per pattern")]
    MissingCapture,
    /// Rhumbly cannot interpret a client-defined predicate or directive.
    #[error("AST query contains an unsupported predicate or directive")]
    UnsupportedPredicate,
}

/// Why capture iteration finished.
#[derive(Debug, PartialEq, Eq)]
pub enum CaptureStatus {
    /// The cursor exhausted the file.
    Complete,
    /// The caller stopped accepting captures.
    Stopped,
    /// A per-file or cursor cap prevented exhaustive iteration.
    Capped,
}

/// A grammar-specific compiled query.
pub struct AstQuery {
    language: Language,
    query: Option<Query>,
    tsx_query: Option<Query>,
}

impl AstQuery {
    /// Compiles the query with the selected grammar and validates its bounds.
    pub fn compile(language: Language, pattern: &str) -> Result<Self, AstQueryError> {
        if pattern.len() > MAX_AST_QUERY_BYTES {
            return Err(AstQueryError::TooLong);
        }
        if pattern.contains('\0') {
            return Err(AstQueryError::Nul);
        }
        let query = Query::new(&tree_sitter_language(language, false), pattern);
        let tsx_query = (language == Language::TypeScript)
            .then(|| Query::new(&tree_sitter_language(language, true), pattern).ok())
            .flatten();
        let query = match query {
            Ok(query) => Some(query),
            Err(_) if tsx_query.is_some() => None,
            Err(error) => return Err(AstQueryError::Invalid(error)),
        };
        for query in query.iter().chain(tsx_query.iter()) {
            Self::validate(query)?;
        }
        Ok(Self {
            language,
            query,
            tsx_query,
        })
    }

    fn validate(query: &Query) -> Result<(), AstQueryError> {
        if query.pattern_count() > MAX_QUERY_ITEMS || query.capture_names().len() > MAX_QUERY_ITEMS
        {
            return Err(AstQueryError::TooManyItems);
        }
        if query.capture_names().is_empty()
            || (0..query.pattern_count()).any(|index| {
                query
                    .capture_quantifiers(index)
                    .iter()
                    .all(|quantifier| *quantifier == tree_sitter::CaptureQuantifier::Zero)
            })
        {
            return Err(AstQueryError::MissingCapture);
        }
        if (0..query.pattern_count()).any(|index| {
            !query.general_predicates(index).is_empty()
                || !query.property_predicates(index).is_empty()
                || !query.property_settings(index).is_empty()
        }) {
            return Err(AstQueryError::UnsupportedPredicate);
        }
        Ok(())
    }

    /// Stable provenance identifier for capture matches.
    pub const fn extractor(&self) -> &'static str {
        match self.language {
            Language::Rust => "rhumbly.treesitter.rust.ast/1",
            Language::CSharp => "rhumbly.treesitter.csharp.ast/1",
            Language::Php => "rhumbly.treesitter.php.ast/1",
            Language::TypeScript => "rhumbly.treesitter.typescript.ast/1",
            Language::JavaScript => "rhumbly.treesitter.javascript.ast/1",
            Language::Go => "rhumbly.treesitter.go.ast/1",
            Language::Python => "rhumbly.treesitter.python.ast/1",
        }
    }

    /// Parses one bounded file and yields captured byte ranges in cursor order.
    pub fn captures(
        &self,
        source: &str,
        timeout: Duration,
        mut offer: impl FnMut(Range<usize>) -> bool,
    ) -> Result<CaptureStatus, AdapterError> {
        if source.len() > ExtractLimits::default().max_input_bytes {
            return Err(AdapterError::InputTooLarge);
        }
        let started = Instant::now();
        let (tree, tsx) = parse_with_dialect(self.language, source.as_bytes(), started, timeout)?;
        let Some(query) = (if tsx { &self.tsx_query } else { &self.query }) else {
            return Ok(CaptureStatus::Complete);
        };
        let mut cursor = QueryCursor::new();
        cursor.set_match_limit(CURSOR_MATCH_LIMIT);
        let mut progress = |_: &QueryCursorState| {
            if started.elapsed() >= timeout {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        {
            let mut captures = cursor.captures_with_options(
                query,
                tree.root_node(),
                source.as_bytes(),
                QueryCursorOptions::new().progress_callback(&mut progress),
            );
            for count in 0..=FILE_CAPTURE_LIMIT {
                let Some((matched, index)) = captures.next() else {
                    break;
                };
                if started.elapsed() >= timeout {
                    return Err(AdapterError::Timeout);
                }
                if count == FILE_CAPTURE_LIMIT {
                    return Ok(CaptureStatus::Capped);
                }
                if let Some(capture) = matched.captures().get(*index)
                    && !offer(capture.node.byte_range())
                {
                    return Ok(CaptureStatus::Stopped);
                }
            }
        }
        if started.elapsed() >= timeout {
            return Err(AdapterError::Timeout);
        }
        Ok(if cursor.did_exceed_match_limit() {
            CaptureStatus::Capped
        } else {
            CaptureStatus::Complete
        })
    }
}
