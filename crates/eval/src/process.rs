//! Bounded, shell-free subprocess execution.
use crate::RunFailure;
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) fn absolute_path_entries(path: &OsStr) -> impl Iterator<Item = PathBuf> {
    std::env::split_paths(path).filter(|directory| directory.is_absolute())
}

pub(crate) fn restricted_path(path: &OsStr) -> Result<OsString, RunFailure> {
    std::env::join_paths(absolute_path_entries(path))
        .map_err(|error| RunFailure::Error(format!("invalid executable search path: {error}")))
}

pub(crate) fn executable(path: &OsStr, name: &str) -> Option<PathBuf> {
    absolute_path_entries(path)
        .map(|directory| directory.join(name))
        .find(|candidate| is_executable(candidate))
}

pub(crate) fn is_executable(path: &Path) -> bool {
    path.is_absolute()
        && path.metadata().is_ok_and(|metadata| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            metadata.is_file()
        })
}

/// Resolves an explicitly configured executable and rejects writable targets.
pub(crate) fn trusted_executable(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata().ok()?.permissions().mode() & 0o022 != 0 {
            return None;
        }
    }
    is_executable(&path).then_some(path)
}

#[cfg(unix)]
pub(crate) fn capture(
    command: &mut Command,
    timeout: Duration,
    mut max_bytes: usize,
) -> Result<(ExitStatus, Vec<u8>), RunFailure> {
    let mut bytes = Vec::new();
    let status = capture_unix(command, timeout, &mut max_bytes, &mut bytes, false)?;
    Ok((status, bytes))
}

pub(crate) fn capture_stderr(
    command: &mut Command,
    timeout: Duration,
    remaining: &mut usize,
    log: &mut impl Write,
) -> Result<ExitStatus, RunFailure> {
    #[cfg(unix)]
    {
        capture_unix(command, timeout, remaining, log, true)
    }
    #[cfg(not(unix))]
    {
        let _ = (command, timeout, remaining, log);
        Err(RunFailure::Error("stderr capture requires Unix".into()))
    }
}

#[cfg(unix)]
fn capture_unix(
    command: &mut Command,
    timeout: Duration,
    remaining: &mut usize,
    output: &mut impl Write,
    stderr: bool,
) -> Result<ExitStatus, RunFailure> {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let started = Instant::now();
    // A socket supplies a read deadline even if a descendant keeps the output open.
    let (mut reader, writer) = UnixStream::pair()?;
    let writer = Stdio::from(OwnedFd::from(writer));
    if stderr {
        command.stdout(Stdio::null()).stderr(writer);
    } else {
        command.stdout(writer).stderr(Stdio::null());
    }
    let child = ChildGuard::spawn(command);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = child?;
    read_until(&mut reader, started, timeout, remaining, output, stderr)?;
    child.wait_until(started, timeout)
}

