//! CLI transport and scoped repository selection for corpus commands.
use crate::output::{Output, escaped, escaped_path};
use clap::Subcommand;
use rhumbly_eval::{
    CorpusOptions, FetchRecord, FetchStatus, TruthOptions, TruthRecord, TruthStatus,
};
use serde_json::json;
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub(crate) enum CorpusCommand {
    /// Verify the corpus manifest without fetching.
    Check,
    /// Fetch and verify pinned corpus checkouts.
    Fetch(FetchArgs),
}

#[derive(Subcommand)]
pub(crate) enum TruthCommand {
    /// Generate development labels using trusted indexers.
    Build(BuildArgs),
}

#[derive(clap::Args)]
pub(crate) struct Selection {
    /// Select a corpus repository by manifest ID; repeat to select several.
    #[arg(long = "corpus-repo", value_name = "ID", hide = true)]
    repos: Vec<String>,
    /// Absolute corpus cache directory.
    #[arg(long, value_name = "ABS_DIR")]
    pub(super) cache: Option<PathBuf>,
}

impl Selection {
    /// Whether the user asked for a corpus repository or cache.
    pub(super) fn is_selected(&self) -> bool {
        !self.repos.is_empty() || self.cache.is_some()
    }
}

impl From<Selection> for CorpusOptions {
    fn from(selection: Selection) -> Self {
        Self {
            repos: selection.repos,
            cache: selection.cache,
        }
    }
}

#[derive(clap::Args)]
pub(crate) struct FetchArgs {
    #[command(flatten)]
    selection: Selection,
    /// Permit Git to fetch pinned revisions over HTTPS.
    #[arg(long)]
    allow_network: bool,
}

#[derive(clap::Args)]
pub(crate) struct BuildArgs {
    #[command(flatten)]
    selection: Selection,
    /// Permit indexers to download build dependencies.
    #[arg(long)]
    allow_network: bool,
    /// Permit indexers to execute repository build logic.
    #[arg(long)]
    trust_tool: bool,
    /// Maximum number of sampled definition queries per repository (1–200).
    #[arg(long, default_value_t = 25)]
    per_repo: usize,
    /// Seed for deterministic target sampling.
    #[arg(long, default_value_t = 42)]
    seed: u64,
}

impl CorpusCommand {
    pub(super) fn run(self, root: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        match self {
            Self::Check => {
                rhumbly_eval::check_corpus(root)?;
                output.emit(
                    "rhumbly.eval.corpus_check.v1",
                    json!({"valid": true}),
                    format_args!("corpus manifest is valid"),
                )
            }
            Self::Fetch(args) => {
                let records =
                    rhumbly_eval::fetch(root, &args.selection.into(), args.allow_network)?;
                emit_fetch(output, records)
            }
        }
    }
}

impl TruthCommand {
    pub(super) fn run(self, root: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        let Self::Build(args) = self;
        let records = rhumbly_eval::build_truth(
            root,
            &TruthOptions {
                corpus: args.selection.into(),
                allow_network: args.allow_network,
                trust_tool: args.trust_tool,
                per_repo: args.per_repo,
                seed: args.seed,
            },
        )?;
        emit_truth(output, records)
    }
}

fn emit_fetch(output: &mut Output<impl Write>, records: Vec<FetchRecord>) -> anyhow::Result<()> {
    let lines = records
        .iter()
        .map(|record| {
            format!(
                "{} {} {}{}",
                record.id,
                record.status.label(),
                escaped_path(&record.path),
                detail(record.reason.as_deref()),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    output.emit(
        "rhumbly.eval.corpus_fetch.v1",
        json!({"records": records}),
        format_args!("{lines}"),
    )?;
    anyhow::ensure!(
        !records
            .iter()
            .any(|record| matches!(record.status, FetchStatus::Failed)),
        "one or more corpus fetches failed"
    );
    Ok(())
}

fn emit_truth(output: &mut Output<impl Write>, records: Vec<TruthRecord>) -> anyhow::Result<()> {
    for record in &records {
        if matches!(record.status, TruthStatus::Unavailable) {
            eprintln!("warning: {}{}", record.id, detail(record.reason.as_deref()));
        }
    }
    let lines = records
        .iter()
        .map(|record| {
            format!(
                "{} {}{}{}",
                record.id,
                record.status.label(),
                record
                    .queries
                    .map_or_else(String::new, |count| format!(" ({count} queries)")),
                detail(record.reason.as_deref()),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    output.emit(
        "rhumbly.eval.truth_build.v1",
        json!({"records": records}),
        format_args!("{lines}"),
    )?;
    anyhow::ensure!(
        !records
            .iter()
            .any(|record| matches!(record.status, TruthStatus::Failed)),
        "one or more truth builds failed"
    );
    Ok(())
}

fn detail(reason: Option<&str>) -> String {
    reason.map_or_else(String::new, |reason| format!(" ({})", escaped(reason)))
}

// Select the command tree in which leaf --repo values are manifest IDs. The
// original global workspace argument stays available in every existing mode.
pub(crate) fn uses_corpus_options(args: &[OsString]) -> bool {
    let mut words = args.iter().skip(1).filter_map(|word| word.to_str());
    if next_command(&mut words) != Some("eval") {
        return false;
    }
    let mut command = next_command(&mut words);
    if command == Some("help") {
        command = next_command(&mut words);
    }
    match command {
        Some("corpus") => next_command(&mut words) == Some("fetch"),
        Some("truth") => next_command(&mut words) == Some("build"),
        Some("run") => words.any(|word| word == "--corpus" || word == "--help" || word == "-h"),
        _ => false,
    }
}

fn next_command<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    while let Some(word) = words.next() {
        match word {
            "--repo" | "--format" => {
                words.next();
            }
            _ if word.starts_with("--repo=") || word.starts_with("--format=") => {}
            _ => return Some(word),
        }
    }
    None
}

pub(crate) fn configure(command: clap::Command) -> clap::Command {
    let scope = |command: clap::Command| {
        command.mut_arg("repos", |argument| argument.long("repo").hide(false))
    };
    command
        .mut_subcommand("run", scope)
        .mut_subcommand("corpus", |command| command.mut_subcommand("fetch", scope))
        .mut_subcommand("truth", |command| command.mut_subcommand("build", scope))
}
