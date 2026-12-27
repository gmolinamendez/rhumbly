use super::*;
use rhumbly_core::RelativePath;
use rhumbly_workspace::git::{BaseTree, DeletedScope};

#[test]
fn deleted_paths_agree_with_walk_on_nested_rules_negation_and_rhumbly_precedence() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create Git workspace");
    let root = directory.path();
    init(root);
    let rules = [
        (".gitignore", "*.rs\npruned/\n"),
        ("src/.gitignore", "!local.rs\n!rhumbly_hidden.rs\n"),
        (
            ".rhumblyignore",
            "src/rhumbly_hidden.rs\n!src/rhumbly_visible.rs\n!pruned/child.rs\n",
        ),
        ("src/deeper/.gitignore", "local.rs\n"),
    ];
    write_rules(root, &rules);
    compare_scope(
        root,
        &[
            ("src/local.rs", true),
            ("src/deeper/local.rs", false),
            ("src/ignored.rs", false),
            ("src/rhumbly_hidden.rs", false),
            ("src/rhumbly_visible.rs", true),
            ("pruned/child.rs", false),
        ],
    );
}

#[test]
fn deleted_paths_agree_with_walk_across_a_nested_git_root() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create Git workspace");
    let root = directory.path();
    init(root);
    write_rules(
        root,
        &[
            (".gitignore", "outer-matches.rs\n"),
            (".rhumblyignore", "rhumbly-matches.rs\n"),
        ],
    );
    let nested = root.join("nested");
    fs::create_dir(&nested).expect("create nested repository");
    init(&nested);
    write_rules(&nested, &[(".git/info/exclude", "local-exclude.rs\n")]);
    compare_scope(
        root,
        &[
            ("outer-matches.rs", false),
            ("nested/outer-matches.rs", false),
            ("nested/local-exclude.rs", false),
            ("nested/rhumbly-matches.rs", false),
        ],
    );
}

fn init(root: &Path) {
    git(root, &["init", "--quiet"]);
    git(
        root,
        &["commit", "--quiet", "--allow-empty", "-m", "Initial"],
    );
}

fn write_rules(root: &Path, rules: &[(&str, &str)]) {
    for (name, content) in rules {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("parent directory")).expect("create directory");
        fs::write(path, content).expect("write ignore rules");
    }
}

fn compare_scope(root: &Path, cases: &[(&str, bool)]) {
    for (name, _) in cases {
        let path = root.join(name);
        fs::create_dir_all(path.parent().expect("parent directory")).expect("create directory");
        fs::write(path, "fixture").expect("write file");
    }
    let workspace = discover(root).expect("discover workspace");
    let walked = walk(&workspace, &WalkLimits::default()).expect("walk files");
    for (name, _) in cases {
        fs::remove_file(root.join(name)).expect("delete fixture file");
    }
    let base = BaseTree::resolve(&workspace, "HEAD").expect("resolve base");
    let mut deleted = DeletedScope::new(&workspace, &base).expect("deleted path scope");

    for (name, included) in cases {
        let path = RelativePath::new(*name).expect("relative path");
        let found = walked.files.iter().any(|file| file.path == path);
        assert_eq!(found, *included, "walk: {name}");
        assert_eq!(deleted.includes(&path), found, "deleted scope: {name}");
    }
}
