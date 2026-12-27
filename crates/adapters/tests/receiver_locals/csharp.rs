use super::support::{assert_paths, extract};
use rhumbly_core::Language;

#[test]
fn var_locals_bound_once_to_a_path_extend_it() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Service service) {
        var built = service.Build();
        built.First();
        var items = service.Items.Last();
        items.Owner.Second();
        var outer = service.Build();
        var inner = outer.Child();
        inner.Fourth();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("First", Some("Service`0.Build()")),
            ("Second", Some("Service`0.Items.Last().Owner")),
            ("Fourth", Some("Service`0.Build().Child()")),
        ],
    );
}

#[test]
fn using_var_and_null_conditional_initializers_follow_the_same_rules() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Service service) {
        using var opened = service.Open();
        opened.Third();
        var maybe = service?.Find();
        maybe.Fifth();
        var chained = service?.Find()?.Next;
        chained.Sixth();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("Third", Some("Service`0.Open()")),
            ("Fifth", Some("Service`0.Find()")),
            ("Sixth", Some("Service`0.Find().Next")),
        ],
    );
}

#[test]
fn sibling_scopes_declaring_the_same_name_bind_their_own_initializer() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Service service, Service other) {
        { var item = service.A(); item.First(); }
        { var item = other.B(); item.Second(); }
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("First", Some("Service`0.A()")),
            ("Second", Some("Service`0.B()")),
        ],
    );
}

#[test]
fn a_second_binding_of_any_form_records_nothing() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Service service, Service other, bool flag) {
        var again = service.Build();
        again = other.Build();
        again.Second();
        var coalesced = service.Build();
        coalesced ??= other.Build();
        coalesced.Third();
        var passed = service.Build();
        Take(ref passed);
        passed.Fourth();
        var deconstructed = service.Build();
        (deconstructed, flag) = (other.Build(), true);
        deconstructed.Fifth();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("Second", None),
            ("Third", None),
            ("Fourth", None),
            ("Fifth", None),
        ],
    );
}

#[test]
fn awaited_member_initializers_record_the_awaited_path() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    async Task Run(Service service) {
        var awaited = await service.BuildAsync();
        awaited.Sixth();
        var plain = service;
        plain.Seventh();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("Sixth", Some("Service`0.BuildAsync()~")),
            ("Seventh", None),
        ],
    );
}

#[test]
fn local_paths_stay_within_the_member_cap() {
    let extraction = extract(
        Language::CSharp,
        r"
class Entry {
    void Run(Service service) {
        var exact = service.A.B();
        exact.C.Exact();
        var over = service.A.B();
        over.C.D.E.Over();
        var written = service.A.B.C.D.E();
        written.Written();
        var first = service.A();
        var second = first.B();
        var third = second.C();
        var fourth = third.D();
        fourth.Nested();
        var fifth = fourth.E();
        fifth.TooDeep();
    }
}
",
    );
    assert_paths(
        &extraction,
        &[
            ("Exact", Some("Service`0.A.B().C")),
            ("Over", None),
            ("Written", None),
            ("Nested", Some("Service`0.A().B().C().D()")),
            ("TooDeep", None),
        ],
    );
}
