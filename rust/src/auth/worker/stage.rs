//! Item staging: one folder per job item below the staging root. A finished
//! download survives there until the library accepts it, also across restarts.
//! The record has the format of the Go worker, so results it staged before a
//! switch are moved as well.
#[cfg(test)]
mod tests;

use super::super::storage;
use super::{Result, internal};
use crate::{
    dispatch::Item,
    placement::{Audio, Download, Lyrics, Source, Staged, Text},
};
use cap_std::fs::{Dir, DirBuilder, OpenOptions};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use ytmdl_server::apperr::{AppError, Code};

const ATTEMPT: &str = ".ytdm-attempt-";
/// Exists only while a complete result waits for the library.
const RECORD: &str = "finalise.json";
const PARTIAL: &str = "finalise.json.tmp";
const COVERS: [&str; 2] = ["finalise-cover.jpg", "finalise-cover.png"];
const VERSION: u32 = 1;
const MAX_RECORD: u64 = 4 << 20;
const MAX_COVER: u64 = 8 << 20;

pub(super) struct Attempt(PathBuf);
impl Attempt {
    pub fn new(base: &Path) -> Result<Self> {
        let name = base.join(format!("{ATTEMPT}{}", uuid::Uuid::new_v4().simple()));
        let mut opts = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            opts.mode(0o700);
        }
        opts.create(&name).map_err(|_| internal())?;
        Ok(Self(name))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn dir(&self) -> Result<Dir> {
        Dir::open_ambient_dir(&self.0, cap_std::ambient_authority()).map_err(|_| internal())
    }
}
impl Drop for Attempt {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Record {
    version: u32,
    item_id: String,
    audio: String,
    sha256: String,
    size: u64,
    source: Source,
    download: Transfer,
    cover: String,
    cover_sha256: String,
    lyrics: Lookup,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Transfer {
    info: Audio,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Lookup {
    checked: bool,
    lyrics: Option<Words>,
    checked_at: Option<DateTime<Utc>>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Words {
    provider: String,
    synced: bool,
    instrumental: bool,
    plain_text: String,
    lrc: String,
}
impl Lookup {
    fn restore(self) -> Option<Lyrics> {
        let checked_at = self.checked_at.filter(|_| self.checked)?;
        let words = self.lyrics.unwrap_or_default();
        let text = if words.instrumental {
            Text::Instrumental
        } else if words.synced && !words.lrc.trim().is_empty() {
            Text::Synced(words.lrc)
        } else if !words.plain_text.trim().is_empty() {
            Text::Plain(words.plain_text)
        } else {
            Text::NotFound
        };
        Some(Lyrics {
            provider: words.provider,
            text,
            checked_at,
        })
    }
}
fn record(item: &str, d: &Download, cover: Option<(&str, &[u8])>) -> Result<Vec<u8>> {
    let audio = &d.staged.audio;
    let mut doc = json!({
        "version": VERSION, "item_id": item, "staged_at": Utc::now(),
        "audio": d.staged.name, "sha256": d.staged.sha256, "size": d.staged.size,
        "source": {"provider": d.source.provider, "id": d.source.id, "url": d.source.url},
        "download": {"info": {
            "codec": audio.codec, "container": audio.container, "bitrate_kbps": audio.bitrate_kbps,
            "sample_rate": audio.sample_rate, "channels": audio.channels,
            "duration_ms": audio.duration_ms, "size_bytes": d.staged.size,
        }},
    });
    if let Some((name, data)) = cover {
        doc["cover"] = json!(name);
        doc["cover_sha256"] = json!(hex::encode(Sha256::digest(data)));
        doc["cover_mime"] = json!(if name == COVERS[1] {
            "image/png"
        } else {
            "image/jpeg"
        });
    }
    if let Some(found) = &d.lyrics {
        let words = match &found.text {
            Text::Synced(text) => json!({"synced": true, "lrc": text}),
            Text::Plain(text) => json!({"plain_text": text}),
            Text::Instrumental => json!({"instrumental": true}),
            Text::NotFound => json!(null),
        };
        doc["lyrics"] = json!({"checked": true, "checked_at": found.checked_at});
        if !words.is_null() {
            doc["lyrics"]["lyrics"] = words;
            doc["lyrics"]["lyrics"]["provider"] = json!(found.provider);
        }
    }
    let data = serde_json::to_vec_pretty(&doc).map_err(|_| internal())?;
    if data.len() as u64 > MAX_RECORD {
        return Err(internal());
    }
    Ok(data)
}

fn failed(e: io::Error) -> AppError {
    match e.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => low_space(),
        _ => internal().with_cause(e),
    }
}
fn low_space() -> AppError {
    AppError::new(Code::StagingLowSpace, "Zu wenig Platz im Zwischenspeicher.")
}
/// Folders of any other shape were not made for an item and are never touched.
fn is_item(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
fn is_audio(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && ![RECORD, PARTIAL, COVERS[0], COVERS[1]].contains(&name)
}
fn open(dir: &Dir, name: &str) -> io::Result<std::fs::File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &opts)?.into_std();
    if !file.metadata()?.is_file() {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(file)
}
fn read(dir: &Dir, name: &str, max: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    open(dir, name)?.take(max + 1).read_to_end(&mut data)?;
    if data.len() as u64 > max {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(data)
}
fn write(dir: &Dir, name: &str, data: &[u8]) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = dir.open_with(name, &opts)?;
    file.write_all(data)?;
    file.sync_all()
}
/// Remove a staged result. The record goes first, it vouches for the rest.
fn clear(dir: &Dir, audio: &str) -> io::Result<()> {
    for name in [RECORD, PARTIAL, COVERS[0], COVERS[1], audio] {
        match dir.remove_file(name) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}
/// Best effort: some filesystems refuse to sync a folder.
fn sync(dir: &Dir) {
    let _ = dir.open(".").and_then(|d| d.into_std().sync_all());
}
/// Bytes below a folder. Links are not followed, hard links count once.
fn used(dir: &Dir, seen: &mut HashSet<(u64, u64)>, depth: usize) -> u64 {
    let Ok(entries) = dir.entries() else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = dir.symlink_metadata(entry.file_name()) else {
            continue;
        };
        if meta.is_dir() {
            if depth < 64
                && let Ok(child) = entry.open_dir()
            {
                total = total.saturating_add(used(&child, seen, depth + 1));
            }
            continue;
        }
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt;
            if meta.nlink() > 1 && !seen.insert((meta.dev(), meta.ino())) {
                continue;
            }
        }
        total = total.saturating_add(meta.len());
    }
    total
}

#[derive(Clone)]
pub(super) struct StageStore {
    root: Arc<Dir>,
    path: PathBuf,
    min_free: u64,
    max_bytes: u64,
}
impl StageStore {
    /// Limits of zero or less are off, as in the configuration.
    pub fn open(path: &Path, min_free: i64, max_bytes: i64) -> Result<Self> {
        let root =
            Dir::open_ambient_dir(path, cap_std::ambient_authority()).map_err(|_| internal())?;
        Ok(Self {
            root: Arc::new(root),
            path: path.to_owned(),
            min_free: min_free.try_into().unwrap_or_default(),
            max_bytes: max_bytes.try_into().unwrap_or_default(),
        })
    }

