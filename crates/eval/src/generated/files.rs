use super::Repository;
use crate::{
    EvalError, Query, Suite,
    artifacts::write_json,
    corpus::cache::{ensure_directory, regular_or_missing},
    data_file,
    scratch::Scratch,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::Path,
};

const DIRECTORY: &str = "eval/queries/dev-generated";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_QUERIES: usize = 5000;

fn names(repo: &Repository) -> (String, String) {
    (
        format!("{}.jsonl", repo.id),
        format!("{}.meta.json", repo.id),
    )
}

pub(super) fn write(
    root: &Path,
    repo: &Repository,
    queries: &[Query],
    metadata: &impl Serialize,
) -> Result<(), EvalError> {
    let root = root.canonicalize()?;
    let parent = root.join("eval/queries");
    if parent.canonicalize()? != parent || !parent.is_dir() {
        return Err(EvalError::Invalid(
            "generated truth must be inside evaluation data".into(),
        ));
    }
    let destination = root.join(DIRECTORY);
    ensure_directory(&destination)?;
    let (query_name, meta_name) = names(repo);
    let query_path = destination.join(&query_name);
    let meta_path = destination.join(&meta_name);
    regular_or_missing(&query_path)?;
    regular_or_missing(&meta_path)?;
    let scratch = Scratch::create_in(&destination)?;
    let staged_query = scratch.path().join(query_name);
    let staged_meta = scratch.path().join(meta_name);
    write_queries(&staged_query, queries)?;
    let pinned = pin_queries(metadata, &staged_query, queries.len())?;
    write_json(&staged_meta, &pinned)?;
    regular_or_missing(&query_path)?;
    regular_or_missing(&meta_path)?;
    fs::rename(staged_meta, meta_path)?;
    fs::rename(staged_query, query_path)?;
    Ok(())
}

/// Adds the query file digest and count so loading detects edits to the generated queries.
fn pin_queries(
    metadata: &impl Serialize,
    query_path: &Path,
    count: usize,
) -> Result<serde_json::Value, EvalError> {
    let mut metadata = serde_json::to_value(metadata)?;
    let fields = metadata
        .as_object_mut()
        .ok_or_else(|| EvalError::Invalid("generated metadata must be an object".into()))?;
    let digest = blake3::hash(&fs::read(query_path)?);
    fields.insert("queries_blake3".into(), digest.to_hex().to_string().into());
    fields.insert("query_count".into(), count.into());
    Ok(metadata)
}

fn write_queries(path: &Path, queries: &[Query]) -> Result<(), EvalError> {
    let mut writer = BufWriter::new(File::create_new(path)?);
    for query in queries {
        let mut value = serde_json::to_value(query)?;
        if let Some(fields) = value.as_object_mut() {
            fields.remove("fixture");
        }
        serde_json::to_writer(&mut writer, &value)?;
        writer.write_all(b"\n")?;
    }
    writer.flush()?;
    if writer.get_ref().metadata()?.len() > MAX_BYTES {
        return Err(EvalError::Invalid(
            "generated query file exceeds its size limit".into(),
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct Pin {
    schema: String,
    repo: String,
    sha: String,
    queries_blake3: String,
    query_count: usize,
}

/// Verified generated queries and the metadata that pinned them.
pub(crate) struct Generated {
    pub(crate) queries: Vec<Query>,
    pub(crate) meta: serde_json::Value,
}

pub(crate) fn load(
    root: &Path,
    repo: &Repository,
    ids: &mut BTreeSet<String>,
) -> Result<Option<Generated>, EvalError> {
    let base = Path::new(DIRECTORY);
    let (query_name, meta_name) = names(repo);
    let query_path = base.join(query_name);
    if !regular_or_missing(&root.join(&query_path))? {
        return Ok(None);
    }
    let meta = read(root, &base.join(meta_name))?;
    let pin: Pin = serde_json::from_str(&meta)?;
    if pin.schema != "rhumbly.eval.generated_truth.v1" || pin.repo != repo.id || pin.sha != repo.sha
    {
        return Err(EvalError::Invalid(format!(
            "generated truth pin does not match repository {:?}",
            repo.id
        )));
    }
    let text = read(root, &query_path)?;
    if blake3::hash(text.as_bytes()).to_hex().as_str() != pin.queries_blake3 {
        return Err(EvalError::Invalid(format!(
            "generated queries for {:?} do not match their recorded digest",
            repo.id
        )));
    }
    let prefix = format!("{}-", repo.id);
    let mut queries = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if ids.len() == MAX_QUERIES {
            return Err(EvalError::Invalid(
                "corpus suite exceeds its query limit".into(),
            ));
        }
        let query: Query = serde_json::from_str(line)?;
        query.validate()?;
        if query.repo.as_deref() != Some(&repo.id)
            || query.suite != Suite::Dev
            || !query.id.starts_with(&prefix)
            || !ids.insert(query.id.clone())
        {
            return query.invalid("expected a unique development query in the selected repository");
        }
        queries.push(query);
    }
    if queries.len() != pin.query_count {
        return Err(EvalError::Invalid(format!(
            "generated queries for {:?} do not match their recorded count",
            repo.id
        )));
    }
    Ok(Some(Generated {
        queries,
        meta: serde_json::from_str(&meta)?,
    }))
}

fn read(root: &Path, path: &Path) -> Result<String, EvalError> {
    let file = data_file(root, path)?;
    let mut text = String::new();
    if file.metadata()?.len() <= MAX_BYTES {
        file.take(MAX_BYTES + 1).read_to_string(&mut text)?;
        if text.len() as u64 <= MAX_BYTES {
            return Ok(text);
        }
    }
    Err(EvalError::Invalid(format!(
        "generated truth file exceeds its size limit: {path:?}"
    )))
}
