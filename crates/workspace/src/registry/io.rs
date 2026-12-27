//! Bounded atomic persistence for [`super::RepoRegistry`].

use super::{
    MAX_REGISTERED_REPOS, MAX_REGISTRY_FILE_BYTES, REGISTRY_SCHEMA_VERSION, RegisteredRepo,
    RegistryError, RepoRegistry,
};
use crate::open_regular_path_no_follow;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedRegistry {
    schema_version: u32,
    repos: Vec<RegisteredRepo>,
}

pub(super) fn load_or_new_registry(path: &Path) -> Result<RepoRegistry, RegistryError> {
    let clean = path.components().as_path();
    match fs::symlink_metadata(clean) {
        Ok(_) => load_registry(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(RepoRegistry::new()),
        Err(error) => Err(RegistryError::io(path, error)),
    }
}

pub(super) fn load_registry(path: &Path) -> Result<RepoRegistry, RegistryError> {
    let clean = path.components().as_path();
    let meta = fs::symlink_metadata(clean).map_err(|error| RegistryError::io(path, error))?;
    if meta.file_type().is_symlink() {
        return Err(RegistryError::SymlinkNotAllowed(path.to_owned()));
    }
    if !meta.is_file() {
        return Err(RegistryError::NotRegularFile(path.to_owned()));
    }
    let file = open_regular_path_no_follow(clean).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidInput {
            RegistryError::SymlinkNotAllowed(path.to_owned())
        } else {
            RegistryError::io(path, error)
        }
    })?;
    let file_len = file
        .metadata()
        .map_err(|error| RegistryError::io(path, error))?
        .len();
    if file_len > MAX_REGISTRY_FILE_BYTES {
        return Err(RegistryError::FileTooLarge {
            path: path.to_owned(),
            max_bytes: MAX_REGISTRY_FILE_BYTES,
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(file_len).unwrap_or(0));
    file.take(MAX_REGISTRY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| RegistryError::io(path, error))?;
    if bytes.len() as u64 > MAX_REGISTRY_FILE_BYTES {
        return Err(RegistryError::FileTooLarge {
            path: path.to_owned(),
            max_bytes: MAX_REGISTRY_FILE_BYTES,
        });
    }
    let persisted: PersistedRegistry =
        serde_json::from_slice(&bytes).map_err(|source| RegistryError::InvalidJson {
            path: path.to_owned(),
            source,
        })?;
    if persisted.schema_version != REGISTRY_SCHEMA_VERSION {
        return Err(RegistryError::UnsupportedSchemaVersion(
            persisted.schema_version,
        ));
    }
    RepoRegistry::from_persisted(persisted.repos)
}

pub(super) fn save_registry(registry: &RepoRegistry, path: &Path) -> Result<(), RegistryError> {
    let clean = path.components().as_path();
    if clean.file_name().is_none() {
        return Err(RegistryError::NotRegularFile(path.to_owned()));
    }
    ensure_target_not_symlink(clean, path)?;
    if registry.len() > MAX_REGISTERED_REPOS {
        return Err(RegistryError::TooManyRepos {
            max: MAX_REGISTERED_REPOS,
        });
    }
    let persisted = PersistedRegistry {
        schema_version: REGISTRY_SCHEMA_VERSION,
        repos: registry.list().into_iter().cloned().collect(),
    };
    let mut bytes =
        serde_json::to_vec_pretty(&persisted).map_err(|source| RegistryError::InvalidJson {
            path: path.to_owned(),
            source,
        })?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_REGISTRY_FILE_BYTES {
        return Err(RegistryError::FileTooLarge {
            path: path.to_owned(),
            max_bytes: MAX_REGISTRY_FILE_BYTES,
        });
    }
    atomic_write_owner_only(clean, path, &bytes)
}

fn ensure_target_not_symlink(clean: &Path, original: &Path) -> Result<(), RegistryError> {
    match fs::symlink_metadata(clean) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(RegistryError::SymlinkNotAllowed(original.to_owned()));
            }
            if !meta.is_file() {
                return Err(RegistryError::NotRegularFile(original.to_owned()));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(RegistryError::io(original, error)),
    }
}

fn atomic_write_owner_only(
    clean: &Path,
    original: &Path,
    bytes: &[u8],
) -> Result<(), RegistryError> {
    let parent = clean
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| RegistryError::io(parent, error))?;
    let (temp_path, mut file) = create_temp_file(parent, original)?;
    if let Err(error) = write_and_sync(&mut file, bytes) {
        let _ = fs::remove_file(&temp_path);
        return Err(RegistryError::io(original, error));
    }
    drop(file);
    if let Err(error) = ensure_target_not_symlink(clean, original) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp_path, clean) {
        let _ = fs::remove_file(&temp_path);
        return Err(RegistryError::io(original, error));
    }
    Ok(())
}

fn create_temp_file(parent: &Path, original: &Path) -> Result<(PathBuf, File), RegistryError> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(".rhumbly-registry.{pid}.{seq}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temp_path) {
            Ok(file) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(error) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
                        let _ = fs::remove_file(&temp_path);
                        return Err(RegistryError::io(&temp_path, error));
                    }
                }
                return Ok((temp_path, file));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(RegistryError::io(original, error)),
        }
    }
    Err(RegistryError::io(
        original,
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate unique temporary registry file",
        ),
    ))
}

fn write_and_sync(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()
}
