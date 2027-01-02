//! Cookie files. Private directory (0700), private files (0600), atomic replacement.
//! Errors never contain paths or contents.
use super::cookies::invalid;
use crate::auth::{Result, internal};
use axum::body::Bytes;
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use ytmdl_server::apperr::{AppError, Code};

pub(super) const LEGACY_REF: &str = "managed://legacy/default";
const PREFIX: &str = "managed://cookies/";

fn unavailable(message: &'static str) -> AppError {
    AppError::new(Code::StorageUnavailable, message)
}

pub(super) struct Storage {
    dir: PathBuf,
    legacy: Option<PathBuf>,
    // Holds the advisory lock that keeps a second process off this directory.
    handle: File,
}

/// An uploaded file that is not in use yet. Dropping it removes the file.
pub(super) struct Candidate(PathBuf);
impl Candidate {
    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Candidate {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

impl Storage {
    /// `foreign` lists directories and files that belong to the Go worker.
    pub(super) fn open(dir: &Path, legacy: Option<PathBuf>, foreign: &[PathBuf]) -> Result<Self> {
        if !dir.is_absolute() {
            return Err(unavailable("The cookie directory must be absolute."));
        }
        let failed = |_| unavailable("The cookie directory is unavailable.");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(failed)?;
        let dir = dir.canonicalize().map_err(failed)?;
        let shared = |path: &Path| {
            path.canonicalize().is_ok_and(|path| {
                foreign
                    .iter()
                    .any(|f| f.canonicalize().is_ok_and(|f| f == path))
            })
        };
        if shared(&dir) || legacy.as_deref().is_some_and(shared) {
            return Err(unavailable(
                "The cookie storage is still owned by the Go worker.",
            ));
        }
        let handle = File::open(&dir).map_err(failed)?;
        let meta = handle.metadata().map_err(failed)?;
        if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
            return Err(unavailable(
                "The cookie directory must only be accessible to its owner.",
            ));
        }
        handle
            .try_lock()
            .map_err(|_| unavailable("The cookie directory is used by another process."))?;
        // A crash can leave uploaded credentials behind. The lock makes this safe.
        for entry in fs::read_dir(&dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            if name
                .to_str()
                .is_some_and(|n| n.starts_with('.') && n.contains(".candidate."))
            {
                fs::remove_file(entry.path()).map_err(failed)?;
            }
        }
        Ok(Self {
            dir,
            legacy,
            handle,
        })
    }

    fn file(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(invalid("session ID contains invalid characters"));
        }
        Ok(self.dir.join(format!("{id}.cookies.txt")))
    }
    fn managed(&self, reference: &str) -> Result<PathBuf> {
        self.file(
            reference
                .strip_prefix(PREFIX)
                .ok_or_else(|| invalid("unrecognized cookie reference format"))?,
        )
    }

