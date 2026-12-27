//! Upper bounds on the bytes call results occupy in the format being rendered.
//!
//! JSON bounds are the fixed text of the largest value in the real shape (20-digit numbers,
//! 64-character digests, longest labels, deepest nesting) plus the escaped length of every
//! string. Compact bounds add up the pieces of the printed lines. The tests in `rhumbly-cli`
//! render the worst case in each format and assert that these charges cover it.

mod grouped;
pub use grouped::{CompactCalleesBudget, CompactCallersBudget, CompactRefsBudget, shown_resolver};

use super::{CallSite, CallerLink, CandidateTarget};
use crate::{
    BudgetFormat,
    budget::digits,
    symbols::{SymbolHit, definition_line},
};
use rhumbly_core::Certainty;

/// Name-only candidates listed per call site unless every candidate is requested.
pub const CANDIDATE_SAMPLE: usize = 3;
/// Resolution label of a link backed by nothing but the callee's name.
pub(super) const NAME_MATCH: &str = "name_match";

/// Fixed JSON bytes of each value with empty strings.
struct Fixed {
    /// A call site that is an entry of the top-level `results` array.
    root_site: usize,
    /// A call site inside a caller link or callee entry.
    nested_site: usize,
    /// A definition in a top-level array, a caller header or a callee's definition.
    definition: usize,
    /// A definition inside a link, a callee's target list or a candidate sample.
    nested_definition: usize,
    /// A caller link beyond its site and target, including the group wrapper.
    link: usize,
    /// A callee entry beyond its site and definition, including its candidate group.
    callee: usize,
    /// A target entry beyond its definition.
    target: usize,
}

const JSON: Fixed = Fixed {
    root_site: 862,
    nested_site: 1_070,
    definition: 770,
    nested_definition: 870,
    link: 420,
    callee: 360,
    target: 112,
};

const JSONL: Fixed = Fixed {
    root_site: 640,
    nested_site: 640,
    definition: 540,
    nested_definition: 540,
    link: 230,
    callee: 370,
    target: 110,
};

/// Bytes `text` can occupy in JSON or in escaped compact output, whichever is larger.
/// For text whose output format is not known when it is measured.
pub fn output_len(text: &str) -> usize {
    text.chars()
        .map(|character| {
            let mut buffer = [0; 4];
            let text = character.encode_utf8(&mut buffer);
            BudgetFormat::Json
                .text_len(text)
                .max(BudgetFormat::Compact.text_len(text))
        })
        .sum()
}

fn fixed(format: BudgetFormat) -> Option<&'static Fixed> {
    match format {
        BudgetFormat::Compact => None,
        BudgetFormat::Json => Some(&JSON),
        BudgetFormat::Jsonl => Some(&JSONL),
    }
}

fn site_strings(format: BudgetFormat, site: &CallSite) -> usize {
    let text = |text: &str| format.text_len(text);
    text(site.path.as_str())
        + text(&site.name)
        + text(&site.snippet)
        + site.qualifier.as_deref().map_or(0, text)
        + site.receiver_type.as_deref().map_or(0, text)
        + site
            .enclosing
            .as_ref()
            .map_or(0, |enclosing| text(&enclosing.qualified_name))
        + text(&site.provenance.extractor)
}

fn definition_strings(format: BudgetFormat, hit: &SymbolHit) -> usize {
    format.text_len(hit.path.as_str())
        + format.text_len(&hit.name)
        + format.text_len(&hit.qualified_name)
        + format.text_len(&hit.signature)
        + format.text_len(&hit.provenance.extractor)
}

/// `path:line:column: name  snippet`
fn site_line(site: &CallSite) -> usize {
    let format = BudgetFormat::Compact;
    format.text_len(site.path.as_str())
        + digits(site.line)
        + digits(site.column)
        + format.text_len(&site.name)
        + format.snippet_len(&site.snippet)
        + ":::   ".len()
}

/// `path:line:column name  certainty resolution resolver`
fn candidate_line(target: &CandidateTarget) -> usize {
    definition_line(&target.definition)
        + label(target.certainty)
        + target.resolution.len()
        + BudgetFormat::Compact.text_len(&target.resolver)
        + "    ".len()
}

fn label(certainty: Certainty) -> usize {
    certainty.as_str().len()
}

/// Smallest charge any site or link can carry, used to stop before grounding a row.
pub(super) fn site_minimum(format: BudgetFormat) -> usize {
    fixed(format).map_or(0, |fixed| fixed.root_site)
}

