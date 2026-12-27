use super::{Link, assert_links, indexed};

#[test]
fn csharp_var_local_resolves_through_its_initializer_path() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Registration { public void Dispose() {} }
class Token { public Registration Register() { return null; } }
class Entry {
    void Run(Token token) {
        var registration = token.Register();
        registration.Dispose();
    }
}
class Other { public void Dispose() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Dispose",
        2,
        &[Link::receiver_chain("Registration.Dispose")],
    );
}

#[test]
fn csharp_var_local_with_a_second_assignment_keeps_name_candidates() {
    let workspace = indexed(&[(
        "sample.cs",
        br"
class Registration { public void Dispose() {} }
class Token { public Registration Register() { return null; } }
class Entry {
    void Run(Token token, Registration other) {
        var registration = token.Register();
        registration = other;
        registration.Dispose();
    }
}
class Other { public void Dispose() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.Run",
        "Dispose",
        2,
        &[
            Link::candidate("Other.Dispose"),
            Link::candidate("Registration.Dispose"),
        ],
    );
}

#[test]
fn php_local_resolves_through_its_initializer_path() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Handler { function handle() {} }
class Entry {
    function getHandler(): Handler { return new Handler(); }
    function run() {
        $handler = $this->getHandler();
        $handler->handle();
    }
}
class Other { function handle() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "handle",
        2,
        &[Link::receiver_chain("Handler.handle")],
    );
}

#[test]
fn php_local_with_a_second_assignment_keeps_name_candidates() {
    let workspace = indexed(&[(
        "sample.php",
        br"<?php
class Handler { function handle() {} }
class Entry {
    function getHandler(): Handler { return new Handler(); }
    function run($other) {
        $handler = $this->getHandler();
        $handler = $other;
        $handler->handle();
    }
}
class Other { function handle() {} }
",
    )]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "handle",
        2,
        &[
            Link::candidate("Handler.handle"),
            Link::candidate("Other.handle"),
        ],
    );
}
