use super::Stream;
use crate::{DaemonError, auth::ensure_secure_parent};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
};

pub(super) struct LoopbackEndpoint {
    listener: TcpListener,
    addr_file: PathBuf,
}

impl LoopbackEndpoint {
    pub(super) fn path(&self) -> &Path {
        &self.addr_file
    }

    pub(super) fn try_accept(&self) -> io::Result<Option<Stream>> {
        match self.listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                Ok(Some(Stream::Tcp(stream)))
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub(super) fn cleanup(&self) {
        if let Ok(meta) = fs::symlink_metadata(&self.addr_file)
            && !meta.file_type().is_symlink()
            && meta.is_file()
        {
            let _ = fs::remove_file(&self.addr_file);
        }
    }
}

pub(super) fn bind(addr_file: &Path) -> Result<LoopbackEndpoint, DaemonError> {
    let parent = addr_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| DaemonError::Config(format!("socket path {addr_file:?} has no parent")))?;
    ensure_secure_parent(parent)?;
    match fs::symlink_metadata(addr_file) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(DaemonError::unsafe_path(
                    addr_file,
                    "address file path must not be a symlink",
                ));
            }
            if !meta.is_file() {
                return Err(DaemonError::unsafe_path(
                    addr_file,
                    "address file path must be a regular file",
                ));
            }
            fs::remove_file(addr_file).map_err(|source| DaemonError::io(addr_file, source))?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(DaemonError::io(addr_file, err)),
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(DaemonError::Ipc)?;
    let addr = listener.local_addr().map_err(DaemonError::Ipc)?;
    listener.set_nonblocking(true).map_err(DaemonError::Ipc)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(addr_file)
        .map_err(|source| DaemonError::io(addr_file, source))?;
    file.write_all(addr.to_string().as_bytes())
        .and_then(|()| file.flush())
        .map_err(|source| DaemonError::io(addr_file, source))?;
    Ok(LoopbackEndpoint {
        listener,
        addr_file: addr_file.to_path_buf(),
    })
}

pub(super) fn connect(addr_file: &Path) -> Result<Stream, DaemonError> {
    if let Some(parent) = addr_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        let parent_meta =
            fs::symlink_metadata(parent).map_err(|source| DaemonError::io(parent, source))?;
        if parent_meta.file_type().is_symlink() {
            return Err(DaemonError::unsafe_path(
                parent,
                "address file parent directory must not be a symlink",
            ));
        }
    }
    let meta =
        fs::symlink_metadata(addr_file).map_err(|source| DaemonError::io(addr_file, source))?;
    if meta.file_type().is_symlink() {
        return Err(DaemonError::unsafe_path(
            addr_file,
            "address file path must not be a symlink",
        ));
    }
    if !meta.is_file() {
        return Err(DaemonError::unsafe_path(
            addr_file,
            "address file path must be a regular file",
        ));
    }
    let raw = fs::read_to_string(addr_file).map_err(|source| DaemonError::io(addr_file, source))?;
    let addr: SocketAddr = raw
        .trim()
        .parse()
        .map_err(|err| DaemonError::Protocol(format!("invalid loopback address: {err}")))?;
    if !addr.ip().is_loopback() {
        return Err(DaemonError::unsafe_path(
            addr_file,
            "refusing non-loopback daemon address",
        ));
    }
    let stream = TcpStream::connect(addr).map_err(DaemonError::Ipc)?;
    Ok(Stream::Tcp(stream))
}
