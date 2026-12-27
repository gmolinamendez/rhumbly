//! A rename must not run before the TypeScript project is loaded.

use super::{typescript_server::SOURCE, *};
use rhumbly_adapters::lsp_live::LspReason;

const OFFSET: usize = "export function ".len();

struct Session {
    _workspace: TempDir,
    root: std::path::PathBuf,
    client: LiveLspClient,
}

impl Session {
    fn start(mode: &str, configs: &[&str], timeout: Duration) -> Self {
        let workspace = TempDir::new().expect("workspace");
        let root = workspace.path().canonicalize().expect("canonical root");
        for config in configs {
            let path = root.join(config);
            fs::create_dir_all(path.parent().expect("parent")).expect("project folder");
            fs::write(path, "{}").expect("project config");
        }
        let exe = env::current_exe().expect("current_exe");
        let trust = ServerTrust::ExplicitlyApproved {
            command: exe.to_string_lossy().into_owned(),
            args: vec!["--rhumbly-mock-typescript".to_owned(), mode.to_owned()],
            allowlisted_env: vec!["PATH".to_owned()],
        };
        let mut config = LspClientConfig::new("typescript");
        config.limits.request_timeout = timeout;
        let client = LiveLspClient::spawn(config, &trust, &root).expect("start mock");
        Self {
            _workspace: workspace,
            root,
            client,
        }
    }

    /// Returns the number of edits and whether the project load was confirmed.
    fn rename(&mut self, path: &str) -> Result<(usize, Option<bool>), LspLiveError> {
        let file = self.root.join(path);
        fs::create_dir_all(file.parent().expect("parent")).expect("source folder");
        fs::write(&file, SOURCE).expect("source");
        let path = RelativePath::new(path).expect("path");
        self.client.sync_document(&path, SOURCE)?;
        let result = self.client.rename_preview(&path, OFFSET, "renamed", 50)?;
        let edits = result.preview.expect("preview").edits.len();
        Ok((edits, result.project_loaded))
    }
}

const CASES: &[(&str, fn())] = &[
    ("rename_waits_for_a_late_load", rename_waits_for_a_late_load),
    (
        "each_new_project_is_waited_for",
        each_new_project_is_waited_for,
    ),
    (
        "a_silent_server_still_answers",
        a_silent_server_still_answers,
    ),
    (
        "a_project_without_config_is_not_waited_for",
        a_project_without_config_is_not_waited_for,
    ),
    (
        "an_unfinished_load_is_an_error",
        an_unfinished_load_is_an_error,
    ),
];

pub(super) fn run(filter: &str) {
    for (name, case) in CASES {
        if name.contains(filter) {
            case();
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(10);

fn rename_waits_for_a_late_load() {
    let mut session = Session::start("loads", &["tsconfig.json"], TIMEOUT);
    assert_eq!(session.rename("a.ts").expect("rename"), (3, Some(true)));
}

fn each_new_project_is_waited_for() {
    let configs = ["one/tsconfig.json", "two/jsconfig.json"];
    let mut session = Session::start("loads", &configs, TIMEOUT);
    assert_eq!(session.rename("one/a.ts").expect("first"), (3, Some(true)));
    assert_eq!(session.rename("two/a.ts").expect("second"), (3, Some(true)));
    // A later file of a loaded project starts no load, so it must not wait for one.
    let started = Instant::now();
    assert_eq!(session.rename("one/b.ts").expect("third"), (3, Some(true)));
    assert!(started.elapsed() < Duration::from_secs(1), "waited again");
}

fn a_silent_server_still_answers() {
    // The timeout is shorter than the longest wait for a load to start.
    let mut session = Session::start("silent", &["tsconfig.json"], Duration::from_secs(1));
    assert_eq!(session.rename("a.ts").expect("rename"), (1, Some(false)));
}

fn a_project_without_config_is_not_waited_for() {
    let mut session = Session::start("silent", &[], TIMEOUT);
    let started = Instant::now();
    assert_eq!(session.rename("a.ts").expect("rename"), (1, Some(false)));
    assert!(started.elapsed() < Duration::from_secs(1), "waited in vain");
}

fn an_unfinished_load_is_an_error() {
    let mut session = Session::start("stuck", &["tsconfig.json"], Duration::from_secs(1));
    let error = session.rename("a.ts").expect_err("load never finishes");
    assert_eq!(error.reason(), Some(LspReason::Loading), "{error}");
}
