use super::call_scopes;
use rhumbly_core::{Language, PlainScope};

/// Each source declares a function that another binding or an unseen name hides from the call.
#[test]
fn hidden_functions_stay_unproven() {
    let mut proven = Vec::new();
    for (label, language, source) in [
        (
            "foreign function declared in the calling function",
            Language::Rust,
            "fn helper() -> i32 { extern \"C\" { fn helper() -> i32; } unsafe { helper() } }\n",
        ),
        (
            "foreign static declared in the calling function",
            Language::Rust,
            "fn helper() {}\nfn c() { extern \"C\" { static helper: extern \"C\" fn(); } unsafe { helper() } }\n",
        ),
        (
            "conditional function beside a glob import",
            Language::Rust,
            "#[cfg(unix)]\nfn helper() {}\n#[cfg(windows)]\nuse other::*;\nfn c() { helper(); }\n",
        ),
        (
            "conditional function with more attributes beside a glob import",
            Language::Rust,
            "use other::*;\n#[cfg(unix)]\n// Only here.\n#[inline]\npub fn helper() {}\nfn c() { helper(); }\n",
        ),
        (
            "conditional function alone",
            Language::Rust,
            "#[cfg(unix)]\nfn helper() {}\nfn c() { helper(); }\n",
        ),
        (
            "conditional function in a module that imports its parent",
            Language::Rust,
            "#[cfg(windows)]\nuse other::*;\nmod m {\n    use super::*;\n    #[cfg(unix)]\n    fn helper() {}\n    fn c() { helper(); }\n}\n",
        ),
        (
            "nested conditional function under an import",
            Language::Rust,
            "use other::helper;\nfn c() {\n    #[cfg(unix)]\n    fn helper() {}\n    helper();\n}\n",
        ),
        (
            "raw identifier",
            Language::Rust,
            "fn helper() {}\nfn c() { let r#helper = || 1; helper(); }\n",
        ),
        (
            "type parameter",
            Language::Go,
            "package p\nfunc helper(a int) {}\nfunc c[helper ~int](x int) { _ = helper(x) }\n",
        ),
        (
            "type parameter of the receiver",
            Language::Go,
            "package p\nfunc helper(a int) {}\ntype S[T any] struct{}\nfunc (s S[helper]) c(x int) { _ = helper(x) }\n",
        ),
        (
            "builtin that another file may declare for old versions only",
            Language::Go,
            "package p\nfunc c() int { return min(1, 2) }\n",
        ),
        (
            "default value in a class body",
            Language::Python,
            "def helper(): pass\nclass K:\n    helper = int\n    def c(self, x=helper()): pass\n",
        ),
        (
            "iterable of a comprehension in a class body",
            Language::Python,
            "def helper(): pass\nclass K:\n    helper = int\n    x = [y for y in helper()]\n",
        ),
        (
            "base of a nested class",
            Language::Python,
            "def helper(): pass\nclass K:\n    helper = int\n    class L(helper()): pass\n",
        ),
        (
            "type parameter of a function",
            Language::Python,
            "def helper(): pass\ndef c[helper]():\n    helper()\n",
        ),
        (
            "type parameter of a class",
            Language::Python,
            "def helper(): pass\nclass K[helper]:\n    def c(self):\n        helper()\n",
        ),
        (
            "namespace that merges with another one",
            Language::TypeScript,
            "function helper() {}\nnamespace N { export function c() { helper(); } }\n",
        ),
    ] {
        let name = if label.starts_with("builtin") {
            "min"
        } else {
            "helper"
        };
        if call_scopes(language, source, name) != [None] {
            proven.push(label);
        }
    }
    assert!(proven.is_empty(), "{proven:?}");
}

#[test]
fn other_declarations_do_not_hide_the_function() {
    let mut unproven = Vec::new();
    for (label, language, source) in [
        (
            "class attribute",
            Language::Python,
            "def helper(): pass\nclass K:\n    helper = int\n    def c(self):\n        helper()\n",
        ),
        (
            "conditional method",
            Language::Python,
            "def helper(): pass\nclass K:\n    if X:\n        def helper(self): pass\ndef c():\n    helper()\n",
        ),
        (
            "class attribute and a lambda in a default",
            Language::Python,
            "def helper(): pass\nclass K:\n    helper = 2\n    def c(self, key=lambda v: helper()): pass\n",
        ),
        (
            "attribute of another item beside a glob import",
            Language::Rust,
            "use other::*;\n#[cfg(unix)]\nstruct S;\nfn helper() {}\nfn c() { helper(); }\n",
        ),
    ] {
        if call_scopes(language, source, "helper") != [Some(PlainScope::File)] {
            unproven.push(label);
        }
    }
    assert!(unproven.is_empty(), "{unproven:?}");
}
