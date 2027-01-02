//! Confined library writes. Nothing here follows a symlink or replaces a file
//! the caller has not proven to belong to the recording.
use super::{MAX_AUDIO, Result, unsafe_path};
use cap_std::fs::{Dir, DirBuilder, File, OpenOptions};
use sha2::{Digest, Sha256};
use std::{
    io::{self, ErrorKind, Read, Seek, Write},
    path::{Component, Path},
};
use ytmdl_server::apperr::{AppError, Code};

/// Shared with Go. Library scans skip this directory.
const WORK: &str = ".ytmdl-finalize";
const MAX_LYRICS: u64 = 256 << 10;
pub(super) const LYRICS: [&str; 2] = ["lrc", "txt"];

pub(super) fn failed(e: io::Error) -> AppError {
    match e.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            AppError::new(Code::StorageLowSpace, "Zu wenig Speicherplatz.")
        }
        ErrorKind::ReadOnlyFilesystem => {
            AppError::new(Code::StorageReadOnly, "Speicher ist schreibgeschützt.")
        }
        _ => AppError::new(Code::Internal, "Dateioperation fehlgeschlagen."),
    }
    .with_cause(e)
}

#[cfg(unix)]
fn child(dir: &Dir, name: &str) -> io::Result<Dir> {
    use rustix::fs::{Mode, OFlags, openat};
    let fd = openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(Dir::from_std_file(fd.into()))
}
#[cfg(not(unix))]
fn child(_: &Dir, _: &str) -> io::Result<Dir> {
    Err(ErrorKind::Unsupported.into())
}
fn make(dir: &Dir, name: &str) -> io::Result<Dir> {
    let mut options = DirBuilder::new();
    #[cfg(unix)]
    {
        use cap_std::fs::DirBuilderExt;
        options.mode(0o755);
    }
    match dir.create_dir_with(name, &options) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    child(dir, name)
}
/// Split a library path into its opened folder and file name. None when a
/// folder is missing and may not be created.
pub(super) fn locate(root: &Dir, path: &str, create: bool) -> Result<Option<(Dir, String)>> {
    let names: Option<Vec<_>> = Path::new(path)
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str().filter(|n| !n.starts_with(".ytmdl-")),
            _ => None,
        })
        .collect();
    let names = names.ok_or_else(unsafe_path)?;
    let (name, folders) = names.split_last().ok_or_else(unsafe_path)?;
    let mut dir = root.try_clone().map_err(failed)?;
    for folder in folders {
        let next = if create {
            make(&dir, folder)
        } else {
            child(&dir, folder)
        };
        dir = match next {
            Ok(dir) => dir,
            Err(e) if e.kind() == ErrorKind::NotFound && !create => return Ok(None),
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
                return Err(unsafe_path());
            }
            Err(e) => return Err(failed(e)),
        };
    }
    Ok(Some((dir, (*name).to_owned())))
}
pub(super) fn open(dir: &Dir, name: &str) -> io::Result<std::fs::File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &options)?.into_std();
    if !file.metadata()?.is_file() {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(file)
}
fn create(dir: &Dir, name: &str) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    dir.open_with(name, &options)
}
pub(super) fn exists(root: &Dir, path: &str) -> bool {
    locate(root, path, false).is_ok_and(|found| {
        found.is_some_and(|(dir, name)| dir.symlink_metadata(name).is_ok_and(|m| m.is_file()))
    })
}
pub(super) fn digest(mut input: impl Read) -> io::Result<(String, u64)> {
    let mut hash = Sha256::new();
    let size = io::copy(&mut input, &mut hash)?;
    Ok((hex::encode(hash.finalize()), size))
}

