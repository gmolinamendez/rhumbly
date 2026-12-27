use anyhow::{Context, bail};
use rhumbly_core::{Language, RelativePath};
use rhumbly_search::{
    BudgetFormat, DEFAULT_LIMIT, MAX_BUDGET_BYTES, MAX_LIMIT,
    symbols::{SymbolRequest, find_symbols},
};
use std::{path::Path, time::Duration};

pub(super) fn resolve_symbol(
    repo: &Path,
    symbol: &str,
    path_filter: Option<&RelativePath>,
    language: Option<Language>,
    timeout: Duration,
) -> anyhow::Result<(RelativePath, usize)> {
    let request = SymbolRequest {
        query: symbol.to_owned(),
        kinds: Vec::new(),
        language,
        ignore_case: false,
        limit: if path_filter.is_some() {
            MAX_LIMIT
        } else {
            DEFAULT_LIMIT
        },
        budget_bytes: MAX_BUDGET_BYTES,
        format: BudgetFormat::Json,
        strict: false,
        timeout,
    };
    let report = find_symbols(repo, &request)?;
    let matches: Vec<_> = report
        .results
        .into_iter()
        .filter(|hit| path_filter.is_none_or(|path| &hit.path == path))
        .collect();
    match matches.as_slice() {
        [] => bail!(
            "symbol '{symbol}' not found in index; run rhumbly index or supply --path --line --col"
        ),
        [hit] => {
            let offset = usize::try_from(hit.name_range.start())
                .context("symbol byte offset exceeds platform address size")?;
            Ok((hit.path.clone(), offset))
        }
        many => {
            let candidates: Vec<String> = many
                .iter()
                .take(5)
                .map(|hit| format!("{} ({}:{})", hit.qualified_name, hit.path, hit.line))
                .collect();
            let suffix = if many.len() > 5 {
                format!(" (and {} more)", many.len() - 5)
            } else {
                String::new()
            };
            bail!(
                "symbol '{symbol}' is ambiguous ({} matches); qualify the name or pass --path: {}{suffix}",
                many.len(),
                candidates.join(", ")
            )
        }
    }
}
