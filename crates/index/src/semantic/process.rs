use std::{
    io,
    path::Path,
    process::{Command, ExitStatus},
    sync::atomic::AtomicBool,
    time::Instant,
};

pub(super) struct Run {
    pub status: Outcome,
    pub stdout: String,
    pub stderr: String,
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(super) enum Outcome {
    Exited(ExitStatus),
    Timeout,
    Oversized,
}

#[cfg(unix)]
pub(super) fn run(
    command: &mut Command,
    deadline: Instant,
    output: &Path,
    cancel: Option<&AtomicBool>,
) -> io::Result<Run> {
    use rustix::process::{Pid, Signal, kill_process_group};
    use std::{os::unix::process::CommandExt, process::Stdio};

    check_cancel(cancel)?;
    if Instant::now() >= deadline {
        return Ok(Run {
            status: Outcome::Timeout,
            stdout: String::new(),
            stderr: String::new(),
        });
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let result = monitor(&mut child, deadline, output, cancel);
    if let Some(group) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(group, Signal::KILL);
    }
    child.kill().ok();
    child.wait()?;
    result
}

#[cfg(not(unix))]
pub(super) fn run(
    _: &mut Command,
    _: Instant,
    _: &Path,
    _: Option<&AtomicBool>,
) -> io::Result<Run> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "semantic subprocess isolation requires Unix",
    ))
}

#[cfg(unix)]
fn monitor(
    child: &mut std::process::Child,
    deadline: Instant,
    output: &Path,
    cancel: Option<&AtomicBool>,
) -> io::Result<Run> {
    let mut stdout = Pipe::new(child.stdout.take())?;
    let mut stderr = Pipe::new(child.stderr.take())?;
    let status = loop {
        check_cancel(cancel)?;
        stdout.drain()?;
        stderr.drain()?;
        if std::fs::symlink_metadata(output).is_ok_and(|meta| {
            !meta.is_file() || meta.len() > crate::scip_ingest::MAX_SCIP_BYTES as u64
        }) {
            break Outcome::Oversized;
        }
        if let Some(status) = child.try_wait()? {
            stdout.drain()?;
            stderr.drain()?;
            break Outcome::Exited(status);
        }
        if Instant::now() >= deadline {
            break Outcome::Timeout;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    Ok(Run {
        status,
        stdout: stdout.text(),
        stderr: stderr.text(),
    })
}

#[cfg(unix)]
fn check_cancel(cancel: Option<&AtomicBool>) -> io::Result<()> {
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

#[cfg(unix)]
struct Pipe<T> {
    reader: T,
    tail: std::collections::VecDeque<u8>,
    partial_line: bool,
}

#[cfg(unix)]
impl<T: io::Read + std::os::fd::AsFd> Pipe<T> {
    fn new(reader: Option<T>) -> io::Result<Self> {
        use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
        let reader = reader.ok_or_else(|| io::Error::other("missing subprocess pipe"))?;
        fcntl_setfl(&reader, fcntl_getfl(&reader)? | OFlags::NONBLOCK)?;
        Ok(Self {
            reader,
            tail: Default::default(),
            partial_line: false,
        })
    }

    fn drain(&mut self) -> io::Result<()> {
        const TAIL_BYTES: usize = 4096;
        let mut buffer = [0; TAIL_BYTES];
        // Yield to the watchdog even if a child keeps the pipe full.
        for _ in 0..16 {
            match self.reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let excess = (self.tail.len() + count).saturating_sub(TAIL_BYTES);
                    if excess > 0 {
                        self.partial_line = self.tail[excess - 1] != b'\n';
                        self.tail.drain(..excess);
                    }
                    self.tail.extend(&buffer[..count]);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn text(mut self) -> String {
        let bytes = self.tail.make_contiguous();
        let bytes = if self.partial_line {
            bytes
                .splitn(2, |byte| *byte == b'\n')
                .nth(1)
                .unwrap_or_default()
        } else {
            bytes
        };
        String::from_utf8_lossy(bytes).into_owned()
    }
}

const SECRET_KEYS: &[&str] = &[
    "token",
    "password",
    "passwd",
    "secret",
    "authorization",
    "auth",
    "credential",
    "credentials",
    "key",
    "cookie",
    "session",
];
const TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "akia",
    "asia",
    "sk-",
    "npm_",
    "aiza",
    "pypi-",
];

/// Drops whole lines that look like they carry credentials: secret-named keys, bearer
/// values, URL userinfo, or well-known token prefixes.
pub(super) fn redact(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| {
            if looks_secret(line) {
                if line.ends_with('\n') {
                    "[redacted]\n"
                } else {
                    "[redacted]"
                }
            } else {
                line
            }
        })
        .collect()
}

fn looks_secret(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let secret_key = lower.split_inclusive([':', '=']).any(|part| {
        part.strip_suffix([':', '='])
            .map(str::trim_end)
            .is_some_and(|key| SECRET_KEYS.iter().any(|suffix| key.ends_with(suffix)))
    });
    let url_userinfo = lower.split("://").skip(1).any(|rest| {
        let authority = rest.split(['/', ' ', '\t', '"', '\'']).next().unwrap_or("");
        authority.contains('@')
    });
    let token = lower
        .split(|character: char| !(character.is_ascii_alphanumeric() || "_-".contains(character)))
        .any(|word| {
            TOKEN_PREFIXES
                .iter()
                .any(|prefix| word.starts_with(prefix) && word.len() >= prefix.len() + 8)
        });
    secret_key || url_userinfo || token || lower.contains("bearer ")
}

#[cfg(test)]
mod redaction_tests {
    use super::redact;

    #[test]
    fn credential_shaped_lines_are_dropped_and_ordinary_lines_kept() {
        let text = "error: cannot resolve crate foo\n\
            NPM_TOKEN=abc123\n\
            api_key: xyz\n\
            fetching https://user:pass@example.com/repo.git\n\
            Authorization: Bearer abcdef\n\
            using ghp_0123456789abcdef from env\n\
            warning: unused import\n";
        assert_eq!(
            redact(text),
            "error: cannot resolve crate foo\n[redacted]\n[redacted]\n[redacted]\n[redacted]\n[redacted]\nwarning: unused import\n"
        );
        assert_eq!(
            redact("see https://example.com/docs"),
            "see https://example.com/docs"
        );
    }
}
