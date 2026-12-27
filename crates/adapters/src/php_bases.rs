use crate::{AdapterError, ExtractLimits, calls::receiver_type, names, parse};
use rhumbly_core::{ByteRange, Language, MAX_BASES_PER_TYPE};
use std::time::{Duration, Instant};

/// One explicit PHP inheritance clause entry.
pub struct PhpBase {
    pub name: String,
    pub range: ByteRange,
    pub implements: bool,
}

/// Recovers PHP clause kinds and byte ranges from a verified type declaration.
/// The stored base list also contains trait uses, which these clauses exclude.
pub fn php_bases(
    source: &[u8],
    declaration: ByteRange,
    timeout: Duration,
) -> Result<Vec<PhpBase>, AdapterError> {
    PhpBaseClauses::parse(source, timeout)?.for_declaration(declaration)
}

/// Parsed PHP source for recovering multiple declaration clauses without reparsing.
pub struct PhpBaseClauses<'a> {
    source: &'a [u8],
    tree: tree_sitter::Tree,
}

impl<'a> PhpBaseClauses<'a> {
    pub fn parse(source: &'a [u8], timeout: Duration) -> Result<Self, AdapterError> {
        let limits = ExtractLimits::default();
        if source.len() > limits.max_input_bytes {
            return Err(AdapterError::InputTooLarge);
        }
        let tree = parse(
            Language::Php,
            source,
            Instant::now(),
            timeout.min(limits.timeout),
        )?;
        Ok(Self { source, tree })
    }

    pub fn for_declaration(&self, declaration: ByteRange) -> Result<Vec<PhpBase>, AdapterError> {
        let start = usize::try_from(declaration.start()).map_err(|_| AdapterError::ParseFailed)?;
        let end = usize::try_from(declaration.end()).map_err(|_| AdapterError::ParseFailed)?;
        let node = self
            .tree
            .root_node()
            .named_descendant_for_byte_range(start, end)
            .filter(|node| node.start_byte() == start && node.end_byte() == end)
            .ok_or(AdapterError::ParseFailed)?;
        let mut bases = Vec::new();
        let mut cursor = node.walk();
        for clause in node.named_children(&mut cursor) {
            let implements = match clause.kind() {
                "base_clause" => false,
                "class_interface_clause" => true,
                _ => continue,
            };
            let mut children = clause.walk();
            for entry in clause
                .named_children(&mut children)
                .filter(|entry| !entry.is_extra())
            {
                if bases.len() == MAX_BASES_PER_TYPE {
                    return Ok(bases);
                }
                if let (Some(name), Some(range)) = (
                    receiver_type::type_name(Language::Php, self.source, entry),
                    names::range(entry),
                ) {
                    bases.push(PhpBase {
                        name,
                        range,
                        implements,
                    });
                }
            }
        }
        Ok(bases)
    }
}
