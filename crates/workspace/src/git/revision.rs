use super::GitReadError;
use gix::{Commit, ObjectId, Repository, object::Kind};

const MAX_BASE_BYTES: usize = 4096;
const MAX_OBJECT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REVISION_OBJECTS: usize = 256;

/// Leave object reads to the header-checked traversal. Gitoxide's revision
/// navigation can otherwise peel a tag or load an object before we see its ID.
pub(super) fn resolve<'repo>(
    repository: &'repo Repository,
    base: &str,
) -> Result<Commit<'repo>, GitReadError> {
    if base.is_empty()
        || base.len() > MAX_BASE_BYTES
        || base.contains(':')
        || base.contains("@{")
        || base.contains("^{/")
        || base.contains("..")
    {
        return Err(GitReadError::InvalidBase);
    }
    let split = base.find(['^', '~']).unwrap_or(base.len());
    if split == 0 {
        return Err(GitReadError::InvalidBase);
    }
    let id = repository
        .rev_parse_single(gix::bstr::BStr::new(&base[..split]))
        .map_err(|_| GitReadError::InvalidBase)?
        .detach();
    let mut remaining = MAX_REVISION_OBJECTS;
    let mut commit = peel(repository, id, &mut remaining)?;
    let mut suffix = &base[split..];
    while !suffix.is_empty() {
        let end = suffix[1..]
            .find(['^', '~'])
            .map_or(suffix.len(), |index| index + 1);
        commit = parent(repository, commit, &suffix[..end], &mut remaining)?;
        suffix = &suffix[end..];
    }
    Ok(commit)
}

fn parent<'repo>(
    repository: &'repo Repository,
    mut commit: Commit<'repo>,
    step: &str,
    remaining: &mut usize,
) -> Result<Commit<'repo>, GitReadError> {
    let (operator, number) = step.split_at(1);
    if matches!(step, "^{}" | "^{commit}") {
        return Ok(commit);
    }
    let count = if number.is_empty() {
        1
    } else {
        number
            .parse::<usize>()
            .map_err(|_| GitReadError::InvalidBase)?
    };
    if count > MAX_REVISION_OBJECTS {
        return Err(GitReadError::InvalidBase);
    }
    if count == 0 {
        return Ok(commit);
    }
    let (hops, offset) = if operator == "~" {
        (count, 0)
    } else {
        (1, count - 1)
    };
    for _ in 0..hops {
        let id = commit
            .parent_ids()
            .nth(offset)
            .ok_or(GitReadError::InvalidBase)?;
        commit = peel(repository, id.detach(), remaining)?;
    }
    Ok(commit)
}

fn peel<'repo>(
    repository: &'repo Repository,
    mut id: ObjectId,
    remaining: &mut usize,
) -> Result<Commit<'repo>, GitReadError> {
    loop {
        *remaining = remaining.checked_sub(1).ok_or(GitReadError::InvalidBase)?;
        let header = repository
            .find_header(id)
            .map_err(|_| GitReadError::InvalidBase)?;
        if header.size() > MAX_OBJECT_BYTES {
            return Err(GitReadError::InvalidBase);
        }
        match header.kind() {
            Kind::Commit => {
                return repository
                    .find_commit(id)
                    .map_err(|_| GitReadError::InvalidBase);
            }
            Kind::Tag => {
                id = repository
                    .find_tag(id)
                    .and_then(|tag| tag.target_id().map(|id| id.detach()))
                    .map_err(|_| GitReadError::InvalidBase)?;
            }
            _ => return Err(GitReadError::InvalidBase),
        }
    }
}
