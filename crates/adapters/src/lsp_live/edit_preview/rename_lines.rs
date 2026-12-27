//! Bounded display excerpts from the same bytes used to ground the edits.

use super::{GroundedUri, LoadedSource, LspEditPreview, LspLiveError, LspPreviewEdit};
use std::collections::BTreeMap;

const CONTEXT_BYTES: usize = 72;
const REPLACEMENT_BYTES: usize = 256;
/// Excerpts are for display. They neither use the budget of the edits nor truncate them.
const EXCERPTS_BYTES: usize = 256 * 1024;
const ELLIPSIS: &str = "…";

pub(super) fn add(
    preview: &mut LspEditPreview,
    files: &BTreeMap<GroundedUri, Option<LoadedSource>>,
) -> Result<(), LspLiveError> {
    let mut remaining = EXCERPTS_BYTES;
    for edits in preview.edits.chunk_by_mut(|left, right| {
        left.line == right.line
            && left.path == right.path
            && left.external_path == right.external_path
    }) {
        let first = &edits[0];
        let target = if let Some(path) = &first.path {
            GroundedUri::Workspace(path.clone())
        } else if let Some(path) = &first.external_path {
            GroundedUri::External(path.into())
        } else {
            continue;
        };
        let source = files
            .get(&target)
            .and_then(Option::as_ref)
            .ok_or(LspLiveError::SourceChanged)?;
        let excerpt = resulting_line(&source.text, edits).ok_or(LspLiveError::InvalidPosition)?;
        let Some(left) = remaining.checked_sub(excerpt.len()) else {
            break;
        };
        remaining = left;
        edits[0].resulting_line = Some(excerpt);
    }
    Ok(())
}

fn resulting_line(source: &str, edits: &[LspPreviewEdit]) -> Option<String> {
    let first_start = usize::try_from(edits.first()?.byte_range.start()).ok()?;
    let prefix = source.get(..first_start)?.rsplit(['\r', '\n']).next()?;
    let mut excerpt = String::new();
    append_excerpt(&mut excerpt, prefix.trim_start(), 0, CONTEXT_BYTES);
    let mut previous_end = first_start;
    for edit in edits {
        let start = usize::try_from(edit.byte_range.start()).ok()?;
        let gap = source.get(previous_end..start)?;
        append_excerpt(&mut excerpt, gap, CONTEXT_BYTES, CONTEXT_BYTES);
        append_excerpt(
            &mut excerpt,
            &edit.new_text,
            REPLACEMENT_BYTES,
            CONTEXT_BYTES,
        );
        previous_end = usize::try_from(edit.byte_range.end()).ok()?;
    }
    let suffix = source.get(previous_end..)?.split(['\r', '\n']).next()?;
    append_excerpt(&mut excerpt, suffix, CONTEXT_BYTES, 0);
    Some(excerpt)
}

fn append_excerpt(out: &mut String, text: &str, leading: usize, trailing: usize) {
    if text.len() <= leading + trailing {
        out.push_str(text);
        return;
    }
    let prefix = text.floor_char_boundary(leading);
    let suffix = text.ceil_char_boundary(text.len() - trailing);
    out.push_str(&text[..prefix]);
    out.push_str(ELLIPSIS);
    out.push_str(&text[suffix..]);
}
