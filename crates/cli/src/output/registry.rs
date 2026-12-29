use super::{Output, escaped, escaped_path};
use rhumbly_workspace::registry::{REGISTRY_SCHEMA_VERSION, RegisteredRepo, RepoId, RepoKind};
use serde::Serialize;
use std::{fmt::Write as _, io::Write, path::Path};

impl<W: Write> Output<W> {
    pub(crate) fn registry_added(
        &mut self,
        registry: &Path,
        repo: &RegisteredRepo,
    ) -> anyhow::Result<()> {
        let compact = format!(
            "registry add: {}  {}  {}{}",
            escaped(repo.id.as_str()),
            repo.kind.as_str(),
            escaped_path(&repo.root),
            format_label(repo.label.as_deref()),
        );
        self.emit(
            "rhumbly.registry.add.v1",
            RegistryMutationFields {
                schema_version: REGISTRY_SCHEMA_VERSION,
                registry,
                repo: RepoFields::from(repo),
            },
            format_args!("{compact}"),
        )
    }

    pub(crate) fn registry_removed(
        &mut self,
        registry: &Path,
        repo: &RegisteredRepo,
        purged: bool,
    ) -> anyhow::Result<()> {
        let compact = format!(
            "registry remove: {}  {}  {}{}{}",
            escaped(repo.id.as_str()),
            repo.kind.as_str(),
            escaped_path(&repo.root),
            format_label(repo.label.as_deref()),
            if purged { "  Rhumbly index purged" } else { "" },
        );
        self.emit(
            "rhumbly.registry.remove.v1",
            RegistryRemoveFields {
                schema_version: REGISTRY_SCHEMA_VERSION,
                registry,
                purged,
                removed: RepoFields::from(repo),
            },
            format_args!("{compact}"),
        )
    }

    pub(crate) fn registry_list(
        &mut self,
        registry: &Path,
        repos: &[&RegisteredRepo],
    ) -> anyhow::Result<()> {
        let mut compact = String::new();
        for repo in repos {
            let _ = writeln!(
                compact,
                "{}  {}  {}{}",
                escaped(repo.id.as_str()),
                repo.kind.as_str(),
                escaped_path(&repo.root),
                format_label(repo.label.as_deref()),
            );
        }
        let _ = write!(compact, "-- {} repos", repos.len());
        let fields = RegistryListFields {
            schema_version: REGISTRY_SCHEMA_VERSION,
            registry,
            count: repos.len(),
            repos: repos.iter().copied().map(RepoFields::from).collect(),
        };
        self.emit(
            "rhumbly.registry.list.v1",
            fields,
            format_args!("{compact}"),
        )
    }
}

fn format_label(label: Option<&str>) -> String {
    match label {
        Some(text) => format!("  label {}", escaped(text)),
        None => String::new(),
    }
}

#[derive(Serialize)]
struct RegistryMutationFields<'a> {
    schema_version: u32,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified")]
    registry: &'a Path,
    repo: RepoFields<'a>,
}

#[derive(Serialize)]
struct RegistryRemoveFields<'a> {
    schema_version: u32,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified")]
    registry: &'a Path,
    purged: bool,
    removed: RepoFields<'a>,
}

#[derive(Serialize)]
struct RegistryListFields<'a> {
    schema_version: u32,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified")]
    registry: &'a Path,
    count: usize,
    repos: Vec<RepoFields<'a>>,
}

#[derive(Serialize)]
struct RepoFields<'a> {
    id: &'a RepoId,
    #[serde(serialize_with = "rhumbly_core::serialize_simplified")]
    root: &'a Path,
    kind: RepoKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
}

impl<'a> From<&'a RegisteredRepo> for RepoFields<'a> {
    fn from(repo: &'a RegisteredRepo) -> Self {
        Self {
            id: &repo.id,
            root: &repo.root,
            kind: repo.kind,
            label: repo.label.as_deref(),
        }
    }
}
