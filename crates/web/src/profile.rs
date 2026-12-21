use std::{
    env,
    fs::{self, DirBuilder, File},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

use crate::{Error, Result};

/// The directory lock is held until the child exits, including during cleanup.
/// Refuse to adopt an arbitrary existing Chromium profile.
pub(super) struct Profile {
    lock: File,
    directory: File,
    pub path: PathBuf,
}

const MARKER: &str = ".rusty-outlook-profile-v1";

impl Profile {
    pub fn open() -> Result<Self> {
        let base = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".local/share"))
            })
            .ok_or(Error::Profile)?;
        Self::at(&base.join("rusty-outlook"))
    }

    pub(super) fn at(root: &Path) -> Result<Self> {
        private_dir(root)?;
        let lock = File::open(root).map_err(|_| Error::Profile)?;
        lock.try_lock().map_err(|_| Error::Profile)?;
        let path = root.join("chromium");
        let new = match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(_) => return Err(Error::Profile),
        };
        private_dir(&path)?;
        let marker = path.join(MARKER);
        if new {
            File::create_new(marker).map_err(|_| Error::Profile)?;
        } else if !marker.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(Error::Profile);
        }
        let directory = File::open(&path).map_err(|_| Error::Profile)?;
        Ok(Self {
            lock,
            directory,
            path,
        })
    }

    fn check_ownership(&self) -> Result<()> {
        // A moved profile under a different parent would no longer be
        // protected by our directory lock, even if its own inode matched.
        let root = self.path.parent().ok_or(Error::Profile)?;
        for (path, handle) in [(root, &self.lock), (self.path.as_path(), &self.directory)] {
            let meta = checked_dir(path)?;
            let original = handle.metadata().map_err(|_| Error::Profile)?;
            if (meta.dev(), meta.ino()) != (original.dev(), original.ino()) {
                return Err(Error::Profile);
            }
        }
        if !self
            .path
            .join(MARKER)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
        {
            return Err(Error::Profile);
        }
        Ok(())
    }

    pub fn ensure_idle(&self) -> Result<()> {
        self.check_ownership()?;
        // Chromium uses a symlink here. exists() would follow its non-file target.
        match self.path.join("SingletonLock").symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(Error::Profile),
        }
        Ok(())
    }

    pub fn remove(self) -> Result<()> {
        self.ensure_idle()?;
        fs::remove_dir_all(&self.path).map_err(|_| Error::Profile)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // A concurrent fork can briefly retain a duplicate until exec.
        // Release our directory lock explicitly after the owned child exits.
        let _ = self.lock.unlock();
    }
}

fn private_dir(path: &Path) -> Result<()> {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .map_err(|_| Error::Profile)?;
    checked_dir(path).map(drop)
}

fn checked_dir(path: &Path) -> Result<fs::Metadata> {
    let meta = path.symlink_metadata().map_err(|_| Error::Profile)?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.permissions().mode() & 0o077 != 0
    {
        return Err(Error::Profile);
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn exclusive_profile_survives_shutdown_and_only_sign_out_removes_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("rusty-outlook");
        let first = Profile::at(&root).unwrap();
        let marker = first.path.join("synthetic");
        fs::write(&marker, "test").unwrap();
        assert!(Profile::at(&root).is_err());
        let duplicate = first.lock.try_clone().unwrap();
        drop(first);
        let resumed = Profile::at(&root).unwrap();
        drop(duplicate);
        assert!(marker.exists());
        let lock = resumed.path.join("SingletonLock");
        symlink("host-123", &lock).unwrap();
        assert!(resumed.ensure_idle().is_err());
        assert!(resumed.remove().is_err());
        fs::remove_file(lock).unwrap();
        Profile::at(&root).unwrap().remove().unwrap();
        assert!(!marker.exists());
    }

    #[test]
    fn replacement_lock_root_or_changed_permissions_prevent_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("app");
        let profile = Profile::at(&root).unwrap();
        fs::set_permissions(&profile.path, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(profile.ensure_idle().is_err());
        fs::set_permissions(&profile.path, fs::Permissions::from_mode(0o700)).unwrap();
        let old = temp.path().join("previous");
        fs::rename(&root, &old).unwrap();
        private_dir(&root).unwrap();
        fs::rename(old.join("chromium"), &profile.path).unwrap();
        assert!(profile.remove().is_err());
        assert!(root.join("chromium").join(MARKER).is_file());
    }

    #[test]
    fn never_adopt_or_delete_foreign_or_linked_directories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("rusty-outlook");
        let other = temp.path().join("personal");
        let path = root.join("chromium");
        private_dir(&other).unwrap();
        private_dir(&path).unwrap();
        assert!(Profile::at(&root).is_err());
        fs::remove_dir(&path).unwrap();
        symlink(&other, &path).unwrap();
        assert!(Profile::at(&root).is_err());
        assert!(other.is_dir());
    }
}

#[test]
fn sign_out_refuses_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let profile = Profile::at(&temp.path().join("app")).unwrap();
    let path = profile.path.clone();
    fs::rename(&path, temp.path().join("old")).unwrap();
    private_dir(&path).unwrap();
    File::create_new(path.join(MARKER)).unwrap();
    assert!(profile.remove().is_err());
    assert!(path.exists());
}
