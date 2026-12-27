use super::{hits, report, rhumbly};
use std::fs;
use tempfile::tempdir;

/// Indexes one file and returns the number of caller links reported for `query`.
fn caller_links(filename: &str, source: &str, query: &str) -> usize {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join(filename), source).expect("write fixture");
    rhumbly(repo.path(), &["index"]).assert().success();
    let result = report(
        repo.path(),
        &["callers", query, "--format", "json", "--all-candidates"],
    );
    hits(&result)
        .iter()
        .map(|group| group["links"].as_array().expect("caller links").len())
        .sum()
}

#[test]
fn rust_value_receiver_calls_link_to_the_method_container() {
    let source = "struct Store;\n\
                  impl Store { fn new() -> Store { Store } fn publish(&self) {} }\n\
                  fn run() { let store = Store::new(); store.publish(); }\n";
    assert_eq!(caller_links("store.rs", source, "Store.publish"), 1);
}

#[test]
fn rust_type_path_calls_do_not_link_to_another_type() {
    let source = "struct Bar;\n\
                  impl Bar { fn new() {} }\n\
                  fn run() { Foo::new(); }\n";
    assert_eq!(caller_links("path.rs", source, "Bar.new"), 0);
}

#[test]
fn csharp_variable_receiver_calls_link_to_the_method_container() {
    let source = "class Repository { public void Refresh() {} }\n\
                  class Use { void Go(Repository repo) { repo.Refresh(); } }\n";
    assert_eq!(caller_links("Use.cs", source, "Repository.Refresh"), 1);
}

#[test]
fn php_instance_calls_link_but_other_class_static_calls_do_not() {
    let source = "<?php\n\
                  class Svc { function pay() {} }\n\
                  class Other { static function pay() {} }\n\
                  function run($svc) { $svc->pay(); Other::pay(); }\n";
    assert_eq!(caller_links("svc.php", source, "Svc.pay"), 1);
}

#[test]
fn base_calls_are_super_like_and_exclude_the_enclosing_container() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("Use.cs"),
        "class Base { public void Run() {} }\n\
         class Derived : Base { public void Run() { base.Run(); } }\n",
    )
    .expect("write fixture");
    rhumbly(repo.path(), &["index"]).assert().success();

    let result = report(repo.path(), &["callees", "Derived.Run", "--format", "json"]);

    let call = &hits(&result)[0];
    assert_eq!(call["site"]["receiver"], "super_like");
    let names: Vec<_> = call["targets"]
        .as_array()
        .expect("targets")
        .iter()
        .map(|target| {
            target["definition"]["qualified_name"]
                .as_str()
                .expect("name")
        })
        .collect();
    assert_eq!(names, ["Base.Run"]);
    assert_eq!(call["total"]["count"], 2);
}