    /// Room for another download. Like in Go, an unreadable size is no reason to wait.
    pub async fn check(&self) -> Result<()> {
        self.run(|s| {
            let low = s.min_free > 0
                && storage::available(&s.root).is_some_and(|bytes| bytes < s.min_free);
            if low || (s.max_bytes > 0 && used(&s.root, &mut HashSet::new(), 0) > s.max_bytes) {
                return Err(low_space());
            }
            Ok(())
        })
        .await?
    }

    /// A private work folder inside the item's own. Work of an interrupted
    /// attempt is removed, a kept result stays.
    pub async fn begin(&self, item: &str) -> Result<Attempt> {
        let item = item.to_owned();
        self.run(move |s| {
            let dir = s.folder(&item, true).map_err(failed)?;
            for entry in dir.entries().map_err(failed)?.flatten() {
                let name = entry.file_name();
                if name.to_str().is_some_and(|n| n.starts_with(ATTEMPT))
                    && entry.file_type().is_ok_and(|t| t.is_dir())
                {
                    let _ = dir.remove_dir_all(&name);
                }
            }
            Attempt::new(&s.path.join(&item))
        })
        .await?
    }

    /// Make a tagged and verified download durable. It remains usable from its
    /// attempt, so an error only costs a second download should the library be
    /// away. Returns the path for [`crate::dispatch::ItemRun::staged`], which
    /// has to be stored after this.
    pub async fn keep(&self, item: &str, d: &Download) -> Result<String> {
        if !is_audio(&d.staged.name) {
            return Err(internal());
        }
        let cover = d.cover.clone().map(|data| {
            let png = data.starts_with(b"\x89PNG\r\n\x1a\n");
            (COVERS[usize::from(png)], data)
        });
        let record = record(item, d, cover.as_ref().map(|(n, data)| (*n, &data[..])))?;
        let from = d.staged.dir.try_clone().map_err(failed)?;
        let (item, name) = (item.to_owned(), d.staged.name.clone());
        self.run(move |s| {
            let dir = s.folder(&item, true).map_err(failed)?;
            clear(&dir, &name).map_err(failed)?;
            let save = || {
                from.hard_link(&name, &dir, &name)?;
                if let Some((name, data)) = &cover {
                    write(&dir, name, data)?;
                }
                write(&dir, PARTIAL, &record)?;
                dir.rename(PARTIAL, &dir, RECORD)
            };
            if let Err(e) = save() {
                let _ = clear(&dir, &name);
                return Err(failed(e));
            }
            sync(&dir);
            sync(&s.root);
            Ok(format!("{item}/{name}"))
        })
        .await?
    }

