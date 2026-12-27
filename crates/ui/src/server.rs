//! Loopback-only HTTP/1.1 server with bounded worker pool and clean shutdown (§6).

mod pool;

use crate::{
    UiError, api, assets,
    auth::{SessionToken, extract_bearer_token},
    http::{READ_TIMEOUT, Response, StatusCode, WRITE_TIMEOUT, read_request},
};
use pool::WorkerPool;
use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Maximum number of concurrent request-handling worker threads.
pub const MAX_CONCURRENT_CONNECTIONS: usize = 8;

/// Validated bind address guaranteed to be `127.0.0.1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopbackBind(SocketAddrV4);

impl LoopbackBind {
    /// Creates a loopback bind address on `127.0.0.1:<port>`.
    pub const fn localhost(port: u16) -> Self {
        Self(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
    }

    /// Accepts only `127.0.0.1:<port>`, rejecting any non-loopback or wildcard address.
    pub fn try_from_addr(addr: SocketAddr) -> Result<Self, UiError> {
        match addr {
            SocketAddr::V4(v4) if *v4.ip() == Ipv4Addr::LOCALHOST => Ok(Self(v4)),
            _ => Err(UiError::NonLoopbackAddress(addr)),
        }
    }

    /// Returns the validated `SocketAddr`.
    pub const fn addr(self) -> SocketAddr {
        SocketAddr::V4(self.0)
    }
}

/// Configuration for the local graph explorer server.
#[derive(Clone, Debug)]
pub struct UiConfig {
    /// Workspace directory containing the project and its `.git/rhumbly` or `.rhumbly` index.
    pub workspace_root: PathBuf,
    /// Strictly loopback bind address (`127.0.0.1:<port>`).
    pub bind: LoopbackBind,
    /// Read-only query timeout for SQLite snapshot operations.
    pub query_timeout: Duration,
}

impl UiConfig {
    /// Creates a config bound to `127.0.0.1:<port>`.
    pub fn new(workspace_root: PathBuf, port: u16) -> Self {
        Self {
            workspace_root,
            bind: LoopbackBind::localhost(port),
            query_timeout: Duration::from_secs(5),
        }
    }

    /// Creates a config from an arbitrary `SocketAddr`, rejecting non-`127.0.0.1` addresses.
    pub fn with_bind_addr(workspace_root: PathBuf, addr: SocketAddr) -> Result<Self, UiError> {
        Ok(Self {
            workspace_root,
            bind: LoopbackBind::try_from_addr(addr)?,
            query_timeout: Duration::from_secs(5),
        })
    }
}

/// Bound loopback HTTP server ready to accept connections.
pub struct UiServer {
    workspace_root: PathBuf,
    listener: TcpListener,
    local_addr: SocketAddr,
    token: SessionToken,
    query_timeout: Duration,
}

impl UiServer {
    /// Generates a fresh session token and binds strictly to `127.0.0.1`.
    pub fn bind(config: UiConfig) -> Result<Self, UiError> {
        if config.query_timeout.is_zero() {
            return Err(UiError::InvalidConfig("query_timeout must be non-zero"));
        }
        let token = SessionToken::generate()?;
        let bind_addr = config.bind.addr();
        let listener = TcpListener::bind(bind_addr)?;
        let local_addr = listener.local_addr()?;
        LoopbackBind::try_from_addr(local_addr)?;
        Ok(Self {
            workspace_root: config.workspace_root,
            listener,
            local_addr,
            token,
            query_timeout: config.query_timeout,
        })
    }

    /// Returns the actual bound loopback address (useful when binding port `0`).
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the per-session bearer token required by `/api/*`.
    pub const fn token(&self) -> &SessionToken {
        &self.token
    }

