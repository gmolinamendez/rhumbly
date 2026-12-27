#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_workspace::{WalkLimits, discover, walk};
use std::fs;
use tempfile::tempdir;

#[test]
fn walk_does_not_descend_below_the_depth_limit_and_counts_the_cut_directories() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::create_dir_all(root.join("a/b/c")).expect("create nested directories");
    fs::write(root.join("top.txt"), "t").expect("write top file");
    fs::write(root.join("a/mid.txt"), "m").expect("write mid file");
    fs::write(root.join("a/b/deep.txt"), "d").expect("write deep file");
    fs::write(root.join("a/b/c/deeper.txt"), "x").expect("write deeper file");
    let workspace = discover(root).expect("discover workspace");
    let limits = WalkLimits {
        max_depth: 2,
        ..WalkLimits::default()
    };

    let outcome = walk(&workspace, &limits).expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert_eq!(paths, ["a/mid.txt", "top.txt"]);
    assert_eq!(outcome.skipped.too_deep, 1);
}
