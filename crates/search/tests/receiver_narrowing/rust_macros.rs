use super::{Link, assert_links, indexed};

#[test]
fn rust_macro_invocation_keeps_macro_and_argument_targets_distinct() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
macro_rules! demo { ($value:expr) => { $value }; }
fn demo() {}
fn inner() {}
fn run() { demo!(inner()); }
",
    )]);
    assert_links(
        workspace.path(),
        "run",
        "demo",
        2,
        &[Link::macro_call("demo")],
    );
    assert_links(
        workspace.path(),
        "run",
        "inner",
        1,
        &[Link::same_file("inner")],
    );
}

#[test]
fn rust_macro_path_does_not_select_a_macro_outside_that_path() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
mod helper {
    macro_rules! demo { () => {}; }
}
macro_rules! demo { () => {}; }
fn run() { helper::demo!(); }
",
    )]);
    assert_links(
        workspace.path(),
        "run",
        "demo",
        2,
        &[Link::macro_call("helper.demo")],
    );
}

#[test]
fn rust_macro_invocation_without_a_repo_macro_has_no_target() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
fn println() {}
fn run() { println!(); }
",
    )]);
    assert_links(workspace.path(), "run", "println", 1, &[]);
}

#[test]
fn rust_macro_argument_methods_keep_their_written_receiver_type() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
struct Clock;
impl Clock { fn tick(&self) -> u8 { 1 } }
struct Other;
impl Other { fn tick(&self) -> u8 { 0 } }
fn parameter(clock: &Clock) { assert_eq!(clock.tick(), 1); }
fn local() { let clock: Clock = Clock; assert_eq!(clock.tick(), 1); }
",
    )]);
    for enclosing in ["parameter", "local"] {
        assert_links(
            workspace.path(),
            enclosing,
            "tick",
            2,
            &[Link::rust_receiver_type("Clock.tick")],
        );
    }
}
