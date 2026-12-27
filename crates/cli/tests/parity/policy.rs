pub fn retry_lsp_failure<T>(
    needs: Option<&str>,
    mut measure: impl FnMut() -> T,
    failed: impl Fn(&T) -> bool,
) -> T {
    let first = measure();
    if needs == Some("lsp") && failed(&first) {
        return measure();
    }
    first
}

pub fn missing_tool_is_required(needs: &str, require_lsp: bool) -> bool {
    needs == "lsp" && require_lsp
}

/// Launch exit codes meaning the indexer was found but its runtime was not: 127 is a
/// missing interpreter behind an `env` shebang (scip-php needing `php`), 150 is a .NET
/// app host that found no runtime (scip-dotnet without `DOTNET_ROOT`).
const UNLAUNCHABLE_EXITS: [&str; 2] = ["exit status: 127", "exit status: 150"];

/// An indexer that could not start on this host is an environment gap, not an Rhumbly
/// failure: it is a skip unless `RHUMBLY_PARITY_REQUIRE_SCIP=1` (set on CI hosts that
/// provision every indexer) demands it.
pub fn indexer_could_not_launch(reason: &str) -> bool {
    UNLAUNCHABLE_EXITS.iter().any(|code| reason.contains(code))
}

/// Only operations Intelephense's free tier lacks may fall back. Any other unsupported
/// PHP row is a regression and must stay visible.
pub fn uses_alternative_php_server(row: &str) -> bool {
    matches!(
        row,
        "ide.analyze_calls"
            | "ide.rename_refactoring"
            | "ide.apply_quick_fix"
            | "ide.optimize_imports"
    )
}
