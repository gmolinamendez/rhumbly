use super::{
    LanguageReport, Runner, Status,
    artifact::Artifact,
    environment, php,
    plan::{self, Plan},
    process::{self, Outcome},
};
use rhumbly_core::{Language, needs_terminal_escape};
use std::{
    path::Path,
    time::{Duration, Instant},
};

impl Runner<'_> {
    pub(super) fn run(&self, plan: Plan, deadline: Instant) -> (LanguageReport, Option<Artifact>) {
        let started = Instant::now();
        let mut report = LanguageReport::new(plan);
        if !plan.detected {
            return (report, None);
        }
        report.detail = None;
        let executable = self.executable(plan.language.as_str());
        report.executable = executable.map(Path::to_owned);
        if plan.language == Language::Php && self.options.setup {
            report.setup_executable = self.executable("composer").map(Path::to_owned);
        }
        if Instant::now() >= deadline {
            report.timeout(plan.tool());
            return (report, None);
        }
        let artifact = match executable {
            Some(executable) => match self.produce(plan, executable, deadline, &mut report) {
                Ok(artifact) => artifact,
                Err(error) => {
                    report.fail(error.to_string());
                    None
                }
            },
            None => {
                report.status = Status::Unavailable;
                report.partial = true;
                report.detail = Some(
                    self.paths
                        .missing_detail(plan.language.as_str(), plan.tool()),
                );
                None
            }
        };
        report.duration_ms = started.elapsed().as_millis();
        (report, artifact)
    }

    fn produce(
        &self,
        plan: Plan,
        executable: &Path,
        deadline: Instant,
        report: &mut LanguageReport,
    ) -> Result<Option<Artifact>, super::SemanticError> {
        let temporary = tempfile::Builder::new()
            .prefix("semantic-")
            .tempdir_in(&self.temp_root)?;
        let root = &self.workspace.root;
        let work = if plan.language == Language::Php {
            temporary.path().join("project")
        } else {
            root.clone()
        };
        let output = if plan.language == Language::Php {
            work.join("index.scip")
        } else {
            temporary.path().join("index.scip")
        };
        report.version = self.probe(plan, executable, deadline);
        if plan.language == Language::Php && !self.prepare_php(&work, &output, deadline, report)? {
            return Ok(None);
        }
        require_missing(&output)?;
        let mut command = self.command(executable, &work, plan.language);
        plan.add_arguments(&mut command, root, &output, self.options.allow_network);
        if plan.language == Language::CSharp {
            plan::add_dotnet_projects(&mut command, root, self.files)?;
        }
        if !accept(
            report,
            process::run(
                &mut command,
                deadline,
                &output,
                self.options.cancel.as_deref(),
            )?,
            plan.tool(),
        ) {
            return Ok(None);
        }
        Ok(Some(Artifact::capture(output, temporary)?))
    }

    fn command(&self, executable: &Path, work: &Path, language: Language) -> std::process::Command {
        environment::command(
            executable,
            work,
            &self.cache,
            self.options.allow_network,
            language,
            &self.paths,
        )
    }

    fn probe(&self, plan: Plan, executable: &Path, deadline: Instant) -> Option<String> {
        // Upstream scip-php treats unknown options as indexing. Use a separate directory.
        let probe = tempfile::Builder::new()
            .prefix("semantic-probe-")
            .tempdir_in(&self.temp_root)
            .ok()?;
        let mut command = self.command(executable, probe.path(), plan.language);
        command.arg("--version");
        let deadline = deadline.min(Instant::now() + Duration::from_secs(5));
        version(
            process::run(
                &mut command,
                deadline,
                &probe.path().join("index.scip"),
                self.options.cancel.as_deref(),
            )
            .ok()?,
        )
    }

    fn prepare_php(
        &self,
        work: &Path,
        output: &Path,
        deadline: Instant,
        report: &mut LanguageReport,
    ) -> Result<bool, super::SemanticError> {
        let root = &self.workspace.root;
        let vendor = root
            .join("vendor")
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_dir());
        if !vendor && !self.options.setup {
            report.fail("PHP dependencies are missing (vendor/); install them or opt into --semantic-setup and --allow-network".into());
            return Ok(false);
        }
        php::php_copy(root, work, self.files, self.limits)?;
        if vendor {
            return Ok(true);
        }
        let Some(composer) = self.executable("composer") else {
            report.status = Status::Unavailable;
            report.partial = true;
            report.detail = Some(self.paths.missing_detail("composer", "composer"));
            return Ok(false);
        };
        let mut command = self.command(composer, work, Language::Php);
        command.args([
            "install",
            "--no-interaction",
            "--no-scripts",
            "--no-plugins",
            "--no-progress",
            "--no-audit",
            "--prefer-dist",
        ]);
        Ok(accept(
            report,
            process::run(
                &mut command,
                deadline,
                output,
                self.options.cancel.as_deref(),
            )?,
            "composer install",
        ))
    }
}

fn require_missing(output: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(output) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(std::io::Error::other(
            "SCIP output exists before the indexer starts",
        )),
    }
}

fn version(run: process::Run) -> Option<String> {
    if !matches!(run.status, Outcome::Exited(status) if status.success()) {
        return None;
    }
    let first_line = if run.stdout.trim().is_empty() {
        &run.stderr
    } else {
        &run.stdout
    };
    let line = first_line.lines().next()?.trim();
    let version = clean(&process::redact(line), 128);
    (!version.is_empty()).then_some(version)
}

fn clean(text: &str, max: usize) -> String {
    text.chars()
        .filter(|&ch| ch == '\n' || !needs_terminal_escape(ch))
        .take(max)
        .collect()
}

fn accept(report: &mut LanguageReport, run: process::Run, step: &str) -> bool {
    let accepted = match run.status {
        Outcome::Exited(status) if status.success() => {
            report.status = Status::Ok;
            true
        }
        Outcome::Exited(status) => {
            report.exit_code = status.code();
            report.fail(format!("{step} exited with {status}"));
            false
        }
        Outcome::Timeout => {
            report.timeout(step);
            false
        }
        Outcome::Oversized => {
            report.fail(format!(
                "{step} produced an oversized or non-regular SCIP file"
            ));
            false
        }
    };
    // Successful runs report no stderr, so tool chatter never reaches machine-readable output.
    if !accepted {
        report.stderr_tail = clean(&process::redact(&run.stderr), 4096);
    }
    accepted
}
