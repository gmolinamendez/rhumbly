use rhumbly_search::impact::{FILES_NOT_COMPARED, NO_CHANGES, TestRecommendation, Uncertainty};
use std::{collections::BTreeSet, fmt::Write as _};

pub(super) fn header(
    schema: &str,
    base: &rhumbly_core::Revision,
    freshness: rhumbly_core::Freshness,
    recommendation: &TestRecommendation,
) -> String {
    let mut text = String::new();
    if recommendation.reasons.contains(NO_CHANGES) {
        let _ = writeln!(
            text,
            "no changes to compare: tracked file contents match {base}"
        );
    }
    if recommendation.reasons.contains(FILES_NOT_COMPARED) {
        let _ = writeln!(
            text,
            "no changes in the files Rhumbly compares with {base}; symlinks, submodules, or tracked files that are ignored or secret were not compared"
        );
    }
    let _ = write!(text, "{schema} {base} → worktree ({})", freshness.as_str());
    text
}

pub(super) fn finish(
    mut text: String,
    uncertainty: &BTreeSet<Uncertainty>,
    recommendation: &TestRecommendation,
    budget: usize,
) -> anyhow::Result<String> {
    let mut notes = String::new();
    for item in uncertainty {
        write!(notes, "\nuncertainty {}", item.reason)?;
        if let Some(detail) = item.detail {
            write!(notes, " ({detail})")?;
        }
    }
    let mut summary = recommendation_line(recommendation);
    if text.len() + notes.len() + summary.len() >= budget {
        let mut conservative = recommendation.clone();
        conservative.require_full_suite("truncated_dependents");
        summary = recommendation_line(&conservative);
        notes.push_str("\nuncertainty truncated (compact budget)");
        let available = budget.saturating_sub(notes.len() + summary.len() + 1);
        if text.len() > available {
            let end = available.saturating_add(1).min(text.len());
            let Some(line_end) = text.as_bytes()[..end]
                .iter()
                .rposition(|&byte| byte == b'\n')
            else {
                anyhow::bail!("impact byte budget cannot fit compact report metadata");
            };
            text.truncate(line_end);
        }
        anyhow::ensure!(
            text.len() + notes.len() + summary.len() < budget,
            "impact byte budget cannot fit compact report metadata"
        );
    }
    text.push_str(&summary);
    text.push_str(&notes);
    Ok(text)
}

fn recommendation_line(recommendation: &TestRecommendation) -> String {
    let mut text = format!("\ntest_recommendation {}", recommendation.scope.as_str());
    for reason in &recommendation.reasons {
        text.push(' ');
        text.push_str(reason);
    }
    text
}
