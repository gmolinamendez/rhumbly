use super::{Link, assert_links, indexed};

#[test]
fn rust_dyn_and_impl_trait_narrow_to_the_trait_method() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
trait Formatter { fn format(&self) {} }
trait Boxer<T> { fn pack(&self) {} }
struct Other;
impl Other { fn format(&self) {} fn pack(&self) {} }
fn shared(value: &dyn Formatter) { value.format(); }
fn unique(value: &mut dyn Formatter) { value.format(); }
fn opaque(value: impl Formatter) { value.format(); }
fn ranked(value: impl for<'a> Formatter) { value.format(); }
fn generic(value: &dyn Boxer<u8>) { value.pack(); }
",
    )]);
    for function in ["shared", "unique", "opaque", "ranked"] {
        assert_links(
            workspace.path(),
            function,
            "format",
            2,
            &[Link::rust_receiver_type("Formatter.format")],
        );
    }
    assert_links(
        workspace.path(),
        "generic",
        "pack",
        2,
        &[Link::rust_receiver_type("Boxer.pack")],
    );
}

#[test]
fn rust_trait_object_keeps_name_matches_for_a_sum_or_a_type_parameter() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
trait Formatter { fn format(&self) {} }
trait Second {}
struct Other;
impl Other { fn format(&self) {} }
fn both(value: impl Formatter + Second) { value.format(); }
fn erased<T: Formatter>(value: T) { value.format(); }
",
    )]);
    let candidates = [
        Link::candidate("Formatter.format"),
        Link::candidate("Other.format"),
    ];
    assert_links(workspace.path(), "both", "format", 2, &candidates);
    assert_links(workspace.path(), "erased", "format", 2, &candidates);
}

#[test]
fn rust_trait_object_keeps_name_matches_when_the_trait_does_not_define_the_method() {
    let workspace = indexed(&[(
        "sample.rs",
        br"
trait Formatter {}
struct Other;
impl Other { fn format(&self) {} }
fn missing(value: &dyn Formatter) { value.format(); }
",
    )]);
    assert_links(
        workspace.path(),
        "missing",
        "format",
        1,
        &[Link::candidate("Other.format")],
    );
}
