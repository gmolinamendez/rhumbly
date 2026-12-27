use rhumbly_daemon::{
    DaemonClient, DaemonCommand, DaemonError, ErrorCode, ResponsePayload, SessionToken,
};
use rhumbly_workspace::Workspace;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

pub(crate) fn read_graph_command(
    root: &Path,
    timeout: Duration,
    command: DaemonCommand,
) -> anyhow::Result<Option<ResponsePayload>> {
    static REQUEST_SEQUENCE: AtomicU64 = AtomicU64::new(1);
    let workspace = rhumbly_workspace::discover(root)?;
    let Some(mut client) = connect_workspace_daemon(&workspace, timeout) else {
        return Ok(None);
    };
    let id = format!(
        "graph-{}-{}",
        std::process::id(),
        REQUEST_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    match client.send(id, command) {
        Ok(response)
            if response.request_id.is_empty()
                && response
                    .error
                    .as_ref()
                    .is_some_and(|error| error.code == ErrorCode::InvalidRequest) =>
        {
            Ok(None)
        }
        Ok(response) => Ok(Some(response.into_result()?)),
        Err(DaemonError::Ipc(_) | DaemonError::FrameTooLarge(_)) => Ok(None),
        Err(DaemonError::Protocol(error))
            if error == "daemon closed connection before responding" =>
        {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn connect_workspace_daemon(
    workspace: &Workspace,
    timeout: Duration,
) -> Option<DaemonClient> {
    let index_dir = workspace.index_dir();
    let meta = fs::symlink_metadata(&index_dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let daemon_dir = index_dir.join("daemon");
    let daemon_meta = fs::symlink_metadata(&daemon_dir).ok()?;
    if daemon_meta.file_type().is_symlink() || !daemon_meta.is_dir() {
        return None;
    }
    let socket_path = daemon_dir.join("socket");
    let mut token_os = socket_path.clone().into_os_string();
    token_os.push(".token");
    let token_path = PathBuf::from(token_os);
    if !socket_path.exists() || !token_path.exists() {
        return None;
    }
    let token = SessionToken::read_from_file(&token_path).ok()?;
    let mut client = DaemonClient::connect(&socket_path, token.as_str())
        .ok()?
        .for_repo(workspace.root.clone());
    let client_timeout =
        rhumbly_daemon::DEFAULT_REQUEST_TIMEOUT.max(timeout.saturating_add(Duration::from_secs(5)));
    let _ = client.set_timeout(client_timeout);
    Some(client)
}
