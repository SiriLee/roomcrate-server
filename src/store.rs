use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use fs2::FileExt;
use thiserror::Error;
use tokio::fs::File as TokioFile;

const MARKER_NAME: &str = ".roomcrate";
const MARKER_VALUE: &str = "roomcrate-data-v1\n";
const LOCK_NAME: &str = ".roomcrate.lock";

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("data directory {path} is not safe: {reason}")]
    Unsafe { path: PathBuf, reason: String },
    #[error("another roomcrate instance is already using {0}")]
    Locked(PathBuf),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },
}

fn io_error(context: impl Into<String>) -> impl FnOnce(io::Error) -> StoreError {
    move |source| StoreError::Io {
        context: context.into(),
        source,
    }
}

#[derive(Debug)]
pub struct DataStore {
    root: PathBuf,
    _lock: File,
}

pub fn is_storage_full(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::StorageFull || error.raw_os_error() == Some(28)
}

impl DataStore {
    /// Prepare a dedicated data directory for a single server instance.
    ///
    /// The marker protects against wiping a misconfigured directory, and the
    /// lock prevents two processes from sharing the same data directory.
    pub fn prepare(data_dir: &Path) -> Result<Self, StoreError> {
        let existed = data_dir.exists();
        if !existed {
            fs::create_dir_all(data_dir).map_err(io_error(format!(
                "create data directory {}",
                data_dir.display()
            )))?;
            fs::set_permissions(data_dir, fs::Permissions::from_mode(0o700))
                .map_err(io_error("set data directory permissions"))?;
        }
        let metadata = fs::metadata(data_dir).map_err(io_error(format!(
            "stat data directory {}",
            data_dir.display()
        )))?;
        if !metadata.is_dir() {
            return Err(StoreError::Unsafe {
                path: data_dir.to_owned(),
                reason: "not a directory".to_owned(),
            });
        }
        if metadata.permissions().mode() & 0o022 != 0 {
            return Err(StoreError::Unsafe {
                path: data_dir.to_owned(),
                reason: "directory is writable by group or others".to_owned(),
            });
        }

        let lock_path = data_dir.join(LOCK_NAME);
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&lock_path)
            .map_err(|error| {
                if error.raw_os_error() == Some(libc::ELOOP) {
                    StoreError::Unsafe {
                        path: lock_path.clone(),
                        reason: "lock file is a symlink".to_owned(),
                    }
                } else {
                    io_error("open data directory lock")(error)
                }
            })?;
        if !lock_file
            .metadata()
            .map_err(io_error("stat data directory lock"))?
            .is_file()
        {
            return Err(StoreError::Unsafe {
                path: lock_path,
                reason: "lock entry is not a regular file".to_owned(),
            });
        }
        lock_file.try_lock_exclusive().map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                StoreError::Locked(data_dir.to_owned())
            } else {
                io_error("lock data directory")(error)
            }
        })?;
        let _ = lock_file.set_permissions(fs::Permissions::from_mode(0o600));

        let marker_path = data_dir.join(MARKER_NAME);
        match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&marker_path)
        {
            Ok(mut marker_file) => {
                if !marker_file
                    .metadata()
                    .map_err(io_error("stat data directory marker"))?
                    .is_file()
                {
                    return Err(StoreError::Unsafe {
                        path: marker_path,
                        reason: "marker is not a regular file".to_owned(),
                    });
                }
                let mut marker = String::new();
                marker_file
                    .read_to_string(&mut marker)
                    .map_err(io_error("read data directory marker"))?;
                if marker != MARKER_VALUE {
                    return Err(StoreError::Unsafe {
                        path: marker_path,
                        reason: "marker has an unsupported format or version".to_owned(),
                    });
                }
            }
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                return Err(StoreError::Unsafe {
                    path: marker_path,
                    reason: "marker is a symlink".to_owned(),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let has_other_entries = fs::read_dir(data_dir)
                    .map_err(io_error("read data directory"))?
                    .filter_map(Result::ok)
                    .any(|entry| entry.file_name() != LOCK_NAME);
                if has_other_entries {
                    drop(lock_file);
                    let _ = fs::remove_file(&lock_path);
                    return Err(StoreError::Unsafe {
                        path: data_dir.to_owned(),
                        reason: "directory is not empty and has no roomcrate marker".to_owned(),
                    });
                }
                let mut marker_file = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(&marker_path)
                    .map_err(io_error("write data directory marker"))?;
                marker_file
                    .write_all(MARKER_VALUE.as_bytes())
                    .map_err(io_error("write data directory marker"))?;
            }
            Err(error) => return Err(io_error("stat data directory marker")(error)),
        }

        for managed in ["rooms", "tmp"] {
            let path = data_dir.join(managed);
            match fs::symlink_metadata(&path) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(StoreError::Unsafe {
                            path,
                            reason: "managed directory is a symlink".to_owned(),
                        });
                    }
                    if !metadata.is_dir() {
                        return Err(StoreError::Unsafe {
                            path,
                            reason: "managed entry is not a directory".to_owned(),
                        });
                    }
                    fs::remove_dir_all(&path).map_err(io_error(format!(
                        "clean managed directory {}",
                        path.display()
                    )))?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(io_error(format!(
                        "stat managed directory {}",
                        path.display()
                    ))(error));
                }
            }
            fs::create_dir(&path).map_err(io_error(format!(
                "create managed directory {}",
                path.display()
            )))?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
                .map_err(io_error("set managed directory permissions"))?;
        }

        let root = fs::canonicalize(data_dir).map_err(io_error(format!(
            "canonicalize data directory {}",
            data_dir.display()
        )))?;
        Ok(Self {
            root,
            _lock: lock_file,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn rooms_dir(&self) -> PathBuf {
        self.root.join("rooms")
    }

    pub fn tmp_dir(&self) -> PathBuf {
        self.root.join("tmp")
    }

    pub fn room_dir(&self, room_id: &str) -> PathBuf {
        self.rooms_dir().join(room_id)
    }

    pub fn final_path(&self, room_id: &str, entry_id: &str) -> PathBuf {
        self.room_dir(room_id).join(entry_id)
    }

    pub fn temp_path(&self, upload_id: &str) -> PathBuf {
        self.tmp_dir().join(format!("{upload_id}.part"))
    }

    pub fn create_room_dir(&self, room_id: &str) -> io::Result<()> {
        let path = self.room_dir(room_id);
        fs::create_dir(&path)?;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
        Ok(())
    }

    pub async fn remove_room_dir(&self, room_id: &str) -> io::Result<()> {
        match tokio::fs::remove_dir_all(self.room_dir(room_id)).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub async fn create_temp_file(&self, upload_id: &str) -> io::Result<(TokioFile, PathBuf)> {
        let path = self.temp_path(upload_id);
        let file = tokio::fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .await?;
        let _ = tokio::fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).await;
        Ok((file, path))
    }

    pub async fn commit_temp(&self, temp_path: &Path, final_path: &Path) -> io::Result<()> {
        tokio::fs::rename(temp_path, final_path).await
    }

    /// Remove managed directory contents during graceful shutdown.
    pub fn clear_managed_dirs(&self) -> io::Result<()> {
        for path in [self.rooms_dir(), self.tmp_dir()] {
            match fs::remove_dir_all(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::create_dir(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    fn temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn prepare_creates_marker_and_managed_dirs() {
        let dir = temp_dir();
        let store = DataStore::prepare(dir.path()).expect("prepare");
        assert_eq!(
            fs::read_to_string(dir.path().join(MARKER_NAME)).expect("marker"),
            MARKER_VALUE
        );
        assert!(store.rooms_dir().is_dir());
        assert!(store.tmp_dir().is_dir());
    }

    #[test]
    fn prepare_rejects_nonempty_directory_without_marker() {
        let dir = temp_dir();
        fs::write(dir.path().join("important.txt"), "keep").expect("write");
        let error = DataStore::prepare(dir.path()).expect_err("must fail");
        assert!(error.to_string().contains("not safe"));
        assert!(dir.path().join("important.txt").exists());
        assert!(!dir.path().join(LOCK_NAME).exists());
        assert!(DataStore::prepare(dir.path()).is_err());
    }

    #[test]
    fn prepare_clears_only_managed_dirs_when_marker_exists() {
        let dir = temp_dir();
        let store = DataStore::prepare(dir.path()).expect("prepare");
        fs::write(store.rooms_dir().join("stale"), "x").expect("write stale");
        fs::write(store.tmp_dir().join("stale.part"), "x").expect("write temp");
        fs::write(dir.path().join("keep.txt"), "keep").expect("write keep");
        drop(store);

        let store = DataStore::prepare(dir.path()).expect("re-prepare");
        assert!(!store.rooms_dir().join("stale").exists());
        assert!(!store.tmp_dir().join("stale.part").exists());
        assert!(dir.path().join("keep.txt").exists());
    }

    #[test]
    fn second_instance_is_locked_out() {
        let dir = temp_dir();
        let first = DataStore::prepare(dir.path()).expect("first");
        let error = DataStore::prepare(dir.path()).expect_err("second must fail");
        assert!(matches!(error, StoreError::Locked(_)));
        drop(first);
        DataStore::prepare(dir.path()).expect("lock released on drop");
    }

    #[test]
    fn marker_with_wrong_version_is_rejected() {
        let dir = temp_dir();
        fs::write(dir.path().join(MARKER_NAME), "other\n").expect("marker");
        let error = DataStore::prepare(dir.path()).expect_err("must fail");
        assert!(error.to_string().contains("unsupported"));
    }

    #[test]
    fn prepare_rejects_group_or_world_writable_directory() {
        let dir = temp_dir();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o777)).expect("chmod");
        let error = DataStore::prepare(dir.path()).expect_err("must fail");
        assert!(error.to_string().contains("writable"));
    }

    #[test]
    fn prepare_rejects_symlinked_lock_without_touching_target() {
        let dir = temp_dir();
        let other = temp_dir();
        let target = other.path().join("target");
        fs::write(&target, "x").expect("write");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).expect("chmod");
        std::os::unix::fs::symlink(&target, dir.path().join(LOCK_NAME)).expect("symlink");
        let error = DataStore::prepare(dir.path()).expect_err("must fail");
        assert!(error.to_string().contains("symlink"));
        let mode = fs::metadata(&target).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
    }

    #[test]
    fn prepare_rejects_symlinked_marker() {
        let dir = temp_dir();
        let marker_dir = temp_dir();
        let marker = marker_dir.path().join("marker");
        fs::write(&marker, MARKER_VALUE).expect("write");
        std::os::unix::fs::symlink(&marker, dir.path().join(MARKER_NAME)).expect("symlink");
        fs::create_dir(dir.path().join("rooms")).expect("rooms");
        fs::write(dir.path().join("rooms/keep"), "keep").expect("keep");
        let error = DataStore::prepare(dir.path()).expect_err("must fail");
        assert!(error.to_string().contains("symlink"));
        assert!(dir.path().join("rooms/keep").exists());
    }

    #[test]
    fn symlinked_managed_directory_is_rejected() {
        let dir = temp_dir();
        let target = temp_dir();
        fs::write(dir.path().join(MARKER_NAME), MARKER_VALUE).expect("marker");
        std::os::unix::fs::symlink(target.path(), dir.path().join("rooms")).expect("symlink");
        let error = DataStore::prepare(dir.path()).expect_err("must fail");
        assert!(error.to_string().contains("symlink"));
    }

    #[tokio::test]
    async fn temp_file_can_be_committed_atomically() {
        let dir = temp_dir();
        let store = DataStore::prepare(dir.path()).expect("prepare");
        store.create_room_dir("r_test").expect("room dir");
        let (mut file, temp) = store.create_temp_file("u_test").await.expect("temp");
        file.write_all(b"hello").await.expect("write");
        file.shutdown().await.expect("shutdown");
        drop(file);
        let final_path = store.final_path("r_test", "e_test");
        store.commit_temp(&temp, &final_path).await.expect("rename");
        assert!(!temp.exists());
        assert_eq!(fs::read(&final_path).expect("read"), b"hello");
    }
}
