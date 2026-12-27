//! Receivers supplied by dependency injection: primary-constructor parameters and service lookups.

use super::{Link, assert_links, indexed};

/// Asserts how `Create` resolves in each `Entry` member; two types define the name.
fn assert_create(source: &str, cases: &[(&str, &[Link<'_>])]) {
    let source = format!(
        r"
public interface ITokens {{ string Create(); }}
public sealed class Ciphers {{ public static Ciphers Create() => new(); }}
{source}"
    );
    let workspace = indexed(&[("sample.cs", source.as_bytes())]);
    for (enclosing, expected) in cases {
        assert_links(workspace.path(), enclosing, "Create", 2, expected);
    }
}

#[test]
fn csharp_primary_constructor_parameters_type_their_receivers() {
    let typed = [Link::receiver_type("ITokens.Create")];
    assert_create(
        r"
public sealed class ClassUser(ITokens tokens) { string Run() => tokens.Create(); }
public struct StructUser(ITokens? tokens) { string Run() => tokens!.Create(); }
public sealed record RecordUser(ITokens Tokens) { string Run() => Tokens.Create(); }
public sealed class LambdaUser(ITokens tokens) { object Run() => () => tokens.Create(); }
public sealed class SameField(ITokens tokens) {
    private readonly ITokens tokens = tokens;
    string Run() => tokens.Create();
}
",
        &[
            ("ClassUser.Run", &typed),
            ("StructUser.Run", &typed),
            ("RecordUser.Run", &typed),
            ("LambdaUser.Run", &typed),
            ("SameField.Run", &typed),
        ],
    );
}

#[test]
fn csharp_primary_constructor_parameters_do_not_type_other_bindings() {
    let ciphers = [Link::receiver_type("Ciphers.Create")];
    let candidates = [
        Link::candidate("Ciphers.Create"),
        Link::candidate("ITokens.Create"),
    ];
    assert_create(
        r"
public sealed class Local(ITokens tokens) { void Run(Ciphers tokens) { tokens.Create(); } }
public sealed class OtherField(ITokens tokens) {
    private readonly Ciphers tokens = new();
    void Run() { tokens.Create(); }
}
public sealed class PassedToBase(ITokens tokens) : External(tokens ?? Default) { void Run() { tokens.Create(); } }
public sealed class ThisMember(ITokens tokens) { void Run() { this.tokens.Create(); } }
public sealed class Generic<TTokens>(TTokens tokens) { void Run() { tokens.Create(); } }
public sealed class Outer(ITokens tokens) {
    public sealed class Inner { void Run() { tokens.Create(); } }
}
",
        &[
            ("Local.Run", &ciphers),
            ("OtherField.Run", &candidates),
            ("PassedToBase.Run", &candidates),
            ("ThisMember.Run", &candidates),
            ("Generic.Run", &candidates),
            ("Outer.Inner.Run", &candidates),
        ],
    );
}

#[test]
fn csharp_service_lookups_type_their_receivers() {
    let typed = [Link::receiver_type("ITokens.Create")];
    let candidates = [
        Link::candidate("Ciphers.Create"),
        Link::candidate("ITokens.Create"),
    ];
    assert_create(
        r#"
public sealed class Entry {
    void Chained(IServiceProvider services) { services.GetRequiredService<ITokens>().Create(); }
    void Scoped(IServiceScope scope) {
        var tokens = scope.ServiceProvider.GetRequiredService<ITokens>();
        tokens.Create();
    }
    void Optional(IServiceProvider services) { services.GetService<ITokens>()?.Create(); }
    void Keyed(IServiceProvider services) {
        services.GetRequiredKeyedService<ITokens>("main").Create();
    }
    void TypeParameter<T>(IServiceProvider services) { services.GetRequiredService<T>().Create(); }
    void Untyped(IServiceProvider services) { services.GetRequiredService(typeof(ITokens)).Create(); }
    void Several(IServiceProvider services) { services.GetServices<ITokens>().Create(); }
}
"#,
        &[
            ("Entry.Chained", &typed),
            ("Entry.Scoped", &typed),
            ("Entry.Optional", &typed),
            ("Entry.Keyed", &typed),
            ("Entry.TypeParameter", &candidates),
            ("Entry.Untyped", &candidates),
            ("Entry.Several", &candidates),
        ],
    );
}
