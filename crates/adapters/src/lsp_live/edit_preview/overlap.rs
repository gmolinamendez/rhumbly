//! LSP forbids overlapping text edits in one document; a preview must not present them.

use super::LspEditPreview;
use rhumbly_core::{Certainty, RelativePath};
use std::collections::BTreeSet;

type FileKey = (Option<RelativePath>, Option<String>);

/// Orders edits by file and range, and rejects every edit of a file whose ranges overlap.
pub(super) fn reject_overlapping(preview: &mut LspEditPreview) {
    preview.edits.sort_by(|left, right| {
        file_key(left).cmp(&file_key(right)).then_with(|| {
            (left.byte_range.start(), left.byte_range.end())
                .cmp(&(right.byte_range.start(), right.byte_range.end()))
        })
    });
    let overlapping: BTreeSet<FileKey> = preview
        .edits
        .windows(2)
        .filter(|pair| {
            file_key(&pair[0]) == file_key(&pair[1])
                && pair[0].byte_range.end() > pair[1].byte_range.start()
        })
        .map(|pair| file_key(&pair[0]))
        .collect();
    if overlapping.is_empty() {
        return;
    }
    let before = preview.edits.len();
    preview
        .edits
        .retain(|edit| !overlapping.contains(&file_key(edit)));
    preview.rejected_targets += before - preview.edits.len();
    if preview.edits.is_empty() {
        preview.certainty = Certainty::Unresolved;
    }
}

fn file_key(edit: &super::LspPreviewEdit) -> FileKey {
    (edit.path.clone(), edit.external_path.clone())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::lsp_live::{LIVE_LSP_EXTRACTOR, edit_preview::LspPreviewEdit};
    use rhumbly_core::ByteRange;

    fn edit(path: &str, start: u64, end: u64) -> LspPreviewEdit {
        LspPreviewEdit {
            path: Some(RelativePath::new(path).expect("path")),
            external_path: None,
            external: false,
            byte_range: ByteRange::new(start, end).expect("range"),
            line: None,
            resulting_line: None,
            file_hash: "hash".to_owned(),
            revision: "rev".to_owned(),
            new_text: "x".to_owned(),
            extractor: LIVE_LSP_EXTRACTOR,
            certainty: Certainty::Inferred,
        }
    }

    fn preview(edits: Vec<LspPreviewEdit>) -> LspEditPreview {
        LspEditPreview {
            edits,
            unsupported_operations: Vec::new(),
            rejected_targets: 0,
            certainty: Certainty::Inferred,
            truncated: false,
        }
    }

    #[test]
    fn overlapping_file_is_rejected_and_others_kept_in_order() {
        let mut result = preview(vec![
            edit("b.rs", 8, 9),
            edit("a.rs", 0, 10),
            edit("b.rs", 2, 3),
            edit("a.rs", 5, 6),
        ]);
        reject_overlapping(&mut result);
        let kept: Vec<_> = result
            .edits
            .iter()
            .map(|edit| {
                (
                    edit.path.as_ref().map(RelativePath::as_str),
                    edit.byte_range.start(),
                )
            })
            .collect();
        assert_eq!(kept, [(Some("b.rs"), 2), (Some("b.rs"), 8)]);
        assert_eq!(result.rejected_targets, 2);
        assert_eq!(result.certainty, Certainty::Inferred);
    }

    #[test]
    fn touching_ranges_and_inserts_are_not_overlaps() {
        let mut result = preview(vec![
            edit("a.rs", 5, 8),
            edit("a.rs", 5, 5),
            edit("a.rs", 8, 9),
        ]);
        reject_overlapping(&mut result);
        assert_eq!(result.edits.len(), 3);
        assert_eq!(result.rejected_targets, 0);
    }

    #[test]
    fn rejecting_every_edit_clears_certainty() {
        let mut result = preview(vec![edit("a.rs", 0, 4), edit("a.rs", 3, 6)]);
        reject_overlapping(&mut result);
        assert!(result.edits.is_empty());
        assert_eq!(result.certainty, Certainty::Unresolved);
    }
}
