#![allow(clippy::expect_used)]

use super::{simplified, without_verbatim_prefix};
use std::path::Path;

fn simple(text: &str) -> &str {
    simplified(Path::new(text)).to_str().expect("UTF-8")
}

#[cfg(windows)]
#[test]
fn verbatim_drive_paths_lose_the_prefix() {
    assert_eq!(simple(r"\\?\C:\work\my repo"), r"C:\work\my repo");
    assert_eq!(simple(r"\\?\c:\"), r"c:\");
    assert_eq!(simple(r"C:\work"), r"C:\work");
}

#[cfg(windows)]
#[test]
fn paths_that_win32_would_read_differently_stay_verbatim() {
    for path in [
        r"\\?\UNC\server\share\file",
        r"\\?\Volume{01234567-0000-0000-0000-000000000000}\file",
        r"\\?\C:",
        r"\\?\C:\work\name.",
        r"\\?\C:\work\name ",
        r"\\?\C:\work\NUL",
        r"\\?\C:\work\aux.rs",
        r"\\?\C:\work\com1 .txt",
        r"\\?\C:\work\..\other",
        r"\\?\C:\work\a/b",
        r"\\?\C:\work\file::$DATA",
    ] {
        assert_eq!(simple(path), path);
    }
}

#[cfg(windows)]
#[test]
fn long_paths_keep_the_prefix_except_in_lexical_form() {
    let fits = format!(r"\\?\C:\{}", "a".repeat(255));
    assert_eq!(simple(&fits), &fits[4..]);
    let long = format!(r"\\?\C:\{}", "a".repeat(256));
    assert_eq!(simple(&long), long);
    assert_eq!(
        without_verbatim_prefix(Path::new(&long)),
        Path::new(&long[4..])
    );
}

#[cfg(unix)]
#[test]
fn unix_names_that_look_like_prefixes_are_unchanged() {
    for path in [r"\\?\C:\work", "/tmp/work"] {
        assert_eq!(simple(path), path);
        assert_eq!(without_verbatim_prefix(Path::new(path)), Path::new(path));
    }
}
