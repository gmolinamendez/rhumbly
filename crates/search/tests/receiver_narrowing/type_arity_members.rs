use super::{arity::assert_overloads, indexed};

/// Polly: `Policy.Handle<E>()` returns `PolicyBuilder` and `Policy<TResult>.Handle<E>()` returns
/// `PolicyBuilder<TResult>`; both containers are named `Policy`.
const POLLY: &[u8] = br"
class PolicyBuilder { }
class PolicyBuilder<TResult> { }
class Policy {
    public static PolicyBuilder Handle<E>() { return null; }
}
class Policy<TResult> {
    public static PolicyBuilder<TResult> Handle<E>() { return null; }
}
static class BreakerSyntax {
    public static void Break(this PolicyBuilder builder, int count) { }
    public static void Break<TResult>(this PolicyBuilder<TResult> builder, int count) { }
}
class Entry {
    void Local() { var builder = Policy.Handle<System.Exception>(); builder.Break(1); }
    void Written() { Policy.Handle<System.Exception>().Break(1); }
    void Generic() { var builder = Policy<int>.Handle<System.Exception>(); builder.Break(1); }
}
";
const PLAIN_OVERLOAD: u64 = 11;
const GENERIC_OVERLOAD: u64 = 12;

#[test]
fn members_of_same_named_containers_of_different_arity_are_not_conflated() {
    let workspace = indexed(&[("sample.cs", POLLY)]);
    for (enclosing, expected) in [
        ("Entry.Local", PLAIN_OVERLOAD),
        ("Entry.Written", PLAIN_OVERLOAD),
        ("Entry.Generic", GENERIC_OVERLOAD),
    ] {
        assert_overloads(workspace.path(), enclosing, "Break", 2, &[expected]);
    }
}
