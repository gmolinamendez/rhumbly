#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use common::{compile, reindex, write};
use rhumbly_context::Channel;

#[test]
fn code_definition_ranks_ahead_of_a_path_only_dockerfile() {
    for code_path in ["src/Entry.cs", "src/Services.cs"] {
        assert_code_ranks_first(code_path);
    }
}

fn assert_code_ranks_first(code_path: &str) {
    let repo = tempfile::tempdir().expect("create workspace");
    write(repo.path(), "services/foo/Dockerfile", "FROM alpine\n");
    write(
        repo.path(),
        code_path,
        "public class AuthService { public void Authenticate() {} }\n\
         public class PaymentService { public void Process() {} }\n",
    );
    reindex(repo.path());

    let report = compile(repo.path(), "authentication payment service", 20_000);
    let code = report.items.iter().position(|item| {
        item.path.as_str() == code_path
            && item.symbol.as_ref().is_some_and(|symbol| {
                symbol.qualified_name.ends_with("AuthService")
                    || symbol.qualified_name.ends_with("PaymentService")
            })
    });
    let docker = report.items.iter().position(|item| {
        item.path.as_str() == "services/foo/Dockerfile"
            && item
                .evidence
                .iter()
                .all(|entry| entry.channel == Channel::Path)
    });
    assert!(
        matches!((code, docker), (Some(code), Some(docker)) if code < docker),
        "{report:#?}"
    );
}
