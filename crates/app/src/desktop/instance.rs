//! Only activation is accepted on this socket. No files, commands or URLs.
use std::{
    env,
    fs::{self, File},
    io,
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::UnixDatagram,
    },
    path::{Path, PathBuf},
};

pub struct Instance {
    socket: UnixDatagram,
    path: PathBuf,
    _lock: File,
}

impl Instance {
    pub fn claim(activate: bool) -> io::Result<Option<Self>> {
        let dir = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(io::ErrorKind::NotFound)?;
        Self::bind(&dir, activate)
    }

    fn bind(dir: &Path, activate: bool) -> io::Result<Option<Self>> {
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let path = dir.join("rusty-outlook.sock");
        // Serialize stale socket cleanup with bind, even across simultaneous launches.
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("rusty-outlook.lock"))?;
        let sender = UnixDatagram::unbound()?;
        sender.set_nonblocking(true)?;
        for _ in 0..30 {
            match lock.try_lock() {
                Ok(()) => {
                    if path
                        .symlink_metadata()
                        .is_ok_and(|m| m.file_type().is_socket())
                    {
                        fs::remove_file(&path)?;
                    }
                    let socket = UnixDatagram::bind(&path)?;
                    socket.set_nonblocking(true)?;
                    return Ok(Some(Self {
                        socket,
                        path,
                        _lock: lock,
                    }));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    if !activate || sender.send_to(b"activate", &path).is_ok() {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }

    pub fn activated(&self) -> bool {
        let mut message = [0; 16];
        matches!(self.socket.recv(&mut message), Ok(n) if &message[..n] == b"activate")
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_runtime_directory_is_rejected_before_creating_files() {
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(Instance::bind(dir.path(), true), Err(e) if e.kind() == io::ErrorKind::PermissionDenied)
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    #[test]
    fn a_second_launch_activates_and_a_stale_socket_does_not_block_restart() {
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let claim = || Instance::bind(dir.path(), true).unwrap();
        let primary = claim().unwrap();
        assert!(!primary.activated());
        assert!(Instance::bind(dir.path(), false).unwrap().is_none());
        assert!(!primary.activated());
        assert!(claim().is_none());
        assert!(primary.activated());
        drop(primary);
        drop(UnixDatagram::bind(dir.path().join("rusty-outlook.sock")).unwrap());
        assert!(claim().is_some());
    }
}
