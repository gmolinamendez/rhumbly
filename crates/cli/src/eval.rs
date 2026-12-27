//! CLI transport for the development evaluation harness.
use crate::output::{Output, escaped};
use clap::{Subcommand, ValueEnum};
use rhumbly_eval::{DEV_NOTICE, RunOptions, Suite, ToolName};
use serde_json::json;
mod corpus;
pub(super) use corpus::{configure, uses_corpus_options};

use std::{
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub(super) enum EvalCommand {
    /// Run the development evaluation suite.
    Run(RunArgs),
    /// Verify the locked holdout.
    Holdout {
        #[command(subcommand)]
        command: Check,
    },
    /// Validate or fetch the pinned development corpus.
    Corpus {
        #[command(subcommand)]
        command: corpus::CorpusCommand,
    },
    /// Build independent development query labels.
    Truth {
        #[command(subcommand)]
        command: corpus::TruthCommand,
    },
}

#[derive(Subcommand)]
pub(super) enum Check {
    /// Verify the input without editing it.
    Check,
}

#[derive(clap::Args)]
pub(super) struct RunArgs {
    /// Query suite to run.
    #[arg(long, value_enum)]
    suite: SuiteArg,
    /// Score generated queries against pinned corpus checkouts.
    #[arg(long)]
    corpus: bool,
    #[command(flatten)]
    selection: corpus::Selection,
    /// Directory for the run artifacts.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Comma-separated tools to attempt.
    #[arg(
        long,
        value_enum,
        value_delimiter = ',',
        default_value = "rhumbly,ripgrep"
    )]
    tools: Vec<ToolArg>,
    /// Override ripgrep discovery with an absolute executable path.
    #[arg(long, value_name = "ABSOLUTE")]
    rg_path: Option<PathBuf>,
    /// Shared byte budget for returned source.
    #[arg(long)]
    budget: Option<usize>,
    /// Random seed for the paired bootstrap.
    #[arg(long)]
    seed: Option<u64>,
}

#[derive(Clone, Copy, ValueEnum)]
enum SuiteArg {
    Dev,
    Holdout,
}

#[derive(Clone, Copy, ValueEnum)]
enum ToolArg {
    Rhumbly,
    Ripgrep,
}

impl EvalCommand {
    pub(super) fn run(self, root: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        match self {
            Self::Run(args) => args.run(root, output),
            Self::Holdout {
                command: Check::Check,
            } => {
                rhumbly_eval::check_holdout(root)?;
                output.emit(
                    "rhumbly.eval.holdout_check.v1",
                    json!({"valid": true}),
                    format_args!("holdout lock matches"),
                )
            }
            Self::Corpus { command } => command.run(root, output),
            Self::Truth { command } => command.run(root, output),
        }
    }
}

impl RunArgs {
    fn run(self, root: &Path, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        let suite = match self.suite {
            SuiteArg::Dev => Suite::Dev,
            SuiteArg::Holdout => return Err(rhumbly_eval::EvalError::HoldoutUnavailable.into()),
        };
        eprintln!("{DEV_NOTICE}");
        let mut invocation: Vec<_> = std::env::args_os().collect();
        if let Some(executable) = invocation.first_mut() {
            *executable = std::env::current_exe()?.into_os_string();
        }
        let options = RunOptions {
            root: root.to_owned(),
            suite,
            out: self.out,
            tools: self
                .tools
                .into_iter()
                .map(|tool| match tool {
                    ToolArg::Rhumbly => ToolName::Rhumbly,
                    ToolArg::Ripgrep => ToolName::Ripgrep,
                })
                .collect(),
            rg_path: self.rg_path,
            budget_bytes: self.budget,
            seed: self.seed,
            invocation_directory: std::env::current_dir()?,
            invocation,
        };
        let artifacts = if self.corpus {
            let run = rhumbly_eval::run_corpus(&options, &self.selection.into())?;
            for note in &run.notes {
                eprintln!("note: {note}");
            }
            run.out
        } else {
            if self.selection.is_selected() {
                anyhow::bail!("--cache and corpus repository selection require --corpus");
            }
            rhumbly_eval::run(&options)?
        };
        output.emit(
            "rhumbly.eval.run.v1",
            json!({"signal": rhumbly_eval::SIGNAL, "out": artifacts}),
            format_args!(
                "development artifacts {}",
                escaped(&artifacts.to_string_lossy())
            ),
        )
    }
}