    /// Starts the accept loop on a background thread and returns a lifecycle handle.
    pub fn start(self) -> Result<UiHandle, UiError> {
        let shared = Arc::new(ServerState {
            workspace_root: self.workspace_root,
            token: self.token,
            query_timeout: self.query_timeout,
            shutdown: AtomicBool::new(false),
            pool: WorkerPool::new(MAX_CONCURRENT_CONNECTIONS),
        });
        let accept_state = Arc::clone(&shared);
        let listener = self.listener;
        let accept_thread = thread::Builder::new()
            .name("rhumbly-ui-accept".to_owned())
            .spawn(move || accept_loop(listener, accept_state))?;
        Ok(UiHandle {
            local_addr: self.local_addr,
            shared,
            accept_thread: Some(accept_thread),
        })
    }
}

/// Handle to a running local explorer server. Shuts down cleanly on `shutdown()` or `Drop`.
pub struct UiHandle {
    local_addr: SocketAddr,
    shared: Arc<ServerState>,
    accept_thread: Option<JoinHandle<()>>,
}

impl UiHandle {
    /// Returns the bound `127.0.0.1:<port>` socket address.
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the per-session bearer token required for `/api/*`.
    pub fn token(&self) -> &SessionToken {
        &self.shared.token
    }

    /// Signals shutdown, wakes the accept loop, and waits for active workers to finish.
    pub fn shutdown(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        self.shared.pool.begin_shutdown();
        let _ = TcpStream::connect_timeout(&self.local_addr, Duration::from_millis(250));
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        self.shared.pool.wait_idle();
    }
}

impl Drop for UiHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct ServerState {
    workspace_root: PathBuf,
    token: SessionToken,
    query_timeout: Duration,
    shutdown: AtomicBool,
    pool: WorkerPool,
}

struct WorkerGuard {
    state: Arc<ServerState>,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.state.pool.release();
    }
}

fn accept_loop(listener: TcpListener, state: Arc<ServerState>) {
    while !state.shutdown.load(Ordering::Acquire) {
        let (mut stream, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(_) if state.shutdown.load(Ordering::Acquire) => break,
            Err(_) => continue,
        };
        if state.shutdown.load(Ordering::Acquire) {
            break;
        }
        if peer.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
            continue;
        }
        if !state.pool.try_acquire() {
            reject_busy(&mut stream);
            continue;
        }
        let worker_state = Arc::clone(&state);
        if thread::Builder::new()
            .name("rhumbly-ui-worker".to_owned())
            .spawn(move || {
                let _guard = WorkerGuard {
                    state: worker_state.clone(),
                };
                handle_connection(&mut stream, &worker_state);
            })
            .is_err()
        {
            state.pool.release();
        }
    }
}

fn reject_busy(stream: &mut TcpStream) {
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let response = Response::json_error(
        StatusCode::ServiceUnavailable,
        "too many concurrent connections",
    );
    let _ = response.write_to(stream);
    finish_stream(stream);
}

fn handle_connection(stream: &mut TcpStream, state: &ServerState) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let response = match read_request(stream) {
        Ok(Some(request)) => route_request(
            &request,
            &state.token,
            &state.workspace_root,
            state.query_timeout,
        ),
        Ok(None) => return,
        Err(parse_err) => parse_err.into_response(),
    };
    let _ = response.write_to(stream);
    finish_stream(stream);
}

fn finish_stream(stream: &mut TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
    // Drain any already-buffered request bytes so BSD/macOS sockets send FIN instead of RST.
    let _ = stream.set_nonblocking(true);
    let mut drain = [0_u8; 2048];
    while matches!(stream.read(&mut drain), Ok(n) if n > 0) {}
}

fn route_request(
    request: &crate::http::Request,
    token: &SessionToken,
    workspace_root: &Path,
    timeout: Duration,
) -> Response {
    if request.path == "/api" || request.path.starts_with("/api/") {
        if request.has_query_param("token") {
            return Response::json_error(
                StatusCode::Unauthorized,
                "API tokens must be passed in Authorization header, not query string",
            );
        }
        let authorized = extract_bearer_token(&request.headers)
            .is_some_and(|candidate| token.matches(candidate));
        if !authorized {
            return Response::json_error(StatusCode::Unauthorized, "unauthorized");
        }
        return api::handle_api(request, workspace_root, timeout);
    }
    if let Some(asset) = assets::serve_asset(&request.path) {
        return asset;
    }
    Response::json_error(StatusCode::NotFound, "not found")
}
