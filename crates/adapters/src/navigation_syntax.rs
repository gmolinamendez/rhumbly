use crate::{AdapterError, ExtractLimits, parse};
use rhumbly_core::{ByteRange, Language};
use std::time::{Duration, Instant};
use tree_sitter::{Node, Tree};

/// A bounded reparse of verified source, using the same dialect as structural extraction.
pub struct NavigationSyntax {
    tree: Tree,
    deadline: Option<Instant>,
    max_depth: usize,
}

impl NavigationSyntax {
    /// Parses source within the extraction input limit and the shorter of the two time limits.
    pub fn parse(
        language: Language,
        source: &[u8],
        timeout: Duration,
    ) -> Result<Self, AdapterError> {
        let limits = ExtractLimits::default();
        if source.len() > limits.max_input_bytes {
            return Err(AdapterError::InputTooLarge);
        }
        let started = Instant::now();
        let tree = parse(language, source, started, timeout.min(limits.timeout))?;
        Ok(Self {
            tree,
            deadline: started.checked_add(timeout),
            max_depth: limits.max_depth,
        })
    }

    /// Whether a range is outside comments and string literal text. A parse error covering
    /// the range, an expired deadline, or depth beyond extraction limits leaves it unclassified.
    pub fn code_at(&self, range: ByteRange) -> Option<bool> {
        let mut in_comment = false;
        let mut in_code = true;
        self.descend(range, |node| {
            let kind = node.kind();
            if kind.contains("comment") {
                in_comment = true;
                in_code = false;
            } else if !in_comment && matches!(kind, "template_substitution" | "interpolation") {
                in_code = true;
            } else if string_text(kind) {
                in_code = false;
            }
        })?;
        Some(in_code)
    }

    fn descend(&self, range: ByteRange, mut visit: impl FnMut(Node<'_>)) -> Option<()> {
        let start = usize::try_from(range.start()).ok()?;
        let end = usize::try_from(range.end()).ok()?;
        let mut cursor = self.tree.walk();
        let mut node = cursor.node();
        if start < node.start_byte() || end > node.end_byte() {
            return None;
        }
        let mut depth = 0usize;
        loop {
            if self.expired() || node.is_error() || node.is_missing() {
                return None;
            }
            visit(node);
            if cursor.goto_first_child_for_byte(start).is_none() {
                return Some(());
            }
            let mut child = cursor.node();
            while child.end_byte() <= start && child.start_byte() == child.end_byte() {
                if child.is_missing() || child.is_error() {
                    return None;
                }
                if !cursor.goto_next_sibling() {
                    return Some(());
                }
                child = cursor.node();
            }
            if child.start_byte() > start || child.end_byte() < end {
                return Some(());
            }
            depth += 1;
            if depth > self.max_depth {
                return None;
            }
            node = child;
        }
    }

    fn expired(&self) -> bool {
        self.deadline.is_some_and(|limit| Instant::now() >= limit)
    }
}

fn string_text(kind: &str) -> bool {
    matches!(
        kind,
        "string"
            | "string_literal"
            | "raw_string_literal"
            | "verbatim_string_literal"
            | "interpolated_string_expression"
            | "template_string"
            | "encapsed_string"
            | "heredoc"
            | "nowdoc"
            | "string_content"
            | "string_fragment"
            | "concatenated_string"
            | "interpreted_string_literal"
            | "char_literal"
            | "character_literal"
            | "rune_literal"
            | "line_string_literal"
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn code_at_leaves_ranges_beyond_extraction_depth_unclassified() {
        let depth = ExtractLimits::default().max_depth;
        let source = format!(
            "fn f() {{ {}target{}; }}",
            "(".repeat(depth),
            ")".repeat(depth)
        );
        let start = source.find("target").unwrap() as u64;
        let range = ByteRange::new(start, start + 6).unwrap();
        let syntax =
            NavigationSyntax::parse(Language::Rust, source.as_bytes(), Duration::from_secs(2))
                .unwrap();

        assert_eq!(syntax.code_at(range), None);
    }

    #[test]
    fn an_expired_deadline_leaves_code_unclassified() {
        let source = "class C { public void Run() {} }";
        let start = source.find("Run").unwrap() as u64;
        let range = ByteRange::new(start, start + 3).unwrap();
        let mut syntax =
            NavigationSyntax::parse(Language::CSharp, source.as_bytes(), Duration::from_secs(2))
                .unwrap();
        syntax.deadline = Some(Instant::now());

        assert_eq!(syntax.code_at(range), None);
    }

    #[test]
    fn code_at_distinguishes_interpolation_from_nested_strings() {
        let source = "const s = `head ${\"inner\"} ${ident}`;";
        let syntax = NavigationSyntax::parse(
            Language::TypeScript,
            source.as_bytes(),
            Duration::from_secs(2),
        )
        .unwrap();
        let at = |needle: &str| {
            let start = source.find(needle).unwrap() as u64;
            ByteRange::new(start, start + needle.len() as u64).unwrap()
        };

        assert_eq!(syntax.code_at(at("head")), Some(false));
        assert_eq!(syntax.code_at(at("inner")), Some(false));
        assert_eq!(syntax.code_at(at("ident")), Some(true));
    }
}
