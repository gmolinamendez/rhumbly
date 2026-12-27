use crate::{SearchError, SearchMode, SearchRequest};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};

/// Compiled regex size limit in bytes.
const REGEX_SIZE_LIMIT: usize = 10 * (1 << 20);
/// Lazy DFA cache limit in bytes.
const DFA_SIZE_LIMIT: usize = 64 * (1 << 20);

/// Builds the content matcher: escaped for literal and auto, Rust regex syntax otherwise.
/// The line terminator is configured so patterns that can match a newline are rejected.
pub(crate) fn content_matcher(request: &SearchRequest) -> Result<RegexMatcher, SearchError> {
    builder()
        .case_insensitive(request.ignore_case)
        .fixed_strings(request.mode != SearchMode::Regex)
        .build(&request.pattern)
        .map_err(SearchError::InvalidPattern)
}

/// A literal name anchored to identifier boundaries, with the same ASCII folding as name lookup.
pub(crate) fn identifier_matcher(
    name: &str,
    ignore_case: bool,
) -> Result<RegexMatcher, SearchError> {
    let name = regex::escape(name);
    let pattern = if ignore_case {
        format!("(?i-u:{name})")
    } else {
        name
    };
    builder()
        .word(true)
        .build(&pattern)
        .map_err(SearchError::InvalidPattern)
}

fn builder() -> RegexMatcherBuilder {
    let mut builder = RegexMatcherBuilder::new();
    builder
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(DFA_SIZE_LIMIT)
        .line_terminator(Some(b'\n'));
    builder
}