    pub(super) fn legacy(&self) -> Option<&Path> {
        self.legacy
            .as_deref()
            .filter(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0))
    }

    /// The local file behind an opaque reference. Plain paths are never accepted.
    pub(super) fn resolve(&self, reference: &str) -> Result<PathBuf> {
        if reference == LEGACY_REF {
            return self.legacy().map(Path::to_owned).ok_or_else(|| {
                AppError::new(
                    Code::FileNotFound,
                    "legacy cookie file is not configured or unavailable",
                )
            });
        }
        let path = self.managed(reference)?;
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => Ok(path),
            Ok(_) => Err(invalid("cookie reference is not a regular file")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(AppError::new(
                Code::FileNotFound,
                "managed cookie file not found",
            )),
            Err(_) => Err(unavailable("failed to access managed cookie file")),
        }
    }
    pub(super) fn has(&self, reference: &str) -> bool {
        self.resolve(reference)
            .is_ok_and(|path| fs::metadata(path).is_ok_and(|m| m.len() > 0))
    }

    pub(super) async fn save(self: &Arc<Self>, id: &str, data: Bytes) -> Result<Candidate> {
        self.file(id)?;
        let name = format!(".{id}.candidate.{}", uuid::Uuid::new_v4().simple());
        let path = self.dir.join(name);
        tokio::task::spawn_blocking(move || {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map_err(|_| unavailable("failed to create candidate cookie file"))?;
            let candidate = Candidate(path);
            file.write_all(&data)
                .and_then(|()| file.sync_all())
                .map_err(|_| unavailable("failed to write candidate cookie file"))?;
            Ok(candidate)
        })
        .await
        .map_err(|_| internal())?
    }

    /// Atomically puts the candidate in place and returns its opaque reference.
    pub(super) fn promote(&self, id: &str, candidate: &Candidate) -> Result<String> {
        let target = self.file(id)?;
        if fs::symlink_metadata(&target).is_ok_and(|m| !m.is_file()) {
            return Err(invalid("cookie reference is not a regular file"));
        }
        // yt-dlp may have rewritten the candidate while probing it.
        if !fs::symlink_metadata(&candidate.0).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(unavailable("candidate cookie file is no longer usable"));
        }
        fs::set_permissions(&candidate.0, Permissions::from_mode(0o600))
            .and_then(|()| fs::rename(&candidate.0, &target))
            .and_then(|()| self.handle.sync_all())
            .map_err(|_| unavailable("failed to commit cookie file"))?;
        Ok(format!("{PREFIX}{id}"))
    }

    /// The legacy file belongs to the administrator and is never deleted.
    pub(super) fn delete(&self, reference: &str) -> Result<()> {
        if reference == LEGACY_REF {
            return Ok(());
        }
        match fs::remove_file(self.managed(reference)?) {
            Ok(()) => self.handle.sync_all(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
        .map_err(|_| unavailable("failed to delete cookie file"))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    pub(in crate::auth::media) struct Temp(pub PathBuf);
    impl Temp {
        pub(in crate::auth::media) fn new() -> Self {
            let path = std::env::temp_dir().join(format!("media-{}", uuid::Uuid::new_v4()));
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn private_atomic_files() {
        let temp = Temp::new();
        let dir = temp.0.join("cookies");
        let store = Arc::new(Storage::open(&dir, None, &[]).unwrap());
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);

        let first = store.save("one", Bytes::from_static(b"old")).await.unwrap();
        assert_eq!(mode(first.path()), 0o600);
        let reference = store.promote("one", &first).unwrap();
        drop(first);
        assert!(store.has(&reference));
        let rejected = store.save("one", Bytes::from_static(b"bad")).await.unwrap();
        drop(rejected);
        assert_eq!(
            fs::read(store.resolve(&reference).unwrap()).unwrap(),
            b"old"
        );
        let second = store.save("one", Bytes::from_static(b"new")).await.unwrap();
        fs::set_permissions(second.path(), Permissions::from_mode(0o644)).unwrap();
        store.promote("one", &second).unwrap();
        drop(second);
        let path = store.resolve(&reference).unwrap();
        assert_eq!(
            (fs::read(&path).unwrap(), mode(&path)),
            (b"new".to_vec(), 0o600)
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        store.delete(&reference).unwrap();
        store.delete(&reference).unwrap();
        assert!(!store.has(&reference));
    }

    #[tokio::test]
    async fn confinement_ownership_and_recovery() {
        let temp = Temp::new();
        let dir = temp.0.join("cookies");
        let outside = temp.0.join("outside");
        fs::write(&outside, "keep").unwrap();
        let store = Arc::new(Storage::open(&dir, Some(outside.clone()), &[]).unwrap());
        for id in ["", "../outside", "a/b", "a.b", "a\0b", &"x".repeat(129)] {
            assert!(store.save(id, Bytes::from_static(b"x")).await.is_err());
            assert!(store.resolve(&format!("{PREFIX}{id}")).is_err());
        }
        assert!(store.resolve(outside.to_str().unwrap()).is_err());
        symlink(&outside, dir.join("link.cookies.txt")).unwrap();
        let err = store.resolve(&format!("{PREFIX}link")).unwrap_err();
        assert!(!err.to_string().contains("outside"));
        let candidate = store.save("link", Bytes::from_static(b"x")).await.unwrap();
        assert!(store.promote("link", &candidate).is_err());
        store.delete(LEGACY_REF).unwrap();
        assert_eq!(
            fs::read(store.resolve(LEGACY_REF).unwrap()).unwrap(),
            b"keep"
        );

        assert!(Storage::open(&dir, None, &[]).is_err(), "second owner");
        drop(candidate);
        drop(store);
        fs::write(dir.join(".one.candidate.1"), "left over").unwrap();
        drop(Storage::open(&dir, None, &[]).unwrap());
        assert!(!dir.join(".one.candidate.1").exists());
        assert!(Storage::open(&dir, None, std::slice::from_ref(&dir)).is_err());
        assert!(Storage::open(&dir, Some(outside.clone()), &[outside]).is_err());
        assert!(Storage::open(Path::new("relative"), None, &[]).is_err());
        fs::set_permissions(&dir, Permissions::from_mode(0o750)).unwrap();
        assert!(Storage::open(&dir, None, &[]).is_err());
    }
}