/// A private file, removed unless it has been renamed away.
pub(super) struct Temp {
    pub dir: Dir,
    pub name: String,
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = self.dir.remove_file(&self.name);
    }
}
fn temp(dir: Dir, ext: &str) -> Temp {
    let name = format!(".ytmdl-{}{ext}", uuid::Uuid::new_v4().simple());
    Temp { dir, name }
}
pub(super) fn copy(from: &Dir, name: &str, to: Dir, ext: &str) -> Result<Temp> {
    let input = open(from, name).map_err(|e| match e.kind() {
        ErrorKind::NotFound => AppError::new(Code::FileNotFound, "Quelldatei fehlt."),
        _ => failed(e),
    })?;
    let size = input.metadata().map_err(failed)?.len();
    if size == 0 || size > MAX_AUDIO {
        return Err(AppError::new(Code::InvalidAudio, "Ungültige Audiodatei."));
    }
    let temp = temp(to, ext);
    let mut output = create(&temp.dir, &temp.name).map_err(failed)?;
    if io::copy(&mut input.take(size + 1), &mut output).map_err(failed)? != size {
        return Err(AppError::new(Code::Conflict, "Quelldatei wurde geändert."));
    }
    output.sync_all().map_err(failed)?;
    Ok(temp)
}
/// Copy staged audio onto the library filesystem and verify what arrived.
pub(super) fn import(root: &Dir, from: &Dir, name: &str, sha: &str, size: u64) -> Result<Temp> {
    let temp = copy(from, name, make(root, WORK).map_err(failed)?, ".tmp")?;
    let actual = open(&temp.dir, &temp.name)
        .and_then(digest)
        .map_err(failed)?;
    if actual != (sha.to_owned(), size) {
        return Err(AppError::new(
            Code::MediaVerifyFailed,
            "Prüfsumme der Audiodatei stimmt nicht.",
        ));
    }
    Ok(temp)
}

fn copy_new(from: &Dir, name: &str, to: &Dir, target: &str) -> io::Result<()> {
    let mut input = from.open(name)?;
    let mut output = create(to, target)?;
    let result = io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
    if result.is_err() {
        let _ = to.remove_file(target);
    }
    result
}
/// Move without ever replacing. Network mounts may lack either primitive.
fn rename_new(from: &Dir, name: &str, to: &Dir, target: &str) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::{fs::RenameFlags, io::Errno};
        match rustix::fs::renameat_with(from, name, to, target, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            Err(e)
                if [Errno::NOSYS, Errno::INVAL, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }
    match from.hard_link(name, to, target) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(e),
        Err(_) => copy_new(from, name, to, target)?,
        Ok(()) => {}
    }
    let _ = from.remove_file(name);
    Ok(())
}

pub(super) enum Found {
    Absent,
    /// Byte for byte the staged audio, as after an interrupted attempt.
    Same,
    Other,
    /// A directory, symlink or device. Never replaced.
    Blocked,
}
pub(super) fn inspect(root: &Dir, path: &str, sha: &str, size: u64) -> Result<Found> {
    let Some((dir, name)) = locate(root, path, false)? else {
        return Ok(Found::Absent);
    };
    match dir.symlink_metadata(&name) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Found::Absent),
        Err(e) => Err(failed(e)),
        Ok(m) if !m.is_file() => Ok(Found::Blocked),
        Ok(m) if m.len() != size => Ok(Found::Other),
        Ok(_) => Ok(
            if open(&dir, &name).and_then(digest).map_err(failed)?.0 == sha {
                Found::Same
            } else {
                Found::Other
            },
        ),
    }
}

