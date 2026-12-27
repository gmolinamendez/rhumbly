#![cfg(unix)]
#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{
    env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command, sync::mpsc, thread,
    time::Duration,
};

use rhumbly_eval::{Budget, Kind, Query, Ripgrep, RunFailure, Span, Support, Tool};
use serde_json::json;
use tempfile::tempdir;

fn fake_ripgrep(directory: &Path, search: &str) {
    let executable = directory.join("rg");
    fs::write(
        &executable,
        format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then\n  printf 'ripgrep 14.1.1\\n'\n  exit 0\nfi\n{search}\n"
        ),
    )
    .expect("write fake executable");
    fs::set_permissions(executable, fs::Permissions::from_mode(0o700))
        .expect("make fake executable runnable");
}

fn query() -> Query {
    serde_json::from_value(json!({
        "id": "example",
        "suite": "dev",
        "fixture": "example",
        "task": "Locate needle_target",
        "kind": "context",
        "relevant": [{"path": "example.rs", "grade": 2}],
        "truth": {"source": "manual", "author": "test", "adjudicated": true},
        "tags": []
    }))
    .expect("parse query")
}

#[test]
fn ripgrep_ignores_relative_executable_search_directories() {
    let directory = tempfile::tempdir_in(".").expect("create relative PATH directory");
    fake_ripgrep(directory.path(), "exit 0");
    let relative = directory.path().file_name().expect("relative entry");

    let ripgrep = Ripgrep::discover(directory.path(), relative);

    assert!(matches!(
        ripgrep.supports(Kind::Context),
        Support::Unsupported(_)
    ));
}

#[test]
fn ripgrep_version_and_search_receive_a_clean_environment() {
    let directory = tempdir().expect("create fixture");
    // Canonical root: macOS temp dirs live under the /var -> /private/var symlink, and
    // discovery resolves the executable canonically.
    let canonical = directory
        .path()
        .canonicalize()
        .expect("canonical fixture root");
    let root = canonical.as_path();
    let executable = root.join("rg");
    fs::write(
        &executable,
        r#"#!/bin/sh
[ -z "${CARGO_MANIFEST_DIR+x}" ] || exit 2
[ "$LC_ALL" = C ] && [ "$LANG" = C ] || exit 2
case ":$PATH:" in *:relative-entry:*) exit 2 ;; esac
case ":$PATH:" in *:"${0%/*}":*) ;; *) exit 2 ;; esac
if [ "$1" = --version ]; then printf 'ripgrep 14.1.1\n'; fi
"#,
    )
    .expect("write environment probe");
    fs::set_permissions(executable, fs::Permissions::from_mode(0o700))
        .expect("make fake executable runnable");
    assert!(env::var_os("CARGO_MANIFEST_DIR").is_some());
    let path = env::join_paths([Path::new("relative-entry"), root]).expect("build test PATH");

    let ripgrep = Ripgrep::discover(root, &path);

    assert_eq!(ripgrep.version(), Some("ripgrep 14.1.1"));
    ripgrep
        .run(
            &query(),
            Budget {
                bytes: 128,
                timeout: Duration::from_secs(2),
            },
        )
        .expect("search should receive the same clean environment");
}

#[test]
fn ripgrep_packs_the_densest_merged_window_first() {
    let directory = tempdir().expect("create fixture");
    let root = directory.path();
    fake_ripgrep(
        root,
        r#"case " $* " in *" --json "*) /bin/cat matches.ndjson ;; *) exit 2 ;; esac"#,
    );
    let sparse = "é\na\nb\nc\nneedle_target\nd\ne\nf\ng\nh";
    let dense = "é\na\nb\nc\nneedle_target\nneedle_target\nd\ne\nf\ng\nh";
    fs::write(root.join("a.rs"), sparse).expect("write sparse source");
    fs::write(root.join("z.rs"), dense).expect("write dense source");
    let records = [(sparse, "a.rs", 5), (dense, "z.rs", 5), (dense, "z.rs", 6)];
    let messages = records
        .into_iter()
        .map(|(source, name, line)| match_message(source, name, line))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(root.join("matches.ndjson"), messages).expect("write fake JSON matches");
    let ripgrep = Ripgrep::discover(root, root.as_os_str());
    assert_eq!(ripgrep.version(), Some("ripgrep 14.1.1"));
    let start_byte = "é\n".len();
    let end_byte = dense.find("g\nh").expect("line after merged window");

    let output = ripgrep
        .run(
            &query(),
            Budget {
                bytes: end_byte - start_byte,
                timeout: Duration::from_secs(2),
            },
        )
        .expect("run fake rg");

    assert_eq!(
        output.spans,
        [Span {
            path: "z.rs".into(),
            start_byte,
            end_byte,
            enclosing_symbol: None,
        }]
    );
}

fn match_message(source: &str, name: &str, line_number: usize) -> String {
    let mut lines = source.split_inclusive('\n');
    let absolute_offset = lines
        .by_ref()
        .take(line_number - 1)
        .map(str::len)
        .sum::<usize>();
    let text = lines.next().expect("matched line");
    json!({
        "type": "match",
        "data": {
            "path": {"text": format!("./{name}")},
            "lines": {"text": text},
            "line_number": line_number,
            "absolute_offset": absolute_offset,
            "submatches": [{"match": {"text": "needle_target"}, "start": 0, "end": "needle_target".len()}]
        }
    })
    .to_string()
}

#[test]
fn ripgrep_reports_abnormal_nonzero_exit_as_a_crash() {
    let directory = tempdir().expect("create fixture");
    let root = directory.path();
    fake_ripgrep(root, "exit 42");
    let ripgrep = Ripgrep::discover(root, root.as_os_str());

    let result = ripgrep.run(
        &query(),
        Budget {
            bytes: 128,
            timeout: Duration::from_secs(2),
        },
    );

    assert!(matches!(result, Err(RunFailure::Crash(message)) if message.contains("42")));
}

#[test]
fn ripgrep_timeout_terminates_the_descendant_holding_stdout_open() {
    let directory = tempdir().expect("create fixture");
    let root = directory.path();
    let fifo = root.join("worker.fifo");
    let status = Command::new("/usr/bin/mkfifo")
        .arg(&fifo)
        .status()
        .expect("create worker pipe");
    assert!(status.success());
    fake_ripgrep(
        root,
        "exec 3> worker.fifo\nprintf ready >&3\n/bin/sleep 5 &\nexit 0",
    );
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(fs::read_to_string(fifo));
    });
    let ripgrep = Ripgrep::discover(root, root.as_os_str());

    let result = ripgrep.run(
        &query(),
        Budget {
            bytes: 128,
            timeout: Duration::from_secs(1),
        },
    );

    assert!(matches!(result, Err(RunFailure::Timeout)));
    let readiness = receiver
        .recv_timeout(Duration::from_secs(1))
        .expect("worker pipe stayed open after the deadline")
        .expect("read worker pipe");
    assert_eq!(readiness, "ready");
}
