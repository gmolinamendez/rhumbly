//! PHP calls on a written class, on a class chosen at run time, and on what a static call returns.

use super::{Link, assert_links, indexed, support::report};
use rhumbly_search::calls::CallQuery;

const MODELS: &[u8] = br"<?php
namespace App\Models;
class Post { public static function model() { return new static; } }
class Tag { public static function model() { return new static; } }
class Draft extends Post {}
";

/// Runs one statement in a file with its own namespace and imports.
fn entry(header: &str, statement: &str) -> String {
    format!("<?php\n{header}\nclass Entry {{ public function run($class) {{ {statement} }} }}\n")
}

fn assert_model_call(header: &str, statement: &str, expected: &[Link<'_>]) {
    let entry = entry(header, statement);
    let workspace = indexed(&[("models.php", MODELS), ("entry.php", entry.as_bytes())]);
    let enclosing = header
        .strip_prefix("namespace ")
        .and_then(|rest| rest.split_once(';'))
        .map_or("Entry.run".to_owned(), |(namespace, _)| {
            format!("{}.Entry.run", namespace.replace('\\', "."))
        });
    assert_links(workspace.path(), &enclosing, "model", 2, expected);
}

#[test]
fn php_written_class_infers_the_method_it_declares() {
    for (header, statement) in [
        ("use App\\Models\\Post;", "Post::model();"),
        ("use App\\Models\\Post as Article;", "Article::model();"),
        ("use App\\Models as M;", "M\\Post::model();"),
        ("use App\\{Models\\Post};", "post::model();"),
        ("namespace App\\Models;", "Post::model();"),
        ("namespace App\\Models;", "namespace\\Post::model();"),
        ("namespace App;", "Models\\Post::model();"),
        ("", "\\App\\Models\\Post::model();"),
    ] {
        assert_model_call(
            header,
            statement,
            &[Link::receiver_type("App.Models.Post.model")],
        );
    }
}

#[test]
fn php_inherited_static_method_is_a_candidate_because_bases_are_short_names() {
    assert_model_call(
        "use App\\Models\\Draft;",
        "Draft::model();",
        &[Link::candidate("App.Models.Post.model")],
    );
}

#[test]
fn php_declared_class_without_the_method_does_not_reach_a_class_of_the_same_name() {
    let workspace = indexed(&[
        ("models.php", MODELS),
        (
            "plain.php",
            b"<?php namespace Plain; class Post { static function __callStatic($n, $a) {} }",
        ),
        (
            "entry.php",
            b"<?php use Plain\\Post; class Entry { function run() { Post::model(); } }",
        ),
    ]);
    assert_links(workspace.path(), "Entry.run", "model", 2, &[]);
}

#[test]
fn php_chain_from_an_indexed_class_keeps_its_candidates_however_it_is_spelled() {
    let both = [
        Link::candidate("App.Models.Post.model"),
        Link::candidate("App.Models.Tag.model"),
    ];
    for (header, statement) in [
        ("use App\\Models\\Tag as Label;", "Label::query()->model();"),
        (
            "use App\\Models\\Tag;",
            "Tag::query()->a()->b()->c()->d()->e()->model();",
        ),
        (
            "use App\\Models\\Tag as Label;",
            "$label = Label::query(); $label->model();",
        ),
    ] {
        assert_model_call(header, statement, &both);
    }
}

#[test]
fn php_chain_from_an_outside_class_ignores_an_indexed_class_of_the_same_name() {
    assert_model_call("use Vendor\\Tag;", "Tag::make()->model();", &[]);
}

#[test]
fn php_class_named_in_a_local_is_not_chosen_at_run_time() {
    let both = [
        Link::candidate("App.Models.Post.model"),
        Link::candidate("App.Models.Tag.model"),
    ];
    for statement in [
        "$name = \\App\\Models\\Tag::class; $name::model();",
        "$name = 'App\\Models\\Tag'; $name::model();",
        "$name = $this; $name::model();",
        "$name = \\App\\Models\\Tag::class; (new $name)->model();",
    ] {
        assert_model_call("", statement, &both);
    }
}

#[test]
fn php_same_short_name_in_another_namespace_is_never_inferred() {
    for (header, statement) in [
        ("use Vendor\\Post;", "Post::model();"),
        ("namespace Other;", "Post::model();"),
        ("", "Post::model();"),
        ("", "\\Post::model();"),
    ] {
        assert_model_call(
            header,
            statement,
            &[Link::candidate("App.Models.Post.model")],
        );
    }
}

#[test]
fn php_alias_of_an_outside_class_does_not_reach_a_repository_class_of_that_name() {
    assert_model_call("use Vendor\\Record as Post;", "Post::model();", &[]);
}

#[test]
fn php_two_repository_classes_of_one_name_link_only_to_the_written_one() {
    let workspace = indexed(&[
        ("models.php", MODELS),
        (
            "legacy.php",
            b"<?php namespace Legacy; class Post { static function model() {} }",
        ),
        (
            "entry.php",
            b"<?php use Legacy\\Post; class Entry { function run() { Post::model(); } }",
        ),
    ]);
    assert_links(
        workspace.path(),
        "Entry.run",
        "model",
        3,
        &[Link::receiver_type("Legacy.Post.model")],
    );
}

#[test]
fn php_class_chosen_at_run_time_links_to_nothing() {
    for statement in [
        "$class::model();",
        "$this->name::model();",
        "($this->name)::model();",
        "(new $class)->model();",
        "(new $class($this))->model();",
        "$record = new $class; $record->model();",
        "$class::query()->model();",
        "(new $class)->query()->model();",
        "$record = $class::query(); $record->model();",
    ] {
        assert_model_call("", statement, &[]);
    }
}

#[test]
fn php_chain_from_a_class_outside_the_repository_links_to_nothing() {
    for statement in [
        "Notice::make()->model();",
        "\\Vendor\\Notice::make()->title('x')->model();",
        "Notice::make()->a()->b()->c()->d()->e()->model();",
        "$notice = Notice::make()->title('x'); $notice->model();",
    ] {
        assert_model_call("use Vendor\\Notice;", statement, &[]);
    }
    assert_model_call(
        "use Vendor\\Notice as Toast;",
        "Toast::make()->model();",
        &[],
    );
}

#[test]
fn php_receivers_that_may_be_a_repository_type_keep_their_name_candidates() {
    let both = [
        Link::candidate("App.Models.Post.model"),
        Link::candidate("App.Models.Tag.model"),
    ];
    for (header, statement) in [
        ("", "$class->model();"),
        ("", "make()->model();"),
        ("", "self::untyped()->model();"),
        ("use App\\Models\\Tag;", "Tag::untyped()->model();"),
    ] {
        assert_model_call(header, statement, &both);
    }
}

#[test]
fn php_calls_without_a_known_class_are_counted_with_their_locations() {
    let workspace = indexed(&[
        ("models.php", MODELS),
        (
            "entry.php",
            b"<?php
use App\\Models\\Post;
function linked() { Post::model(); }
function first($class) { $class::model(); }
function second($class) { (new $class)->model(); }
function third() { Vendor::make()->model(); }
function fourth($class) { $class::model(); }
function other($class) { $class::another(); }
",
        ),
    ]);

    // Two definitions match the name, and each call counts once.
    let report = report(workspace.path(), "model", CallQuery::Callers { depth: 2 });

    assert_eq!(report.unlinked_calls.count.count, 4);
    assert!(!report.unlinked_calls.count.at_least);
    let examples: Vec<_> = report
        .unlinked_calls
        .examples
        .iter()
        .map(|call| (call.path.as_str(), call.line))
        .collect();
    assert_eq!(
        examples,
        [("entry.php", 4), ("entry.php", 5), ("entry.php", 6)]
    );
}

#[test]
fn php_inherited_static_method_follows_only_the_bases_of_the_written_class() {
    let workspace = indexed(&[
        (
            "bases.php",
            b"<?php namespace App; class First { static function hit() {} } class Second {}",
        ),
        (
            "x.php",
            b"<?php namespace X; class Node extends \\App\\First {}",
        ),
        (
            "y.php",
            b"<?php namespace Y; class Node extends \\App\\Second {}",
        ),
        (
            "entry.php",
            b"<?php use Y\\Node; class Entry { function run() { Node::hit(); } }",
        ),
    ]);
    assert_links(workspace.path(), "Entry.run", "hit", 1, &[]);
    let report = report(workspace.path(), "hit", CallQuery::Callers { depth: 1 });
    assert_eq!(report.unlinked_calls.count.count, 1);
}

#[test]
fn php_base_class_imported_under_an_alias_does_not_reach_a_class_of_its_real_short_name() {
    let workspace = indexed(&[
        (
            "admin.php",
            b"<?php namespace App; use Vendor\\User as Authenticatable;
class Admin extends Authenticatable { function run() { self::boot(); } }",
        ),
        (
            "legacy.php",
            b"<?php namespace Legacy; class User { static function boot() {} }",
        ),
    ]);
    assert_links(workspace.path(), "App.Admin.run", "boot", 1, &[]);
}
