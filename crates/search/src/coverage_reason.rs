use rhumbly_core::RelativePath;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct CoverageReason {
    pub reason: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<RelativePath>,
}

pub(crate) fn note(
    reasons: &mut Vec<CoverageReason>,
    reason: &'static str,
    path: Option<&RelativePath>,
) {
    let index = reasons.iter().position(|entry| entry.reason == reason);
    let index = index.unwrap_or_else(|| {
        reasons.push(CoverageReason {
            reason,
            paths: Vec::new(),
        });
        reasons.len() - 1
    });
    let Some(path) = path else {
        return;
    };
    if reasons[index].paths.contains(path) {
        return;
    }
    let listed: usize = reasons.iter().map(|entry| entry.paths.len()).sum();
    if listed == 5 {
        // Preserve a stale example even when earlier extraction issues used the slots.
        if reason != "stale" || !reasons[index].paths.is_empty() {
            return;
        }
        if let Some(previous) = reasons
            .iter_mut()
            .rev()
            .find(|entry| !entry.paths.is_empty())
        {
            previous.paths.pop();
        }
    }
    reasons[index].paths.push(path.clone());
}
