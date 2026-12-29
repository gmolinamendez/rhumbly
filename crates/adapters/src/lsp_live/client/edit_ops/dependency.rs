//! Renames that reach into installed dependencies.
//!
//! Such a name belongs to a library: the next install restores the old name there, and other
//! code of the library still uses it. No part of the rename is safe to apply.

use crate::lsp_live::uri::decode_file_uri;
use rhumbly_core::{RelativePath, without_verbatim_prefix};
use serde_json::Value;
use std::path::{Component, Path};

/// The first file of an installed dependency that the server's rename would change.
///
/// Reads the raw answer, because the grounded preview can be cut before it reaches such a file.
/// A rename that starts inside a dependency is deliberate and has no such file.
pub(super) fn first_changed_file(
    root: &Path,
    queried: &RelativePath,
    response: &Value,
) -> Option<RelativePath> {
    if in_dependency(root, Path::new(queried.as_str())) {
        return None;
    }
    let documents = response["documentChanges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|change| change["textDocument"]["uri"].as_str());
    let changes = response["changes"]
        .as_object()
        .into_iter()
        .flat_map(|changes| changes.keys().map(String::as_str));
    documents.chain(changes).find_map(|uri| {
        let path = decode_file_uri(uri).ok()?;
        let relative = path.strip_prefix(without_verbatim_prefix(root)).ok()?;
        in_dependency(root, relative)
            .then(|| RelativePath::new(relative.to_str()?.replace('\\', "/")).ok())
            .flatten()
    })
}

fn in_dependency(root: &Path, relative: &Path) -> bool {
    let mut folder = root.to_path_buf();
    relative.components().any(|component| {
        folder.push(component);
        match component {
            Component::Normal(name) if name == "node_modules" || name == "site-packages" => true,
            // Projects also use this name for their own files, such as Laravel's published views.
            // Composer and Go leave these entries in the folder that they manage.
            Component::Normal(name) if name == "vendor" => {
                folder.join("composer").is_dir() || folder.join("modules.txt").is_file()
            }
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::lsp_live::uri::path_to_file_uri;
    use serde_json::json;
    use std::fs;

    fn changed(queried: &str, edited: &[&str]) -> Option<String> {
        let dir = tempfile::tempdir().expect("workspace");
        let root = dir.path().canonicalize().expect("root");
        fs::create_dir_all(root.join("vendor/composer")).expect("Composer folder");
        fs::create_dir_all(root.join("go/vendor")).expect("Go folder");
        fs::write(root.join("go/vendor/modules.txt"), "").expect("Go module list");
        let relative = |path: &str| RelativePath::new(path).expect("path");
        let uris = edited
            .iter()
            .map(|path| path_to_file_uri(&root, Some(&relative(path))).expect("URI"));
        let documents: Vec<_> = uris
            .clone()
            .map(|uri| json!({"textDocument": {"uri": uri}, "edits": []}))
            .collect();
        let changes: serde_json::Map<_, _> = uris.map(|uri| (uri, json!([]))).collect();
        let found = [
            json!({"documentChanges": documents}),
            json!({"changes": changes}),
        ]
        .map(|response| first_changed_file(&root, &relative(queried), &response));
        assert_eq!(found[0], found[1], "both shapes of an edit count");
        found[0].as_ref().map(|path| path.as_str().to_owned())
    }

    #[test]
    fn finds_files_of_installed_dependencies() {
        for file in [
            "vendor/acme/src/Contract.php",
            "go/vendor/example.com/a/a.go",
            "web/node_modules/lib/index.d.ts",
            ".venv/lib/python3.13/site-packages/lib/api.py",
        ] {
            assert_eq!(
                changed("src/a.php", &["src/a.php", file]),
                Some(file.into())
            );
        }
    }

    #[test]
    fn leaves_project_files_alone() {
        let own = ["src/a.php", "resources/views/vendor/mail/button.blade.php"];
        assert_eq!(changed("src/a.php", &own), None);
        let inside = "vendor/acme/src/Contract.php";
        assert_eq!(changed(inside, &[inside]), None);
    }
}
