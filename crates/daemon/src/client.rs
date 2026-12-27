use crate::{
    DEFAULT_MAX_FRAME_BYTES, DEFAULT_REQUEST_TIMEOUT, DaemonError,
    ipc::Stream,
    wire::{
        ContextParams, DaemonCommand, DiagnosticsParams, FrameRead, RequestEnvelope,
        ResponseEnvelope, SCHEMA_VERSION, SearchParams, SemanticParams, SymbolParams,
        read_frame_until, write_frame,
    },
};
use std::{
    io::BufReader,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Synchronous client for sending authenticated JSONL requests to [`crate::DaemonServer`].
pub struct DaemonClient {
    reader: BufReader<Stream>,
    writer: Stream,
    token: String,
    repo_path: Option<PathBuf>,
    timeout: Duration,
    max_frame_bytes: usize,
    next_seq: u64,
}

impl DaemonClient {
    /// Connects to the daemon at `socket_path` with default timeouts and frame limits.
    pub fn connect(socket_path: &Path, token: impl Into<String>) -> Result<Self, DaemonError> {
        Self::connect_with_limits(
            socket_path,
            token,
            DEFAULT_REQUEST_TIMEOUT,
            DEFAULT_MAX_FRAME_BYTES,
        )
    }

    /// Connects to the daemon with explicit read/write timeout and frame size cap.
    pub fn connect_with_limits(
        socket_path: &Path,
        token: impl Into<String>,
        timeout: Duration,
        max_frame_bytes: usize,
    ) -> Result<Self, DaemonError> {
        let stream = Stream::connect(socket_path)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
            token: token.into(),
            repo_path: None,
            timeout,
            max_frame_bytes,
            next_seq: 1,
        })
    }

    /// Pins `repo_path` on subsequent requests sent via [`Self::send`].
    pub fn for_repo(mut self, repo_path: impl Into<PathBuf>) -> Self {
        self.repo_path = Some(repo_path.into());
        self
    }

    /// Updates the socket read/write timeout for subsequent calls.
    pub fn set_timeout(&mut self, timeout: Duration) -> Result<(), DaemonError> {
        self.writer.set_read_timeout(Some(timeout))?;
        self.writer.set_write_timeout(Some(timeout))?;
        self.timeout = timeout;
        Ok(())
    }

    /// Sends a command with an explicit `request_id` and waits for its response envelope.
    pub fn send(
        &mut self,
        request_id: impl Into<String>,
        command: DaemonCommand,
    ) -> Result<ResponseEnvelope, DaemonError> {
        let envelope = RequestEnvelope {
            schema_version: SCHEMA_VERSION,
            request_id: request_id.into(),
            auth_token: Some(self.token.clone()),
            repo_path: self.repo_path.clone(),
            command,
        };
        self.send_envelope(&envelope)
    }

    /// Sends a full [`RequestEnvelope`] (allowing custom `repo_path`, `auth_token`, etc.).
    pub fn send_envelope(
        &mut self,
        envelope: &RequestEnvelope,
    ) -> Result<ResponseEnvelope, DaemonError> {
        let written = write_frame(&mut self.writer, envelope, self.max_frame_bytes);
        self.response_after_write(written)
    }

    /// Sends raw JSONL bytes (without trailing newline) and reads one response envelope.
    pub fn send_raw_line(&mut self, raw_line: &[u8]) -> Result<ResponseEnvelope, DaemonError> {
        use std::io::Write;
        let written = self
            .writer
            .write_all(raw_line)
            .and_then(|()| self.writer.write_all(b"\n"))
            .and_then(|()| self.writer.flush())
            .map_err(DaemonError::Ipc);
        self.response_after_write(written)
    }

    /// Reads the response after a write. The server answers a rejected frame (for example,
    /// one over its size limit) and then closes, so the rest of the write can fail with a
    /// broken pipe; its error response is still readable and explains the rejection.
    fn response_after_write(
        &mut self,
        written: Result<(), DaemonError>,
    ) -> Result<ResponseEnvelope, DaemonError> {
        match written {
            Ok(()) => self.read_response(),
            Err(DaemonError::Ipc(error))
                // macOS reports NotConnected (ENOTCONN) instead of a broken pipe when the
                // server has already shut the socket down mid-write.
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::NotConnected
                ) =>
            {
                // Only a rejection can answer a request the server did not fully receive;
                // anything else (a stale success, a read failure) keeps the write error.
                match self.read_response() {
                    Ok(response) if !response.ok => Ok(response),
                    _ => Err(DaemonError::Ipc(error)),
                }
            }
            Err(error) => Err(error),
        }
    }

    /// Sends a `Ping` request.
    pub fn ping(&mut self) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("ping");
        self.send(id, DaemonCommand::Ping)
    }

    /// Sends a `Status` request.
    pub fn status(&mut self) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("status");
        self.send(id, DaemonCommand::Status)
    }

    /// Sends an `Index` request with default walk limits.
    pub fn index(&mut self) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("index");
        self.send(id, DaemonCommand::Index(Default::default()))
    }

    /// Sends a `Search` request.
    pub fn search(&mut self, params: SearchParams) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("search");
        self.send(id, DaemonCommand::Search(params))
    }

    /// Sends a `Symbol` request.
    pub fn symbol(&mut self, params: SymbolParams) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("symbol");
        self.send(id, DaemonCommand::Symbol(params))
    }

    /// Sends a `Context` request.
    pub fn context(&mut self, params: ContextParams) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("context");
        self.send(id, DaemonCommand::Context(params))
    }

    /// Sends a `Semantic` request.
    pub fn semantic(&mut self, params: SemanticParams) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("semantic");
        self.send(id, DaemonCommand::Semantic(params))
    }

    /// Sends a `Diagnostics` request.
    pub fn diagnostics(
        &mut self,
        params: DiagnosticsParams,
    ) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("diagnostics");
        self.send(id, DaemonCommand::Diagnostics(params))
    }

    /// Sends a `Cancel` request targeting `target_request_id`.
    pub fn cancel(
        &mut self,
        target_request_id: impl Into<String>,
    ) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("cancel");
        self.send(
            id,
            DaemonCommand::Cancel {
                request_id: target_request_id.into(),
            },
        )
    }

    /// Sends a `Shutdown` request.
    pub fn shutdown(&mut self) -> Result<ResponseEnvelope, DaemonError> {
        let id = self.next_id("shutdown");
        self.send(id, DaemonCommand::Shutdown)
    }

    fn next_id(&mut self, prefix: &str) -> String {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        format!("{prefix}-{seq}")
    }

    fn read_response(&mut self) -> Result<ResponseEnvelope, DaemonError> {
        let mut buf = Vec::new();
        let deadline = Instant::now() + self.timeout;
        match read_frame_until(
            &mut self.reader,
            &mut buf,
            self.max_frame_bytes,
            Some(deadline),
            |r, remaining| {
                if r.buffer().is_empty() {
                    let _ = r
                        .get_ref()
                        .set_read_timeout(Some(remaining.max(Duration::from_millis(1))));
                }
            },
        )
        .map_err(DaemonError::Ipc)?
        {
            FrameRead::Eof => Err(DaemonError::Protocol(
                "daemon closed connection before responding".to_owned(),
            )),
            FrameRead::TooLarge => Err(DaemonError::FrameTooLarge(self.max_frame_bytes)),
            FrameRead::Line => serde_json::from_slice(&buf)
                .map_err(|err| DaemonError::Protocol(format!("invalid response JSON: {err}"))),
        }
    }
}
