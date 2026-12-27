//! Runs the development suite and writes its reproducible artifacts.
use crate::{
    Budget, CorpusOptions, EvalError, Query, Ripgrep, Suite, Tool,
    artifacts::{prepare_output, write_json},
    environment::Environment,
    queries::{DevSuitePath, load_dev},
    reproduction::Reproduction,
    rhumbly::{self, Scope},
    summary,
    truth::CallerTruth,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

mod corpus;
mod record;
mod run;
pub use corpus::{CorpusRun, run_corpus};
use run::Run;

/// Development suite's source-text budget before a CLI override.
pub const DEV_BUDGET_BYTES: usize = 20_000;
/// Development suite's reproducible bootstrap seed.
pub const DEV_SEED: u64 = 42;
const DEV_TIMEOUT: Duration = rhumbly_search::DEFAULT_TIMEOUT;

/// Available runner names.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ToolName {
    /// Rhumbly engine.
    Rhumbly,
    /// ripgrep executable.
    Ripgrep,
}

impl ToolName {
    const ALL: [Self; 2] = [Self::Rhumbly, Self::Ripgrep];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Rhumbly => "rhumbly",
            Self::Ripgrep => "ripgrep",
        }
    }
}

/// Development run inputs supplied by the transport.
pub struct RunOptions {
    /// Workspace containing the evaluation data.
    pub root: PathBuf,
    /// Query suite to run.
    pub suite: Suite,
    /// Explicit output directory, or the dated results directory.
    pub out: Option<PathBuf>,
    /// Tools to attempt.
    pub tools: Vec<ToolName>,
    /// Optional absolute path to the ripgrep executable.
    pub rg_path: Option<PathBuf>,
    /// Shared byte-budget override.
    pub budget_bytes: Option<usize>,
    /// Bootstrap seed override.
    pub seed: Option<u64>,
    /// Current working directory for reproducing the invocation.
    pub invocation_directory: PathBuf,
    /// Executable and exact invocation arguments.
    pub invocation: Vec<OsString>,
}

/// Evaluates the development suite and returns the directory written.
pub fn run(options: &RunOptions) -> Result<PathBuf, EvalError> {
    options.suite.ensure_development()?;
    let root = options.root.canonicalize()?;
    let queries = load_dev(DevSuitePath::under(&root))?;
    let caller_truth = CallerTruth::load(&root, &queries)?;
    run_with(
        options,
        &root,
        caller_truth,
        Scope::Fixture,
        |run, ripgrep| run.evaluate(&root, &queries, ripgrep),
    )
}

fn run_with(
    options: &RunOptions,
    root: &Path,
    caller_truth: CallerTruth,
    scope: Scope,
    evaluate: impl FnOnce(&mut Run<'_>, Option<&mut Ripgrep>) -> Result<(), EvalError>,
) -> Result<PathBuf, EvalError> {
    let budget = Budget {
        bytes: options.budget_bytes.unwrap_or(DEV_BUDGET_BYTES),
        timeout: DEV_TIMEOUT,
    };
    let seed = options.seed.unwrap_or(DEV_SEED);
    let tools = validate_options(options, budget)?;
    let (out, mut ripgrep) = prepare_run(options, root, &tools, scope)?;
    let mut run = Run {
        budget,
        out: &out,
        caller_truth,
        tools,
        observations: Vec::new(),
        index_times: Vec::new(),
        scope,
    };
    evaluate(&mut run, ripgrep.as_mut())?;
    let summary = summary::summarize(
        &run.observations,
        budget,
        seed,
        run.index_times,
        scope.index_timeout(),
    );
    write_json(&out.join("summary.json"), &summary)?;
    Ok(out)
}

fn prepare_run(
    options: &RunOptions,
    root: &Path,
    tools: &BTreeSet<ToolName>,
    scope: Scope,
) -> Result<(PathBuf, Option<Ripgrep>), EvalError> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let ripgrep = match &options.rg_path {
        Some(executable) if tools.contains(&ToolName::Ripgrep) => {
            Some(Ripgrep::at(root, &path, executable)?)
        }
        Some(_) => {
            return Err(EvalError::Invalid(
                "--rg-path requires ripgrep in --tools".into(),
            ));
        }
        None if tools.contains(&ToolName::Ripgrep) => Some(Ripgrep::discover(root, &path)),
        None => None,
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.parent().is_some());
    let replay = Reproduction::new(
        root,
        &options.invocation_directory,
        &options.invocation,
        home.as_deref(),
    )?;
    let env = Environment::capture(
        root,
        &path,
        versions(tools, ripgrep.as_ref()),
        replay.cwd,
        home.as_deref(),
        scope == Scope::Corpus,
    );
    let out = prepare_output(root, options.out.as_deref(), &env, tools)?;
    write_json(&out.join("env.json"), &env)?;
    File::create_new(out.join("commands.txt"))?.write_all(replay.commands.as_bytes())?;
    Ok((out, ripgrep))
}

fn validate_options(options: &RunOptions, budget: Budget) -> Result<BTreeSet<ToolName>, EvalError> {
    let tools: BTreeSet<_> = options.tools.iter().copied().collect();
    let max_budget = rhumbly_context::MAX_BUDGET_BYTES;
    if !(1..=max_budget).contains(&budget.bytes) {
        return Err(EvalError::Invalid(format!(
            "evaluation budget must be between 1 and {max_budget} bytes"
        )));
    }
    if tools.is_empty() || tools.len() != options.tools.len() {
        return Err(EvalError::Invalid(
            "select a nonempty list of distinct tools".into(),
        ));
    }
    Ok(tools)
}

fn versions(
    tools: &BTreeSet<ToolName>,
    ripgrep: Option<&Ripgrep>,
) -> BTreeMap<&'static str, Option<String>> {
    tools
        .iter()
        .map(|tool| {
            let version = match tool {
                ToolName::Rhumbly => Some(rhumbly::VERSION),
                ToolName::Ripgrep => ripgrep.and_then(Tool::version),
            };
            (tool.label(), version.map(str::to_owned))
        })
        .collect()
}
