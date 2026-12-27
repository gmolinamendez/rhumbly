use crate::{daemon::write_new_token, output::escaped};
use rhumbly_ui::{UiConfig, UiServer};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(clap::Args)]
pub(super) struct UiArgs {
    /// Local port. Use 0 to ask the OS for an available port.
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Write the bearer token to a new owner-only file instead of stderr.
    #[arg(long)]
    token_file: Option<PathBuf>,
}

impl UiArgs {
    pub(super) fn run(self, repo: &Path) -> anyhow::Result<()> {
        let root = rhumbly_workspace::discover(repo)?.root;
        let (interrupt, wait) = mpsc::sync_channel(1);
        ctrlc::set_handler(move || {
            let _ = interrupt.try_send(());
        })?;
        let handle = UiServer::bind(UiConfig::new(root, self.port))?.start()?;
        if let Some(path) = self.token_file {
            write_new_token(&path, handle.token().as_str())?;
            eprintln!("ui: token file {}", escaped(&path.to_string_lossy()));
        } else {
            eprintln!("ui: session token {}", handle.token().as_str());
        }
        eprintln!("ui: http://{}", handle.local_addr());
        wait.recv()?;
        drop(handle);
        Ok(())
    }
}
