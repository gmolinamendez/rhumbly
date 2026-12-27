use super::super::{escaped, plural};
use rhumbly_search::calls::TextReference;
use std::{
    collections::BTreeMap,
    fmt::{self, Formatter},
};

pub(super) fn text(out: &mut Formatter<'_>, matches: &[TextReference]) -> fmt::Result {
    if matches.is_empty() {
        return Ok(());
    }
    let mut files = BTreeMap::<_, Vec<&TextReference>>::new();
    for hit in matches {
        files.entry(&hit.path).or_default().push(hit);
    }
    let lines = matches.len();
    let count = files.len();
    writeln!(
        out,
        "text only, not links: {lines} {} in {count} {}",
        plural(lines, "line", "lines"),
        plural(count, "file", "files")
    )?;
    for (path, hits) in files {
        write!(out, "  {}: ", escaped(path.as_str()))?;
        numbers(out, hits.iter().map(|hit| hit.line))?;
        if hits.iter().any(|hit| !hit.syntax_filtered) {
            out.write_str("  (plain text matches)")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn numbers(out: &mut Formatter<'_>, lines: impl Iterator<Item = u64>) -> fmt::Result {
    for (index, line) in lines.enumerate() {
        if index > 0 {
            out.write_str(", ")?;
        }
        write!(out, "{line}")?;
    }
    Ok(())
}
