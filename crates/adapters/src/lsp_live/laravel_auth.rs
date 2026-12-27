//! Recognizes a false "undefined method" report on Laravel's `auth()` helper.
//!
//! `auth()` is declared to return `Factory|Guard`. At runtime `AuthManager::__call` forwards
//! every other method to the default guard, which Intelephense cannot see.

use super::diagnostics::LspDiagnostic;
use std::path::Path;

pub(super) const FORWARDED_AUTH_CALL: &str =
    "likely false: Laravel forwards auth() calls to the guard";

const UNDEFINED_METHOD: &str = "P1013";
const HELPERS: &str = "vendor/laravel/framework/src/Illuminate/Foundation/helpers.php";

/// Public methods of Laravel's guard contracts and its session guard.
const GUARD_METHODS: &[&str] = &[
    "attempt",
    "attemptWhen",
    "authenticate",
    "basic",
    "check",
    "forgetUser",
    "getLastAttempted",
    "getName",
    "getProvider",
    "getRecallerName",
    "getSession",
    "getUser",
    "guest",
    "hasUser",
    "id",
    "login",
    "loginUsingId",
    "logout",
    "logoutCurrentDevice",
    "logoutOtherDevices",
    "once",
    "onceBasic",
    "onceUsingId",
    "setUser",
    "user",
    "validate",
    "viaRemember",
];

/// Explains a diagnostic that contradicts Laravel's forwarding, without changing it.
pub(super) fn forwarded_call_note(
    root: &Path,
    source: &str,
    diagnostic: &LspDiagnostic,
) -> Option<&'static str> {
    if diagnostic.code.as_deref() != Some(UNDEFINED_METHOD)
        || diagnostic.source.as_deref() != Some("intelephense")
    {
        return None;
    }
    let path = diagnostic.location.path.as_ref()?;
    let start = usize::try_from(diagnostic.location.byte_range.start()).ok()?;
    let end = usize::try_from(diagnostic.location.byte_range.end()).ok()?;
    let method = source.get(start..end)?;
    let forwarded = GUARD_METHODS
        .iter()
        .any(|name| name.eq_ignore_ascii_case(method))
        && follows_auth_helper(source.get(..start)?)
        && !names_another_auth(source)
        && has_laravel(&root.join(path.as_str()), root);
    forwarded.then_some(FORWARDED_AUTH_CALL)
}

/// Whether the text ends with a call of the global `auth` function and an arrow.
fn follows_auth_helper(before: &str) -> bool {
    let receiver = || {
        let call = before.trim_end().strip_suffix("->")?;
        let call = call.strip_suffix('?').unwrap_or(call).trim_end();
        let (callee, arguments) = call.strip_suffix(')')?.rsplit_once('(')?;
        let callee = callee.trim_end().strip_suffix("auth")?;
        (!arguments.contains(')')).then_some(callee)
    };
    receiver().is_some_and(|callee| {
        let qualifier = callee.strip_suffix('\\').unwrap_or(callee);
        let joined = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '\\' | '$');
        !qualifier.ends_with(joined)
            && !callee.trim_end().ends_with("->")
            && !callee.trim_end().ends_with("::")
    })
}

/// Whether the file declares or imports its own function named `auth`.
fn names_another_auth(source: &str) -> bool {
    source.contains("function auth(")
        || source.lines().any(|line| {
            line.split_once("use function ").is_some_and(|(_, names)| {
                names
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .any(|name| name == "auth")
            })
        })
}

fn has_laravel(file: &Path, root: &Path) -> bool {
    file.ancestors()
        .skip(1)
        .take_while(|directory| directory.starts_with(root))
        .any(|directory| directory.join(HELPERS).is_file())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::lsp_live::{diagnostics::ground_diagnostics, documents::LoadedSource};
    use rhumbly_core::RelativePath;
    use serde_json::json;

    /// Reports the text between the `[` and `]` markers as an undefined method.
    fn note(marked: &str, code: &str, laravel: bool) -> Option<&'static str> {
        let root = tempfile::tempdir().expect("tempdir");
        if laravel {
            let helpers = root.path().join("backend").join(HELPERS);
            std::fs::create_dir_all(helpers.parent().expect("parent")).expect("directories");
            std::fs::write(helpers, "<?php").expect("helpers");
        }
        let start = marked.find('[').expect("start marker");
        let end = marked.find(']').expect("end marker") - 1;
        let text = marked.replace(['[', ']'], "");
        let line = text[..start].matches('\n').count();
        let column = start - text[..start].rfind('\n').map_or(0, |at| at + 1);
        let source = LoadedSource::new(text);
        let item = json!({
            "range": {
                "start": {"line": line, "character": column},
                "end": {"line": line, "character": column + end - start},
            },
            "severity": 1, "code": code, "source": "intelephense", "message": "Undefined method",
        });
        let path = RelativePath::new("backend/app/Sale.php").expect("path");
        let report = ground_diagnostics(&path, &source, &[item], None, 10).expect("grounded");
        forwarded_call_note(root.path(), &source.text, &report.diagnostics[0])
    }

    #[test]
    fn explains_guard_methods_on_the_auth_helper() {
        for call in [
            "<?php auth()->[user]();",
            "<?php\nreturn $actor ?? \\auth()\n    ->[id]();",
            "<?php auth('web')?->[logout]();",
        ] {
            assert_eq!(
                note(call, "P1013", true),
                Some(FORWARDED_AUTH_CALL),
                "{call}"
            );
        }
    }

    #[test]
    fn leaves_other_reports_alone() {
        for call in [
            "<?php auth()->[usr]();",
            "<?php $this->auth()->[user]();",
            "<?php Api::auth()->[user]();",
            "<?php myauth()->[user]();",
            "<?php \\App\\auth()->[user]();",
            "<?php $auth()->[user]();",
            "<?php auth()->user()->[id]();",
            "<?php $sale->[user]();",
            "<?php use function App\\auth;\nauth()->[user]();",
            "<?php\nuse function App\\{auth, other};\nauth()->[user]();",
            "<?php function auth() {}\nauth()->[user]();",
        ] {
            assert_eq!(note(call, "P1013", true), None, "{call}");
        }
        assert_eq!(note("<?php auth()->[user]();", "P1005", true), None);
        assert_eq!(note("<?php auth()->[user]();", "P1013", false), None);
    }
}