/// Files written by one attempt. Dropping it before `commit` restores the
/// previous state. A file that changed in the meantime is left alone.
#[derive(Default)]
pub(super) struct Change {
    added: Vec<(Dir, String, String)>,
    backup: Option<(Temp, Dir, String, String)>,
}
impl Change {
    pub(super) fn add(&mut self, root: &Dir, path: &str, temp: &Temp, sha: &str) -> Result<()> {
        let (dir, name) = locate(root, path, true)?.ok_or_else(unsafe_path)?;
        rename_new(&temp.dir, &temp.name, &dir, &name).map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => super::occupied(),
            _ => failed(e),
        })?;
        self.added.push((dir, name, sha.to_owned()));
        Ok(())
    }
    /// The caller has established that the current file belongs to this track.
    pub(super) fn replace(&mut self, root: &Dir, path: &str, new: &Temp, sha: &str) -> Result<()> {
        let (dir, name) = locate(root, path, false)?.ok_or_else(unsafe_path)?;
        let old = temp(make(root, WORK).map_err(failed)?, ".bak");
        if dir.hard_link(&name, &old.dir, &old.name).is_err() {
            rename_new(&dir, &name, &old.dir, &old.name).map_err(failed)?;
        }
        // Registered first, so a failed rename restores the original too.
        self.backup = Some((old, dir, name, sha.to_owned()));
        let (_, dir, name, _) = self.backup.as_ref().ok_or_else(unsafe_path)?;
        new.dir.rename(&new.name, dir, name).map_err(failed)
    }
    /// Publish a sidecar next to a track. False when the name is taken.
    fn publish(&mut self, root: &Dir, dir: &Dir, name: &str, data: &[u8]) -> io::Result<bool> {
        let temp = temp(make(root, WORK)?, ".tmp");
        let mut file = create(&temp.dir, &temp.name)?;
        file.write_all(data)?;
        file.sync_all()?;
        match rename_new(&temp.dir, &temp.name, dir, name) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e),
            Ok(()) => {
                self.added
                    .push((dir.try_clone()?, name.to_owned(), digest(data)?.0));
                Ok(true)
            }
        }
    }
    /// Keep an existing cover of either format, like the original worker.
    pub(super) fn cover(&mut self, root: &Dir, audio: &str, data: &[u8]) -> Result<()> {
        let name = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            "cover.png"
        } else if data.starts_with(b"\xff\xd8\xff") {
            "cover.jpg"
        } else {
            return Err(AppError::new(
                Code::UnsupportedMediaType,
                "Ungültiges Coverformat.",
            ));
        };
        let (dir, _) = locate(root, audio, false)?.ok_or_else(unsafe_path)?;
        if ["cover.jpg", "cover.png"]
            .iter()
            .all(|n| dir.symlink_metadata(n).is_err())
        {
            self.publish(root, &dir, name, data).map_err(failed)?;
        }
        Ok(())
    }
    /// False when the lyrics next to the track are someone else's: an existing
    /// sidecar, or another audio file that would share this one by its name.
    pub(super) fn lyrics(
        &mut self,
        root: &Dir,
        audio: &str,
        ext: &str,
        body: &[u8],
    ) -> Result<bool> {
        if body.len() as u64 > MAX_LYRICS {
            return Err(AppError::new(
                Code::UnsupportedMediaType,
                "Liedtext ist zu groß.",
            ));
        }
        let (dir, name) = locate(root, audio, false)?.ok_or_else(unsafe_path)?;
        let stem = Path::new(&name).file_stem();
        let target = sidecar(&name, ext);
        for entry in dir.entries().map_err(failed)? {
            let other = entry.map_err(failed)?.file_name();
            if Path::new(&other).file_stem() == stem && *other != *name && *other != *target {
                return Ok(false);
            }
        }
        Ok(self.publish(root, &dir, &target, body).map_err(failed)?
            || read(&dir, &target).is_some_and(|old| old == body))
    }
    pub(super) fn commit(mut self) {
        self.added.clear();
        self.backup = None;
    }
    /// The database outcome is unknown. Leave both versions for a retry, which
    /// recognises its own audio by checksum.
    pub(super) fn abandon(mut self) {
        self.added.clear();
        if let Some((old, ..)) = self.backup.take() {
            std::mem::forget(old);
        }
    }
}
impl Drop for Change {
    fn drop(&mut self) {
        let ours = |dir: &Dir, name: &str, sha: &str| {
            open(dir, name)
                .and_then(digest)
                .is_ok_and(|(actual, _)| actual == sha)
        };
        for (dir, name, sha) in self.added.drain(..).rev() {
            if ours(&dir, &name, &sha) {
                let _ = dir.remove_file(name);
            }
        }
        if let Some((old, dir, name, sha)) = self.backup.take() {
            let restored = if ours(&dir, &name, &sha) {
                old.dir.rename(&old.name, &dir, &name)
            } else {
                match rename_new(&old.dir, &old.name, &dir, &name) {
                    // Still the original inode, or a newer foreign file.
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
                    result => result,
                }
            };
            if restored.is_err() {
                // The backup is the only copy left. Do not delete it.
                eprintln!("A replaced library file could not be restored.");
                std::mem::forget(old);
            }
        }
    }
}
fn sidecar(audio: &str, ext: &str) -> String {
    let stem = Path::new(audio).file_stem().unwrap_or_default();
    format!("{}.{ext}", stem.to_string_lossy())
}
fn read(dir: &Dir, name: &str) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    open(dir, name)
        .ok()?
        .take(MAX_LYRICS + 1)
        .read_to_end(&mut body)
        .ok()?;
    (body.len() as u64 <= MAX_LYRICS).then_some(body)
}
/// Synchronized text wins when both kinds exist.
pub(super) fn lyrics_of(root: &Dir, audio: &str) -> Option<(&'static str, Vec<u8>)> {
    let (dir, name) = locate(root, audio, false).ok()??;
    LYRICS.into_iter().find_map(|ext| {
        let body = read(&dir, &sidecar(&name, ext))?;
        (!body.trim_ascii().is_empty()).then_some((ext, body))
    })
}
/// Title, album and position that were really written, plus the runtime.
pub(super) fn tags(file: &mut std::fs::File) -> Result<([Option<String>; 4], u128)> {
    use lofty::{
        file::{AudioFile, TaggedFileExt},
        tag::ItemKey,
    };
    let invalid = || AppError::new(Code::TaggingFailed, "Metadaten der Kopie nicht lesbar.");
    file.rewind().map_err(failed)?;
    let input = lofty::read_from(file).map_err(|_| invalid())?;
    let get = |key| {
        input
            .primary_tag()
            .and_then(|t| t.get_string(key))
            .map(str::to_owned)
    };
    Ok((
        [
            get(ItemKey::TrackTitle),
            get(ItemKey::AlbumTitle),
            get(ItemKey::TrackNumber),
            get(ItemKey::DiscNumber),
        ],
        input.properties().duration().as_millis(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(in super::super) fn sandbox() -> (std::path::PathBuf, Dir) {
        let path = std::env::temp_dir().join(format!("ytmdl-place-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        let dir = Dir::open_ambient_dir(&path, cap_std::ambient_authority()).unwrap();
        (path, dir)
    }
    #[test]
    fn paths_stay_confined() {
        let (path, root) = sandbox();
        for bad in ["", "..", "../x", "/etc/x", "a/../../x", ".ytmdl-trash/x"] {
            assert!(locate(&root, bad, true).is_err(), "{bad}");
        }
        std::os::unix::fs::symlink("/tmp", path.join("link")).unwrap();
        assert!(locate(&root, "link/x", true).is_err());
        std::os::unix::fs::symlink("/etc/hosts", path.join("file")).unwrap();
        assert!(open(&root, "file").is_err() && !exists(&root, "file"));
        assert!(matches!(
            inspect(&root, "file", "", 0).unwrap(),
            Found::Blocked
        ));
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn nothing_is_replaced_and_rollback_restores() {
        let (path, root) = sandbox();
        let put = |name: &str, body: &str| std::fs::write(path.join(name), body).unwrap();
        let get = |name: &str| std::fs::read_to_string(path.join(name)).ok();
        put("old", "old");
        put("new", "new");
        assert!(rename_new(&root, "new", &root, "old").is_err());
        assert!(copy_new(&root, "new", &root, "old").is_err());
        assert_eq!(get("old").as_deref(), Some("old"));
        let sha = digest(&b"new"[..]).unwrap().0;
        let staged = || import(&root, &root, "new", &sha, 3).unwrap();
        assert!(import(&root, &root, "old", &sha, 3).is_err());
        {
            let mut change = Change::default();
            change.replace(&root, "old", &staged(), &sha).unwrap();
            change.add(&root, "a/b.opus", &staged(), &sha).unwrap();
            assert!(change.lyrics(&root, "a/b.opus", "lrc", b"text").unwrap());
            assert!(!change.lyrics(&root, "a/b.opus", "txt", b"text").unwrap());
            change.cover(&root, "a/b.opus", b"\xff\xd8\xff").unwrap();
            assert!(change.add(&root, "a/b.opus", &staged(), &sha).is_err());
            assert_eq!(get("old").as_deref(), Some("new"));
        }
        assert_eq!(get("old").as_deref(), Some("old"));
        assert_eq!(std::fs::read_dir(path.join("a")).unwrap().count(), 0);
        let mut change = Change::default();
        change.replace(&root, "old", &staged(), &sha).unwrap();
        change.commit();
        assert_eq!(get("old").as_deref(), Some("new"));
        // A foreign edit after our write survives the rollback.
        let mut change = Change::default();
        change.add(&root, "a/c.opus", &staged(), &sha).unwrap();
        put("a/c.opus", "foreign");
        drop(change);
        assert_eq!(get("a/c.opus").as_deref(), Some("foreign"));
        assert_eq!(std::fs::read_dir(path.join(WORK)).unwrap().count(), 0);
        std::fs::remove_dir_all(path).unwrap();
    }
}
