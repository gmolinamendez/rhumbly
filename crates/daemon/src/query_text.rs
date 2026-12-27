use crate::graph::escaped;
use rhumbly_core::RelativePath;
use rhumbly_search::query::{Evidence, QueryReport, Range};
use rhumbly_store::LanguageCoverage;
use std::fmt;

pub(crate) struct Text<'a>(pub(crate) &'a QueryReport);

impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let report = self.0;
        let (count, unit) = report
            .rows
            .as_ref()
            .map_or((report.results.len(), "matches"), |rows| {
                (rows.len(), "rows")
            });
        write!(
            f,
            "rhumbly.query.v1  {}  {count} {unit}",
            report.freshness.as_str()
        )?;
        if let Some(reason) = report.truncation.reason {
            write!(f, "  truncated ({reason})")?;
        }
        f.write_str(&extraction_coverage_text(
            report
                .coverage
                .iter()
                .map(|(language, counts)| (*language, counts)),
        ))?;
        for note in &report.coverage_notes {
            write!(
                f,
                "\n{} ({}=0) {}",
                note.reason,
                note.setting,
                note.roots
                    .iter()
                    .map(|root| escaped(root))
                    .collect::<Vec<_>>()
                    .join(", ")
            )?;
        }
        if let (Some(columns), Some(rows)) = (&report.columns, &report.rows) {
            return table(f, columns, rows);
        }
        paths(f, report)
    }
}

fn table(
    f: &mut fmt::Formatter<'_>,
    columns: &[String],
    rows: &[std::collections::BTreeMap<String, serde_json::Value>],
) -> fmt::Result {
    write!(f, "\n{}", columns.join("\t"))?;
    for row in rows {
        writeln!(f)?;
        for (index, column) in columns.iter().enumerate() {
            if index > 0 {
                write!(f, "\t")?;
            }
            if let Some(value) = row.get(column) {
                if let Some(text) = value.as_str() {
                    write!(f, "{}", escaped(text))?;
                } else {
                    write!(f, "{}", escaped(&value.to_string()))?;
                }
            }
        }
    }
    Ok(())
}

fn paths(f: &mut fmt::Formatter<'_>, report: &QueryReport) -> fmt::Result {
    for result in &report.results {
        for (index, node) in result.nodes.iter().enumerate() {
            if let Some(edge) = index
                .checked_sub(1)
                .and_then(|index| result.edges.get(index))
            {
                let kind = edge.kind.as_str();
                let arrow = if edge.reversed {
                    format!("<-[{kind}]-")
                } else {
                    format!("-[{kind}]->")
                };
                write!(f, "\n    {arrow} {}", edge.resolver)?;
                location(
                    f,
                    Some(&edge.path),
                    Some(&edge.byte_range),
                    &edge.provenance,
                )?;
            }
            write!(
                f,
                "\n  {}={} {} {}",
                node.alias,
                escaped(&node.qualified_name),
                node.language,
                node.kind.as_str()
            )?;
            location(
                f,
                node.path.as_ref(),
                node.byte_range.as_ref(),
                &node.provenance,
            )?;
        }
    }
    Ok(())
}

fn location(
    f: &mut fmt::Formatter<'_>,
    path: Option<&RelativePath>,
    range: Option<&Range>,
    evidence: &Evidence,
) -> fmt::Result {
    if let Some(path) = path {
        write!(f, " ({}", escaped(path.as_str()))?;
        if let Some(range) = range {
            write!(f, ":{}..{}", range.start, range.end)?;
        }
        write!(f, ")")?;
    }
    write!(f, " {}", evidence.certainty.as_str())?;
    Ok(())
}

/// Files that are named instead of only counted, per language and kind.
const NAMED_FILES: usize = 2;

pub(crate) fn extraction_coverage_text<'a>(
    coverage: impl Iterator<Item = (&'a str, &'a LanguageCoverage)>,
) -> String {
    let (mut scope, mut files, mut incomplete) = (Vec::new(), 0, Vec::new());
    for (language, counts) in coverage {
        scope.push(language);
        files += counts.files;
        let kinds = [
            (counts.partial, "partly", counts.partial_paths.iter()),
            (counts.failed, "failed", counts.failed_paths.iter()),
            (counts.missing(), "not at all", counts.missing_paths.iter()),
        ];
        let kinds: Vec<_> = kinds
            .into_iter()
            .filter(|(count, ..)| *count > 0)
            .map(|(count, label, paths)| (count, label, named(count, paths)))
            .collect();
        if let Some(((count, label, paths), rest)) = kinds.split_first() {
            let mut text = format!(
                "{language} {count} of {} files {label}{paths}",
                counts.files
            );
            for (count, label, paths) in rest {
                text.push_str(&format!(" and {count} {label}{paths}"));
            }
            incomplete.push(text);
        }
    }
    match scope[..] {
        _ if !incomplete.is_empty() => format!("  not fully parsed: {}", incomplete.join(", ")),
        [language] if files == 0 => format!("  no {language} files indexed"),
        [_, ..] if files == 0 => "  no files in a supported language indexed".to_owned(),
        _ => String::new(),
    }
}

fn named<'a>(count: usize, paths: impl Iterator<Item = &'a RelativePath>) -> String {
    let paths: Vec<_> = paths.map(|path| escaped(path.as_str())).collect();
    if count > NAMED_FILES || paths.is_empty() {
        return String::new();
    }
    format!(" ({})", paths.join(", "))
}

#[cfg(test)]
mod tests {
    use super::{LanguageCoverage, extraction_coverage_text};

    #[test]
    fn every_kind_of_incomplete_file_is_counted_once_per_language() {
        let go = LanguageCoverage {
            files: 9,
            extracted: 5,
            partial: 3,
            failed: 1,
            ..LanguageCoverage::default()
        };
        let rust = LanguageCoverage {
            files: 2,
            extracted: 2,
            ..LanguageCoverage::default()
        };
        assert_eq!(
            extraction_coverage_text([("rust", &rust), ("go", &go)].into_iter()),
            "  not fully parsed: go 3 of 9 files partly and 1 failed and 3 not at all"
        );
        assert_eq!(extraction_coverage_text([("rust", &rust)].into_iter()), "");
        assert_eq!(extraction_coverage_text(std::iter::empty()), "");
    }
}
