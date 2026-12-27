//! CLI wiring for explicit multi-repository registration (FR-01).

use crate::output::Output;
use clap::Subcommand;
use rhumbly_workspace::registry::{RepoId, RepoRegistry};
use std::{io::Write, path::PathBuf};

#[derive(clap::Args)]
pub(super) struct RegistryArgs {
    /// Explicit JSON registry file path.
    #[arg(long, global = true, value_name = "PATH")]
    registry: Option<PathBuf>,

    #[command(subcommand)]
    command: RegistryCommand,
}

#[derive(Subcommand)]
pub(super) enum RegistryCommand {
    /// Register a Git repository or non-Git directory.
    Add {
        /// Stable repository identifier (`[A-Za-z0-9._-]`, <= 128 bytes).
        id: String,
        /// Directory path to register.
        root: PathBuf,
        /// Optional human-readable label.
        #[arg(long)]
        label: Option<String>,
    },
    /// Remove a registered repository by identifier.
    Remove {
        /// Repository identifier to remove.
        id: String,
        /// Also remove the registered repository's Rhumbly index database and sidecars.
        #[arg(long)]
        purge: bool,
    },
    /// List registered repositories in deterministic identifier order.
    List,
}

impl RegistryArgs {
    pub(super) fn run(self, output: &mut Output<impl Write>) -> anyhow::Result<()> {
        let registry_path = self
            .registry
            .ok_or_else(|| anyhow::anyhow!("--registry <PATH> is required"))?;
        match self.command {
            RegistryCommand::Add { id, root, label } => {
                let repo_id = RepoId::new(id)?;
                let mut registry = RepoRegistry::load_or_new(&registry_path)?;
                let entry = registry.register(repo_id, &root, label)?.clone();
                registry.save(&registry_path)?;
                output.registry_added(&registry_path, &entry)
            }
            RegistryCommand::Remove { id, purge } => {
                let repo_id = RepoId::new(id)?;
                let mut registry = RepoRegistry::load(&registry_path)?;
                let entry = registry.resolve(&repo_id).ok_or_else(|| {
                    anyhow::anyhow!("repository identifier {repo_id:?} is not registered")
                })?;
                let purged = if purge {
                    rhumbly_index::purge(&entry.root)?
                } else {
                    false
                };
                let removed = registry.unregister(&repo_id)?;
                registry.save(&registry_path)?;
                output.registry_removed(&registry_path, &removed, purged)
            }
            RegistryCommand::List => {
                let registry = RepoRegistry::load_or_new(&registry_path)?;
                let repos = registry.list();
                output.registry_list(&registry_path, &repos)
            }
        }
    }
}
