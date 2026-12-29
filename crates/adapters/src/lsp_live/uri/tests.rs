#![allow(clippy::expect_used, clippy::panic)]

use super::{canonicalize_workspace_root, decode_file_uri, path_to_file_uri, uri_to_relative_path};
use crate::lsp_live::external::{GroundedUri, TargetScope};
use rhumbly_core::RelativePath;
use std::{fs, path::PathBuf};

struct Fixture {
    _directory: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().expect("tempdir");
    let base = canonicalize_workspace_root(directory.path()).expect("base");
    let root = base.join("ws");
    fs::create_dir_all(root.join("src dir")).expect("workspace");
    fs::write(root.join("src dir/a.rs"), "fn a() {}").expect("file");
    fs::create_dir(base.join("ws-evil")).expect("sibling");
    fs::write(base.join("ws-evil/a.rs"), "fn a() {}").expect("sibling file");
    Fixture {
        _directory: directory,
        base,
        root,
    }
}

fn relative(path: &str) -> RelativePath {
    RelativePath::new(path).expect("relative path")
}

#[test]
fn a_built_uri_is_valid_and_resolves_to_the_same_file() {
    let fixture = fixture();
    let path = relative("src dir/a.rs");
    let uri = path_to_file_uri(&fixture.root, Some(&path)).expect("URI");
    assert!(!uri.contains("%5C") && !uri.contains("%3F"), "{uri}");
    assert!(uri.ends_with("/ws/src%20dir/a.rs"), "{uri}");
    assert_eq!(
        uri_to_relative_path(&fixture.root, &uri).expect("path"),
        path
    );
}

#[test]
fn long_paths_still_give_a_usable_uri() {
    let fixture = fixture();
    let folder = "d".repeat(100);
    let path = relative(&format!("{folder}/{folder}/{folder}/a.rs"));
    let full = fixture.root.join(path.as_str());
    fs::create_dir_all(full.parent().expect("parent")).expect("folders");
    fs::write(&full, "").expect("file");
    let uri = path_to_file_uri(&fixture.root, Some(&path)).expect("URI");
    assert!(!uri.contains("%3F"), "{uri}");
    assert_eq!(
        uri_to_relative_path(&fixture.root, &uri).expect("path"),
        path
    );
}

#[test]
fn hostile_uris_stay_outside_the_workspace() {
    let fixture = fixture();
    let root = path_to_file_uri(&fixture.root, None).expect("URI");
    let base = path_to_file_uri(&fixture.base, None).expect("URI");
    let mut hostile = vec![
        format!("{base}/ws-evil/a.rs"),
        format!("{root}/../ws-evil/a.rs"),
        format!("{root}/%2e%2e/ws-evil/a.rs"),
        format!("{root}/src%20dir%5Ca.rs"),
        format!("{root}/src%20dir%2Fa.rs"),
        root.clone(),
        "file://server/share/a.rs".to_owned(),
    ];
    if cfg!(windows) {
        hostile.extend([
            format!("{root}/src%20dir/a.rs::$DATA"),
            format!("{root}/src%20dir/a.rs%3A%3A$DATA"),
            format!("{root}/src%20dir\\..\\..\\ws-evil\\a.rs"),
            "file:///%5C%5C%3F%5CC:%5Cws%5Ca.rs".to_owned(),
            "file:////server/share/a.rs".to_owned(),
        ]);
    }
    for uri in hostile {
        assert!(uri_to_relative_path(&fixture.root, &uri).is_err(), "{uri}");
    }
}

#[test]
fn only_files_outside_the_workspace_resolve_as_external() {
    let fixture = fixture();
    let scope = TargetScope::new(&fixture.root, &relative("src dir/a.rs"), true);
    let inside = path_to_file_uri(&fixture.root, Some(&relative("src dir/a.rs"))).expect("URI");
    assert!(matches!(
        scope.resolve(&fixture.root, &inside),
        Ok(GroundedUri::Workspace(_))
    ));
    let outside = path_to_file_uri(&fixture.base.join("ws-evil/a.rs"), None).expect("URI");
    let Ok(GroundedUri::External(path)) = scope.resolve(&fixture.root, &outside) else {
        panic!("expected an external target");
    };
    assert!(!path.to_string_lossy().starts_with(r"\\?\"), "{path:?}");
    assert_eq!(decode_file_uri(&outside).expect("path"), path);
}

#[cfg(windows)]
#[test]
fn drive_letter_case_and_encoded_colon_are_accepted() {
    let fixture = fixture();
    let path = relative("src dir/a.rs");
    let uri = path_to_file_uri(&fixture.root, Some(&path)).expect("URI");
    let drive = uri.chars().nth(8).expect("drive");
    let server_form = uri.replacen(
        &format!("/{drive}:"),
        &format!("/{}%3A", drive.to_ascii_lowercase()),
        1,
    );
    assert_eq!(
        uri_to_relative_path(&fixture.root, &server_form).expect("path"),
        path
    );
}

#[cfg(windows)]
#[test]
fn network_shares_are_refused_instead_of_encoded() {
    for root in [r"\\?\UNC\server\share", r"\\server\share"] {
        assert!(path_to_file_uri(std::path::Path::new(root), None).is_err());
    }
}
