use super::{Link, arity::assert_overloads, assert_links, indexed};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// Polly declares both `PolicyBuilder` and `PolicyBuilder<TResult>`; the extension overloads of
/// one method are told apart only by the builder they extend.
const POLICY: &[u8] = br"
class PolicyBuilder { }
class PolicyBuilder<TResult> { }
static class AsyncFallbackSyntax {
    public static void FallbackAsync(this PolicyBuilder builder, int action) { }
    public static void FallbackAsync<TResult>(this PolicyBuilder<TResult> builder, int action) { }
}
class Entry {
    void Plain(PolicyBuilder plain) { plain.FallbackAsync(1); }
    void Generic(PolicyBuilder<int> generic) { generic.FallbackAsync(1); }
}
";
const PLAIN_OVERLOAD: u64 = 5;
const GENERIC_OVERLOAD: u64 = 6;

#[test]
fn extension_overloads_follow_the_generic_arity_of_the_receiver() {
    let workspace = indexed(&[("sample.cs", POLICY)]);
    assert_overloads(
        workspace.path(),
        "Entry.Plain",
        "FallbackAsync",
        2,
        &[PLAIN_OVERLOAD],
    );
    assert_overloads(
        workspace.path(),
        "Entry.Generic",
        "FallbackAsync",
        2,
        &[GENERIC_OVERLOAD],
    );
}

#[test]
fn a_generic_base_selects_only_the_extensions_of_its_arity() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Base { }
class Base<T> { }
class Child : Base<int> { }
static class Extensions {
    public static void Go(this Base value) { }
    public static void Go<T>(this Base<T> value) { }
}
class Entry { void Run(Child child) { child.Go(); } }
",
    )]);
    assert_overloads(workspace.path(), "Entry.Run", "Go", 2, &[7]);
}

#[test]
fn a_value_type_chain_through_a_generic_member_keeps_its_arity() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Box { }
class Box<T> { }
class Holder { public Box<int> Item { get; } public Box Plain { get; } }
static class Extensions {
    public static void Open(this Box value) { }
    public static void Open<T>(this Box<T> value) { }
}
class Entry {
    void Generic(Holder holder) { holder.Item.Open(); }
    void Plain(Holder holder) { holder.Plain.Open(); }
}
",
    )]);
    assert_overloads(workspace.path(), "Entry.Generic", "Open", 2, &[7]);
    assert_overloads(workspace.path(), "Entry.Plain", "Open", 2, &[6]);
}

const STATIC_HEADS: &[u8] = br"
class Policy { public static void Make() { } }
class Other { public static void Make() { } }
class Entry {
    void Plain() { Policy.Make(); }
    void Generic() { Policy<int>.Make(); }
}
";

fn narrowed() -> [Link<'static>; 1] {
    [Link::receiver_type("Policy.Make")]
}

fn candidates() -> [Link<'static>; 2] {
    [
        Link::candidate("Other.Make"),
        Link::candidate("Policy.Make"),
    ]
}

/// A repo type is filtered out only when both arities are known and differ.
#[test]
fn a_type_is_ruled_out_only_when_both_arities_are_known_and_differ() {
    let workspace = indexed(&[("sample.cs", STATIC_HEADS)]);
    // Known and equal: the head resolves to the repo type.
    assert_links(workspace.path(), "Entry.Plain", "Make", 2, &narrowed());
    // Known and different: no repo type is left, so the head is external and keeps candidates.
    assert_links(workspace.path(), "Entry.Generic", "Make", 2, &candidates());

    // Unknown type arity keeps the type for any hint.
    let workspace = indexed(&[("sample.cs", STATIC_HEADS)]);
    let _connection = rewrite(workspace.path(), "UPDATE symbol SET type_arity = NULL");
    assert_links(workspace.path(), "Entry.Generic", "Make", 2, &narrowed());

    // A hint with no suffix keeps every type of the name.
    let workspace = indexed(&[("sample.cs", STATIC_HEADS)]);
    let _connection = rewrite(
        workspace.path(),
        "UPDATE reference SET receiver_path = replace(receiver_path, '`1', '')",
    );
    assert_links(workspace.path(), "Entry.Generic", "Make", 2, &narrowed());
}

#[test]
fn legacy_hints_without_a_suffix_are_not_filtered() {
    let workspace = indexed(&[("sample.cs", POLICY)]);
    let _connection = rewrite(
        workspace.path(),
        "UPDATE symbol SET type_arity = NULL;
         UPDATE symbol SET extension_receiver = 'PolicyBuilder' WHERE extension_receiver IS NOT NULL;
         UPDATE reference SET receiver_type = 'PolicyBuilder' WHERE receiver_type IS NOT NULL;",
    );
    for enclosing in ["Entry.Plain", "Entry.Generic"] {
        assert_overloads(
            workspace.path(),
            enclosing,
            "FallbackAsync",
            2,
            &[PLAIN_OVERLOAD, GENERIC_OVERLOAD],
        );
    }
}

/// `I` is reached at two arities. Walking it again with an unknown arity visits the bases of
/// both, so `Base2` is part of the chain and its members are visible to exclusion.
#[test]
fn a_base_reached_at_two_arities_is_walked_at_every_arity() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
interface Base2 { void Run(); }
interface I { }
interface I<T> : Base2 { }
interface J : I<int> { }
class C : I, J { }
class Other { public void Run() { } }
class Entry { void Go(C value) { value.Run(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Go",
        "Run",
        2,
        &[Link::receiver_type("Base2.Run")],
    );
}

/// The same walk feeds scope checks: a `Service` member on `Base2` shadows the type head.
#[test]
fn members_of_a_base_reached_at_two_arities_are_visible_to_scope_checks() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
interface Base2 { int Service { get; } }
interface I { }
interface I<T> : Base2 { }
interface J : I<int> { }
static class Service { public static void Known() { } }
class Other { public static void Known() { } }
class C : I, J { void Go() { Service.Known(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "C.Go",
        "Known",
        2,
        &[
            Link::candidate("Other.Known"),
            Link::candidate("Service.Known"),
        ],
    );
}

/// The repo has only `Foo<T>`, so `Foo<int, int>` is an external type: its members are not
/// the repo type's members.
#[test]
fn a_receiver_with_no_repo_type_of_its_arity_does_not_link_to_the_generic_members() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Foo<T> { public void Run() { } }
class Other { public void Run() { } }
class Entry {
    void Matching(Foo<int> value) { value.Run(); }
    void Different(Foo<int, int> value) { value.Run(); }
}
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Matching",
        "Run",
        2,
        &[Link::receiver_type("Foo.Run")],
    );
    assert_links(workspace.path(), "Entry.Different", "Run", 2, &[]);
}

#[test]
fn a_generic_base_with_only_a_non_generic_repo_type_keeps_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Base { public void Run() { } }
class Child : Base<int> { }
class Other { public void Run() { } }
class Entry { void Go(Child value) { value.Run(); } }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Go",
        "Run",
        2,
        &[Link::candidate("Base.Run"), Link::candidate("Other.Run")],
    );
}

fn rewrite(root: &Path, statements: &str) -> Connection {
    let database = rhumbly_index::init(root)
        .expect("locate index database")
        .index_db;
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open index database");
    // Write past extraction sanitization to reproduce rows from an older extractor.
    connection
        .execute_batch(statements)
        .expect("rewrite stored rows");
    // Keep the connection open so SQLite leaves the WAL sidecars available to readers.
    connection
}