/// Bytes charged for one call site in JSON/JSONL `rhumbly refs`. Compact uses [`CompactRefsBudget`].
pub fn site_cost(format: BudgetFormat, site: &CallSite) -> usize {
    match fixed(format) {
        Some(fixed) => fixed.root_site + site_strings(format, site),
        None => 0,
    }
}

/// Bytes charged for one definition matched by the query.
pub fn definition_cost(format: BudgetFormat, hit: &SymbolHit) -> usize {
    match fixed(format) {
        Some(fixed) => fixed.definition + definition_strings(format, hit),
        None => "definition \n".len() + definition_line(hit),
    }
}

/// Bytes charged once for the caller of a group. Compact output groups callers by file instead.
pub fn caller_cost(format: BudgetFormat, caller: &SymbolHit) -> usize {
    match format {
        BudgetFormat::Compact => 0,
        BudgetFormat::Json | BudgetFormat::Jsonl => definition_cost(format, caller),
    }
}

/// Bytes charged for one caller link in JSON/JSONL, excluding [`caller_cost`].
/// Compact uses [`CompactCallersBudget`].
pub fn link_cost(format: BudgetFormat, link: &CallerLink, _caller: Option<&SymbolHit>) -> usize {
    if fixed(format).is_some() {
        // A candidate group repeats the callee name beside its site.
        return step_cost(format, &link.site, &link.target) + format.text_len(&link.site.name);
    }
    0
}

/// Bytes charged for the start of a call path and its wrapper.
pub fn path_cost(format: BudgetFormat, start: &SymbolHit) -> usize {
    match format {
        BudgetFormat::Compact => "start \n".len() + definition_line(start),
        // The wrapper indents the start one level deeper than a root definition.
        BudgetFormat::Json => 256 + definition_cost(format, start),
        BudgetFormat::Jsonl => 32 + definition_cost(format, start),
    }
}

/// Bytes charged for one step of a call path.
pub fn step_cost(format: BudgetFormat, site: &CallSite, target: &CandidateTarget) -> usize {
    match fixed(format) {
        Some(fixed) => {
            fixed.link
                + fixed.nested_site
                + site_strings(format, site)
                + fixed.nested_definition
                + definition_strings(format, &target.definition)
                + format.text_len(&target.resolver)
        }
        None => site_line(site) + candidate_line(target) + "  -> \n".len(),
    }
}

/// Bytes charged for one callee entry in JSON/JSONL without its targets.
/// Compact uses [`CompactCalleesBudget`].
pub fn callee_cost(format: BudgetFormat, site: &CallSite, definition: &SymbolHit) -> usize {
    match fixed(format) {
        Some(fixed) => {
            fixed.callee
                + fixed.nested_site
                + site_strings(format, site)
                + format.text_len(&site.name)
                + definition_cost(format, definition)
        }
        None => 0,
    }
}

/// Bytes charged for one listed candidate target in JSON/JSONL.
/// Compact uses [`CompactCalleesBudget`].
pub fn target_cost(format: BudgetFormat, target: &CandidateTarget) -> usize {
    match fixed(format) {
        Some(fixed) => {
            fixed.target
                + fixed.nested_definition
                + definition_strings(format, &target.definition)
                + format.text_len(&target.resolver)
        }
        None => 0,
    }
}

/// Charges the location and name, including their repeated appearance in a notice.
pub(super) fn endpoint_definition(
    format: BudgetFormat,
    definition: &super::EndpointDefinition,
) -> usize {
    located(
        format,
        definition.path.as_str(),
        &definition.qualified_name,
        digits(definition.line) + digits(definition.column),
    )
}

/// Charges one example of a call that was not linked, in the notice and in its own field.
pub(super) fn unlinked_call(format: BudgetFormat, call: &super::UnlinkedCall) -> usize {
    located(
        format,
        call.path.as_str(),
        "",
        digits(call.line) + digits(call.column),
    )
}

fn located(format: BudgetFormat, path: &str, name: &str, location: usize) -> usize {
    let notice = |text: &str| {
        // JSON notices also escape the backslash of each terminal escape.
        if matches!(format, BudgetFormat::Compact) {
            format.text_len(text)
        } else {
            output_len(text)
                + text
                    .chars()
                    .filter(|character| rhumbly_core::needs_terminal_escape(*character))
                    .count()
        }
    };
    let display = notice(path) + notice(name) + location + 8;
    match format {
        BudgetFormat::Compact => display,
        BudgetFormat::Json => {
            display + format.text_len(path) + format.text_len(name) + location + 160
        }
        BudgetFormat::Jsonl => {
            display + format.text_len(path) + format.text_len(name) + location + 80
        }
    }
}