    /// A complete result seems to wait for the library. Cheap, nothing is verified.
    pub fn holds(&self, item: &str) -> bool {
        self.folder(item, false)
            .is_ok_and(|dir| dir.symlink_metadata(RECORD).is_ok())
    }

    /// The kept download, if it belongs to this item and is still byte for byte
    /// the one that was tagged. Anything else is removed and downloaded again.
    /// Hashes the whole file, so check the library first.
    pub async fn resume(&self, item: &Item, artist_id: Option<String>) -> Result<Option<Download>> {
        let item = item.clone();
        self.run(move |s| {
            if !s.holds(&item.id) {
                return None;
            }
            let found = s.load(&item, artist_id);
            if found.is_none() {
                eprintln!("A staged download is not usable. It will be downloaded again.");
                let _ = s.remove(&item.id);
            }
            found
        })
        .await
    }
    fn load(&self, item: &Item, artist_id: Option<String>) -> Option<Download> {
        let dir = self.folder(&item.id, false).ok()?;
        let r: Record = serde_json::from_slice(&read(&dir, RECORD, MAX_RECORD).ok()?).ok()?;
        // The row follows the record, so a crash in between leaves it empty.
        let stored = item.staged_sha256.is_empty()
            || (item.staged_sha256 == r.sha256
                && u64::try_from(item.staged_size) == Ok(r.size)
                && item.staging_relpath == format!("{}/{}", item.id, r.audio));
        if r.version != VERSION
            || r.item_id != item.id
            || r.size == 0
            || !is_audio(&r.audio)
            || !stored
        {
            return None;
        }
        let mut file = open(&dir, &r.audio).ok()?;
        if file.metadata().ok()?.len() != r.size {
            return None;
        }
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash).ok()?;
        if hex::encode(hash.finalize()) != r.sha256 {
            return None;
        }
        // The audio carries its own cover. Only the file beside it would be missing.
        let cover = Some(&*r.cover)
            .filter(|name| COVERS.contains(name))
            .and_then(|name| read(&dir, name, MAX_COVER).ok())
            .filter(|data| hex::encode(Sha256::digest(data)) == r.cover_sha256);
        Some(Download {
            track: serde_json::from_value(item.track.clone()).ok()?,
            source: r.source,
            staged: Staged {
                dir,
                name: r.audio,
                sha256: r.sha256,
                size: r.size,
                audio: r.download.info,
            },
            cover,
            lyrics: r.lyrics.restore(),
            artist_id,
        })
    }

    /// Items with a real folder here, whether or not it holds a result.
    pub async fn staged_items(&self) -> Vec<String> {
        let listed = self.run(|s| {
            Ok::<_, io::Error>(
                s.root
                    .entries()?
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|name| is_item(name))
                    .collect(),
            )
        });
        let Ok(Ok(items)) = listed.await else {
            eprintln!("Staging could not be listed.");
            return Vec::new();
        };
        items
    }

    /// Remove the folders of items whose final state is stored.
    pub async fn discard(&self, items: Vec<String>) {
        let done = self.run(move |s| {
            let mut ok = true;
            for item in &items {
                ok &= s.remove(item).is_ok();
            }
            ok
        });
        if !matches!(done.await, Ok(true)) {
            eprintln!("Item staging could not be removed.");
        }
    }

    fn folder(&self, item: &str, create: bool) -> io::Result<Dir> {
        if !is_item(item) {
            return Err(ErrorKind::InvalidInput.into());
        }
        if create {
            let mut opts = DirBuilder::new();
            #[cfg(unix)]
            {
                use cap_std::fs::DirBuilderExt;
                opts.mode(0o700);
            }
            match self.root.create_dir_with(item, &opts) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        if !self.root.symlink_metadata(item)?.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        self.root.open_dir(item)
    }
    fn remove(&self, item: &str) -> io::Result<()> {
        if !is_item(item) {
            return Err(ErrorKind::InvalidInput.into());
        }
        match self.root.symlink_metadata(item) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
            Ok(meta) if !meta.is_dir() => Err(ErrorKind::NotADirectory.into()),
            Ok(_) => self.root.remove_dir_all(item),
        }
    }
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Self) -> T + Send + 'static,
    ) -> Result<T> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || work(&store))
            .await
            .map_err(|_| internal())
    }
}