#[cfg(unix)]
fn read_until(
    reader: &mut std::os::unix::net::UnixStream,
    started: Instant,
    timeout: Duration,
    remaining_bytes: &mut usize,
    output: &mut impl Write,
    truncate: bool,
) -> Result<(), RunFailure> {
    let mut buffer = [0; 16 * 1024];
    loop {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(RunFailure::Timeout);
        }
        // macOS rejects the timeout with EINVAL once every writer has closed;
        // a read then returns buffered output and end of file without blocking.
        match reader.set_read_timeout(Some(remaining)) {
            Err(error) if error.kind() != io::ErrorKind::InvalidInput => {
                return Err(error.into());
            }
            _ => {}
        }
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(size) => {
                if size > *remaining_bytes && !truncate {
                    return Err(io::Error::other("subprocess exceeded its output limit").into());
                }
                let kept = size.min(*remaining_bytes);
                output.write_all(&buffer[..kept])?;
                *remaining_bytes -= kept;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(RunFailure::Timeout);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(not(unix))]
pub(crate) fn capture(
    command: &mut Command,
    timeout: Duration,
    max_bytes: usize,
) -> Result<(ExitStatus, Vec<u8>), RunFailure> {
    let start = Instant::now();
    let mut child = ChildGuard::spawn(command.stdout(Stdio::piped()).stderr(Stdio::null()))?;
    let stdout = child
        .process
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing subprocess stdout"))?;
    use std::sync::mpsc::{self, RecvTimeoutError};
    let (sender, receiver) = mpsc::sync_channel(1);
    let reader = thread::Builder::new().spawn(move || {
        let _ = sender.send(read_bounded(stdout, max_bytes));
    })?;
    let output = receiver
        .recv_timeout(timeout.saturating_sub(start.elapsed()))
        .map_err(|error| match error {
            RecvTimeoutError::Timeout => RunFailure::Timeout,
            RecvTimeoutError::Disconnected => RunFailure::Crash("subprocess reader stopped".into()),
        })
        .and_then(|result| result.map_err(RunFailure::from));
    let bytes = output?;
    reader
        .join()
        .map_err(|_| RunFailure::Crash("subprocess reader panicked".into()))?;
    let status = child.wait_until(start, timeout)?;
    Ok((status, bytes))
}

#[cfg(not(unix))]
fn read_bounded(stdout: impl Read, max_bytes: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let size = stdout
        .take(max_bytes.saturating_add(1) as u64)
        .read_to_end(&mut bytes)?;
    if size > max_bytes {
        return Err(io::Error::other("subprocess exceeded its output limit"));
    }
    Ok(bytes)
}

struct ChildGuard {
    process: Child,
    finished: bool,
    #[cfg(unix)]
    kill_program: &'static str,
}

/// Linux fails `execve` with ETXTBSY while another thread's forked child still holds a
/// write handle to a just-written executable; the handle closes at that child's exec, so
/// retry a few times with a short backoff (at most ~0.6 s).
fn spawn_unless_busy(command: &mut Command) -> io::Result<std::process::Child> {
    let mut attempts = 0;
    loop {
        match command.spawn() {
            Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy && attempts < 5 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(10 << attempts));
            }
            result => return result,
        }
    }
}

impl ChildGuard {
    fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        let kill_program = {
            use std::os::unix::process::CommandExt;
            let kill = ["/bin/kill", "/usr/bin/kill"]
                .into_iter()
                .find(|program| is_executable(Path::new(program)))
                .ok_or_else(|| {
                    io::Error::other("process-group termination utility is unavailable")
                })?;
            command.process_group(0);
            kill
        };
        let process = spawn_unless_busy(command.stdin(Stdio::null()))?;
        Ok(Self {
            process,
            finished: false,
            #[cfg(unix)]
            kill_program,
        })
    }

    fn wait_until(&mut self, start: Instant, timeout: Duration) -> Result<ExitStatus, RunFailure> {
        loop {
            let left = timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err(RunFailure::Timeout);
            }
            if let Some(status) = self.process.try_wait()? {
                self.finished = true;
                return Ok(status);
            }
            thread::sleep(left.min(Duration::from_millis(2)));
        }
    }

    fn terminate(&mut self) {
        if self.finished {
            return;
        }
        #[cfg(unix)]
        {
            let group = format!("-{}", self.process.id());
            let _ = Command::new(self.kill_program)
                .args(["-KILL", "--", &group])
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
        self.finished = true;
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_subprocess_that_does_not_finish_hits_its_deadline() {
        let result = capture(
            Command::new("/bin/sleep").arg("60"),
            Duration::from_millis(20),
            1024,
        );
        assert!(matches!(result, Err(RunFailure::Timeout)));
    }

    #[test]
    fn output_is_read_after_the_writer_has_already_closed() {
        let (mut reader, writer) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        (&writer).write_all(b"done").expect("write output");
        drop(writer);
        let mut remaining = 1024;
        let mut output = Vec::new();
        let started = Instant::now();
        read_until(
            &mut reader,
            started,
            Duration::from_secs(5),
            &mut remaining,
            &mut output,
            false,
        )
        .expect("read buffered output");
        assert_eq!(output, b"done");
    }
}
