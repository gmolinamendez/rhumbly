//! Non-overwriting development artifact output.
use crate::{
    EvalError, Output, Query, Span, environment::Environment, results::ToolName, summary::Status,
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize)]
pub(crate) struct Raw<'a> {
    pub(crate) schema: &'static str,
    pub(crate) signal: &'static str,
    pub(crate) tool: &'static str,
    pub(crate) query: &'a Query,
    pub(crate) truth: &'a [Span],
    pub(crate) status: Status,
    pub(crate) detail: Option<String>,
    pub(crate) query_seconds: Option<f64>,
    pub(crate) output: Option<Output>,
}

pub(crate) fn prepare_output(
    root: &Path,
    out: Option<&Path>,
    env: &Environment,
    tools: &BTreeSet<ToolName>,
) -> Result<PathBuf, EvalError> {
    let out = if let Some(out) = out {
        fs::create_dir_all(out)?;
        out.to_owned()
    } else {
        let evaluation = root.join("eval");
        if evaluation.canonicalize()? != evaluation {
            return Err(EvalError::Invalid(
                "evaluation data must be inside the workspace".into(),
            ));
        }
        let parent = evaluation.join("results");
        match fs::create_dir(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        if !parent.symlink_metadata()?.is_dir() {
            return Err(EvalError::Invalid(
                "default results directory must be inside evaluation data".into(),
            ));
        }
        let out = parent.join(env.directory_name());
        match fs::create_dir(&out) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(EvalError::Invalid(format!(
                    "evaluation output directory already exists: {out:?}; choose a fresh --out directory"
                )));
            }
            Err(error) => return Err(error.into()),
        }
        out
    };
    if !out.symlink_metadata()?.is_dir() || fs::read_dir(&out)?.next().is_some() {
        return Err(EvalError::Invalid(
            "evaluation output must be an empty directory".into(),
        ));
    }
    let raw = out.join("raw");
    fs::create_dir(&raw)?;
    for tool in tools {
        fs::create_dir(raw.join(tool.label()))?;
    }
    Ok(out)
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), EvalError> {
    let mut writer = BufWriter::new(File::create_new(path)?);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}
