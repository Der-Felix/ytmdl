//! Place verified local audio into the library and its catalogue as one unit.
//! Copies for further releases go to track_placements, never to files.
mod catalog;
mod files;
#[cfg(test)]
mod tests;

use cap_std::fs::Dir;
use chrono::{DateTime, Utc};
use files::{Change, Found, Temp};
use serde::Deserialize;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{Scheme, TrackPath, disambiguate},
    matcher::Recording,
};

type Result<T> = std::result::Result<T, AppError>;
const MAX_AUDIO: u64 = 4 << 30;
/// Allows metadata rounding, never a movement in place of the whole piece.
const RUNTIME_MS: u64 = 15_000;

fn invalid() -> AppError {
    AppError::new(Code::InvalidRequest, "Ungültige Ablagedaten.")
}
fn unsafe_path() -> AppError {
    AppError::new(Code::PathConflict, "Zielpfad ist nicht sicher.")
}
fn occupied() -> AppError {
    AppError::new(
        Code::PathConflict,
        "Zielpfad ist belegt. Die vorhandene Datei bleibt unverändert.",
    )
}
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| AppError::new(Code::Internal, "Dateiaufgabe abgebrochen."))?
}

/// The track JSON stored with a job item.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Track {
    #[serde(flatten)]
    pub recording: Recording,
    pub track_total: i32,
    pub compilation: bool,
    pub cover_url: String,
    pub source_url: String,
}
impl Track {
    fn title(&self) -> &str {
        match self.recording.title.trim() {
            "" => "Unknown Title",
            title => title,
        }
    }
    fn album_artist(&self) -> &str {
        std::iter::once(&self.recording.album_artist)
            .chain(&self.recording.artists)
            .map(|name| name.trim())
            .find(|name| !name.is_empty())
            .unwrap_or("Unknown Artist")
    }
    fn release(&self) -> Release {
        let r = &self.recording;
        let (title, kind) = match r.album.trim() {
            "" => (self.title(), "single"),
            album => (album, "album"),
        };
        Release {
            title: title.to_owned(),
            artist: self.album_artist().to_owned(),
            kind: match r.release_type.as_str() {
                "" => kind.to_owned(),
                known => known.to_owned(),
            },
            year: r.year,
            track_count: self.track_total,
            cover_url: self.cover_url.clone(),
            provider: r.source_provider.clone(),
            source_id: r.release_id.clone(),
        }
    }
    fn path(&self, release: &Release, ext: &str) -> String {
        let r = &self.recording;
        Scheme::Fullwidth.relative(
            &TrackPath {
                title: self.title(),
                disc: r.disc_number,
                discs: r.disc_total,
                number: r.track_number,
                ..release.layout()
            },
            ext,
        )
    }
}
struct Release {
    title: String,
    artist: String,
    kind: String,
    year: i32,
    track_count: i32,
    cover_url: String,
    provider: String,
    source_id: String,
}
impl Release {
    fn layout(&self) -> TrackPath<'_> {
        TrackPath {
            artist: &self.artist,
            album: &self.title,
            kind: &self.kind,
            year: self.year,
            ..Default::default()
        }
    }
}
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}
fn extension(name: &str) -> Result<&str> {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .ok_or_else(invalid)
}
fn compatible(expected: i64, actual: i64) -> bool {
    expected <= 0 || (actual > 0 && expected.abs_diff(actual) <= RUNTIME_MS)
}

/// Where the audio itself came from.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Source {
    pub provider: String,
    pub id: String,
    pub url: String,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Audio {
    pub codec: String,
    pub container: String,
    pub bitrate_kbps: f64,
    pub sample_rate: i32,
    pub channels: i32,
    pub duration_ms: i64,
}
/// Tagged, verified audio in the item's private staging folder. It is only
/// read. The caller removes it once the placement has returned Ok.
pub struct Staged {
    pub dir: Dir,
    pub name: String,
    pub sha256: String,
    pub size: u64,
    pub audio: Audio,
}
/// A finished lookup. Leave it out when nothing was learned.
pub struct Lyrics {
    pub provider: String,
    pub text: Text,
    pub checked_at: DateTime<Utc>,
}
pub enum Text {
    Synced(String),
    Plain(String),
    Instrumental,
    NotFound,
}
pub struct Download {
    pub track: Track,
    pub source: Source,
    pub staged: Staged,
    /// JPEG or PNG bytes. None when cover files are switched off.
    pub cover: Option<Vec<u8>>,
    pub lyrics: Option<Lyrics>,
    /// The artist a job is filed under, see [`Library::canonical_artist`].
    pub artist_id: Option<String>,
}
/// The library file a copy is made from.
#[derive(Clone)]
pub struct Existing {
    pub track_id: String,
    pub source: Source,
    file_id: String,
    path: String,
}
pub enum Lookup {
    /// No usable file of this recording. Download it, or skip a copies-only item.
    Missing,
    /// The requested release already has it.
    Held { track_id: String },
    /// Held elsewhere. The caller decides if releases are completed.
    Elsewhere(Existing),
}
pub struct Copy {
    pub track: Track,
    pub existing: Existing,
    /// Private staging folder for the copy while it is tagged.
    pub staging: Dir,
    pub cover: Option<Vec<u8>>,
    pub artist_id: Option<String>,
}
#[derive(Debug)]
pub struct Stored {
    pub track_id: String,
    /// None for a copy, which has no row in files.
    pub file_id: Option<String>,
    /// Checked by the tests. Job logs must not contain paths.
    #[cfg_attr(not(test), allow(dead_code))]
    pub path: String,
}

#[derive(Clone)]
pub struct Library {
    db: PgPool,
    root: Arc<Dir>,
    tolerance_ms: i32,
    /// Storage identity and free space, checked before every write.
    guard: fn(&Dir) -> Result<()>,
    /// One finalization at a time keeps slow network mounts responsive.
    slot: Arc<Mutex<()>>,
}

enum Claim<'a> {
    Recording(&'a str),
    Placement(&'a str, &'a str),
}
enum Action {
    Add,
    Adopt,
    Replace,
}
struct Import {
    temp: Temp,
    sha: String,
    size: u64,
}

impl Library {
    pub fn new(
        db: PgPool,
        root: Arc<Dir>,
        tolerance_ms: i32,
        guard: fn(&Dir) -> Result<()>,
    ) -> Self {
        Self {
            db,
            root,
            tolerance_ms: if tolerance_ms > 0 { tolerance_ms } else { 4000 },
            guard,
            slot: Arc::default(),
        }
    }

    pub async fn canonical_artist(&self, provider: &str, target: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM (SELECT artist_id AS id,0 AS rank FROM artist_sources WHERE provider=$1 AND source_id=$2
 UNION ALL SELECT id,1 FROM artists WHERE provider=$1 AND source_id=$2) a WHERE $1<>'' AND $2<>'' ORDER BY rank LIMIT 1",
        )
        .bind(provider)
        .bind(target)
        .fetch_optional(&self.db)
        .await?)
    }

    /// Read only. An unreachable library looks empty, so check the storage
    /// before acting on [`Lookup::Missing`].
    pub async fn lookup(&self, track: &Track) -> Result<Lookup> {
        let mut conn = self.db.acquire().await?;
        let Some(id) = catalog::find(&mut conn, track, self.tolerance_ms).await? else {
            return Ok(Lookup::Missing);
        };
        let rows = sqlx::query_as::<_, (String, String, i32, String, String, String)>(
            "SELECT f.id,f.path,f.duration_ms,f.source_provider,f.source_id,f.source_url FROM files f JOIN tracks t ON t.id=f.track_id
 WHERE t.id=$1 ORDER BY CASE WHEN t.duration_ms<=0 THEN 0 WHEN f.duration_ms<=0 THEN 1
 WHEN abs(f.duration_ms::bigint-t.duration_ms::bigint)<=15000 THEN 0 ELSE 2 END,f.path",
        )
        .bind(&id)
        .fetch_all(&mut *conn)
        .await?;
        let existing = rows
            .into_iter()
            .find_map(|(file_id, path, ms, provider, id, url)| {
                (compatible(track.recording.duration_ms, ms.into())
                    && files::exists(&self.root, &path))
                .then_some((file_id, path, Source { provider, id, url }))
            });
        let Some((file_id, path, source)) = existing else {
            return Ok(Lookup::Missing);
        };
        if track.recording.release_id.is_empty()
            || self.holds(&mut conn, &id, &track.release()).await?
        {
            return Ok(Lookup::Held { track_id: id });
        }
        Ok(Lookup::Elsewhere(Existing {
            track_id: id,
            source,
            file_id,
            path,
        }))
    }

    /// The home release, or any file of the recording in the release's folder.
    async fn holds(&self, conn: &mut PgConnection, track: &str, r: &Release) -> Result<bool> {
        let of = |r: &Release| folder(&Scheme::Fullwidth.relative(&r.layout(), "flac")).to_owned();
        let here = of(r);
        let same = |provider: &str, source: &str| {
            !provider.is_empty()
                && !source.is_empty()
                && provider == r.provider
                && source == r.source_id
        };
        let home = sqlx::query_as::<_, (String, String, String, String, i32, String)>(
            "SELECT r.provider,r.source_id,r.title,r.release_type,r.year,coalesce(nullif(trim(r.album_artist),''),trim(r.artists_json->>0),'')
 FROM releases r JOIN tracks t ON t.release_id=r.id WHERE t.id=$1",
        )
        .bind(track)
        .fetch_optional(&mut *conn)
        .await?;
        // Without a home release the requested one cannot be told apart.
        let Some((provider, source_id, title, kind, year, artist)) = home else {
            return Ok(true);
        };
        if same(&provider, &source_id)
            || here
                == of(&Release {
                    title,
                    artist,
                    kind,
                    year,
                    track_count: 0,
                    cover_url: String::new(),
                    provider,
                    source_id,
                })
        {
            return Ok(true);
        }
        let copies = sqlx::query_as::<_, (String, String, String)>(
            "SELECT path,'','' FROM files WHERE track_id=$1 UNION ALL
 SELECT p.path,r.provider,r.source_id FROM track_placements p JOIN releases r ON r.id=p.release_id WHERE p.track_id=$1",
        )
        .bind(track)
        .fetch_all(conn)
        .await?;
        Ok(copies.iter().any(|(path, provider, source)| {
            (folder(path) == here || same(provider, source)) && files::exists(&self.root, path)
        }))
    }

    /// Store a download. Once started it runs to completion even if the
    /// caller is cancelled, so files and rows never come apart.
    pub async fn place_download(&self, d: Download) -> Result<Stored> {
        let (size, ms) = (d.staged.size, d.staged.audio.duration_ms);
        if size == 0 || d.staged.sha256.len() != 64 {
            return Err(invalid());
        }
        if ms > 0 && !compatible(d.track.recording.duration_ms, ms) {
            return Err(AppError::new(
                Code::MediaVerifyFailed,
                "Laufzeit passt nicht zur gesuchten Aufnahme.",
            ));
        }
        let slot = self.slot.clone().lock_owned().await;
        let library = self.clone();
        tokio::spawn(async move {
            let _slot = slot;
            library.store_download(d).await
        })
        .await
        .map_err(|_| AppError::new(Code::Internal, "Ablage abgebrochen."))?
    }

    async fn store_download(&self, d: Download) -> Result<Stored> {
        let Download {
            track,
            source,
            staged,
            cover,
            lyrics,
            artist_id,
        } = d;
        let release = track.release();
        let target = track.path(&release, extension(&staged.name)?);
        let audio = staged.audio.clone();
        let import = self
            .import(staged.dir, staged.name, staged.sha256, staged.size)
            .await?;
        let size = import.size;
        let (mut tx, xid) = self.begin().await?;
        let (artist, release) =
            catalog::release(&mut tx, &release, artist_id.as_deref().unwrap_or_default()).await?;
        let id = catalog::track(
            &mut tx,
            &track,
            release.as_deref(),
            artist.as_deref(),
            self.tolerance_ms,
        )
        .await?;
        let metadata = Source {
            provider: track.recording.source_provider.clone(),
            id: track.recording.source_id.clone(),
            url: track.source_url.clone(),
        };
        catalog::source(&mut tx, &id, "metadata", &metadata).await?;
        catalog::source(&mut tx, &id, "media", &source).await?;
        let (path, action) = self
            .target(
                &mut tx,
                target,
                &source,
                Claim::Recording(&id),
                &import,
                track.recording.duration_ms,
            )
            .await?;
        let sidecar = match lyrics.as_ref().map(|l| &l.text) {
            Some(Text::Synced(s)) if !s.trim().is_empty() => Some(("lrc", s.clone().into_bytes())),
            Some(Text::Plain(s)) if !s.trim().is_empty() => Some(("txt", s.clone().into_bytes())),
            _ => None,
        };
        let (change, written) = self.install(&path, action, import, cover, sidecar).await?;
        if let Some(lyrics) = lyrics
            && written != Some(false)
        {
            let state = match (&lyrics.text, written) {
                (Text::Synced(_), Some(_)) => "available_synced",
                (Text::Plain(_), Some(_)) => "available_plain",
                (Text::Instrumental, _) => "instrumental",
                _ => "not_found",
            };
            sqlx::query("UPDATE tracks SET lyrics_state=$2,lyrics_provider=$3,lyrics_checked_at=$4 WHERE id=$1")
                .bind(&id)
                .bind(state)
                .bind(if state == "not_found" { "" } else { &lyrics.provider })
                .bind(lyrics.checked_at)
                .execute(&mut *tx)
                .await?;
        }
        let file = catalog::file(&mut tx, &id, &path, size, &audio, &source).await?;
        self.finish(tx, xid, change).await?;
        Ok(Stored {
            track_id: id,
            file_id: Some(file),
            path,
        })
    }

    /// Put a copy of a library file on a further release. `tag` receives the
    /// private copy and writes the tags of `track`, in place or by replacing
    /// the named file. None means the release gained the recording meanwhile.
    pub async fn place_copy(
        &self,
        copy: Copy,
        tag: impl FnOnce(&Dir, &str) -> Result<()> + Send + 'static,
    ) -> Result<Option<Stored>> {
        if copy.track.recording.release_id.is_empty() {
            return Err(invalid());
        }
        let Copy {
            track,
            existing,
            staging,
            cover,
            artist_id,
        } = copy;
        let root = self.root.clone();
        let wanted = track.clone();
        let source_path = existing.path.clone();
        let (temp, sha, size) = blocking(move || {
            let ext = extension(&source_path)?;
            let (dir, name) = files::locate(&root, &source_path, false)?
                .ok_or_else(|| AppError::new(Code::FileNotFound, "Quelldatei fehlt."))?;
            let temp = files::copy(&dir, &name, staging, &format!(".{ext}"))?;
            let read = || files::open(&temp.dir, &temp.name).map_err(files::failed);
            let (_, before) = files::tags(&mut read()?)?;
            tag(&temp.dir, &temp.name)?;
            let (tags, after) = files::tags(&mut read()?)?;
            check_tags(&wanted, &tags)?;
            if before.abs_diff(after) > 1000
                || !compatible(wanted.recording.duration_ms, after as i64)
            {
                return Err(AppError::new(
                    Code::MediaVerifyFailed,
                    "Kopie passt nicht zur gesuchten Aufnahme.",
                ));
            }
            let (sha, size) = files::digest(read()?).map_err(files::failed)?;
            Ok((temp, sha, size))
        })
        .await?;
        let slot = self.slot.clone().lock_owned().await;
        let library = self.clone();
        tokio::spawn(async move {
            let _slot = slot;
            library
                .store_copy(track, existing, temp, sha, size, cover, artist_id)
                .await
        })
        .await
        .map_err(|_| AppError::new(Code::Internal, "Ablage abgebrochen."))?
    }

    #[allow(clippy::too_many_arguments)]
    async fn store_copy(
        &self,
        track: Track,
        existing: Existing,
        temp: Temp,
        sha: String,
        size: u64,
        cover: Option<Vec<u8>>,
        artist_id: Option<String>,
    ) -> Result<Option<Stored>> {
        let release = track.release();
        let target = track.path(&release, extension(&existing.path)?);
        let dir = temp.dir.try_clone().map_err(files::failed)?;
        let import = self
            .import(dir, temp.name.clone(), sha.clone(), size)
            .await?;
        let (mut tx, xid) = self.begin().await?;
        let (_, id) =
            catalog::release(&mut tx, &release, artist_id.as_deref().unwrap_or_default()).await?;
        let id = id.ok_or_else(invalid)?;
        // Serializes copies of one recording, also between processes.
        sqlx::query_scalar::<_, String>("SELECT id FROM tracks WHERE id=$1 FOR UPDATE")
            .bind(&existing.track_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::new(Code::TrackNotFound, "Aufnahme wurde entfernt."))?;
        if self.holds(&mut tx, &existing.track_id, &release).await? {
            return Ok(None);
        }
        let claim = Claim::Placement(&existing.track_id, &id);
        let (path, action) = self
            .target(&mut tx, target, &existing.source, claim, &import, 0)
            .await?;
        let root = self.root.clone();
        let from = existing.path.clone();
        let sidecar = blocking(move || Ok(files::lyrics_of(&root, &from))).await?;
        let (change, _) = self.install(&path, action, import, cover, sidecar).await?;
        catalog::placement(
            &mut tx,
            &track,
            &catalog::Row {
                track: &existing.track_id,
                release: &id,
                path: &path,
                size,
                sha: &sha,
                source_file: &existing.file_id,
            },
        )
        .await?;
        self.finish(tx, xid, change).await?;
        Ok(Some(Stored {
            track_id: existing.track_id,
            file_id: None,
            path,
        }))
    }

    /// The slow part. It happens before any row is locked.
    async fn import(&self, dir: Dir, name: String, sha: String, size: u64) -> Result<Import> {
        let (root, guard) = (self.root.clone(), self.guard);
        blocking(move || {
            guard(&root)?;
            let temp = files::import(&root, &dir, &name, &sha, size)?;
            Ok(Import { temp, sha, size })
        })
        .await
    }

    async fn begin(&self) -> Result<(Transaction<'static, Postgres>, String)> {
        let mut tx = self.db.begin().await?;
        // The Rust naming migration holds this lock for a whole run and plans
        // from an inventory taken at its start.
        let (free, xid) = sqlx::query_as::<_, (bool, String)>(
            "SELECT pg_try_advisory_xact_lock_shared(7311403,hashtext(current_schema())),pg_current_xact_id()::text",
        )
        .fetch_one(&mut *tx)
        .await?;
        if !free {
            return Err(AppError::new(
                Code::StorageUnavailable,
                "Bibliothek wird gerade umbenannt.",
            ));
        }
        Ok((tx, xid))
    }

    /// The conventional name, or the one marked with the media source when
    /// something else lives there. A conflict on both is an error.
    async fn target(
        &self,
        conn: &mut PgConnection,
        path: String,
        source: &Source,
        claim: Claim<'_>,
        import: &Import,
        duration_ms: i64,
    ) -> Result<(String, Action)> {
        if let Some(action) = self.claim(conn, &path, &claim, import, duration_ms).await? {
            return Ok((path, action));
        }
        let (folder, name) = path.rsplit_once('/').ok_or_else(invalid)?;
        let other = format!(
            "{folder}/{}",
            disambiguate(name, &source.provider, &source.id)
        );
        if other != path
            && let Some(action) = self
                .claim(conn, &other, &claim, import, duration_ms)
                .await?
            && !matches!(action, Action::Replace)
        {
            return Ok((other, action));
        }
        Err(occupied())
    }

    async fn claim(
        &self,
        conn: &mut PgConnection,
        path: &str,
        claim: &Claim<'_>,
        import: &Import,
        duration_ms: i64,
    ) -> Result<Option<Action>> {
        let owners = sqlx::query_as::<_, (Option<String>, Option<String>, i32)>(
            "SELECT track_id,NULL,duration_ms FROM files WHERE path=$1 UNION ALL
 SELECT track_id,release_id,0 FROM track_placements WHERE path=$1",
        )
        .bind(path)
        .fetch_all(conn)
        .await?;
        let ours = owners.iter().all(|(track, release, _)| match claim {
            Claim::Recording(id) => release.is_none() && track.as_deref().is_none_or(|t| t == *id),
            Claim::Placement(id, r) => {
                track.as_deref() == Some(id) && release.as_deref() == Some(r)
            }
        });
        if !ours {
            return Ok(None);
        }
        // A file stored with an incompatible runtime is a wrong recording. It
        // is kept, and the correct one goes to the marked name.
        let replace = matches!(claim, Claim::Recording(_))
            && matches!(owners.as_slice(), [(Some(_), None, ms)] if compatible(duration_ms, (*ms).into()));
        let (root, path) = (self.root.clone(), path.to_owned());
        let (sha, size) = (import.sha.clone(), import.size);
        Ok(
            match blocking(move || files::inspect(&root, &path, &sha, size)).await? {
                Found::Absent => Some(Action::Add),
                Found::Same => Some(Action::Adopt),
                Found::Other if replace => Some(Action::Replace),
                Found::Other | Found::Blocked => None,
            },
        )
    }

    /// Returns whether the lyrics sidecar holds the given text. Cover and
    /// lyrics are extras and never fail the track.
    async fn install(
        &self,
        path: &str,
        action: Action,
        import: Import,
        cover: Option<Vec<u8>>,
        lyrics: Option<(&'static str, Vec<u8>)>,
    ) -> Result<(Change, Option<bool>)> {
        let (root, guard, path) = (self.root.clone(), self.guard, path.to_owned());
        blocking(move || {
            guard(&root)?;
            let mut change = Change::default();
            match action {
                Action::Adopt => {}
                Action::Add => change.add(&root, &path, &import.temp, &import.sha)?,
                Action::Replace => change.replace(&root, &path, &import.temp, &import.sha)?,
            }
            if let Some(data) = cover
                && change.cover(&root, &path, &data).is_err()
            {
                eprintln!("A cover file could not be written.");
            }
            let written = lyrics.map(|(ext, body)| {
                change.lyrics(&root, &path, ext, &body).unwrap_or_else(|_| {
                    eprintln!("A lyrics sidecar could not be written.");
                    false
                })
            });
            Ok((change, written))
        })
        .await
    }

    /// Commit, then let go of the files. When the connection breaks during
    /// the commit, PostgreSQL is asked what became of the transaction.
    async fn finish(
        &self,
        tx: Transaction<'static, Postgres>,
        xid: String,
        change: Change,
    ) -> Result<()> {
        let Err(error) = tx.commit().await else {
            change.commit();
            return Ok(());
        };
        for _ in 0..5 {
            let status =
                sqlx::query_scalar::<_, Option<String>>("SELECT pg_xact_status($1::text::xid8)")
                    .bind(&xid)
                    .fetch_one(&self.db)
                    .await;
            match status.as_ref().map(|s| s.as_deref()) {
                Ok(Some("committed")) => {
                    change.commit();
                    return Ok(());
                }
                Ok(Some("aborted")) => return Err(error.into()),
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }
        change.abandon();
        Err(error.into())
    }
}

fn check_tags(t: &Track, [title, album, number, disc]: &[Option<String>; 4]) -> Result<()> {
    let text = |value: &Option<String>, expected: &str| {
        value.as_deref().unwrap_or_default().trim() == expected
    };
    let position = |value: &Option<String>, expected: i32| {
        expected <= 0
            || value
                .as_deref()
                .and_then(|s| s.split('/').next()?.trim().parse().ok())
                == Some(expected)
    };
    let r = &t.recording;
    if text(title, t.title())
        && text(album, r.album.trim())
        && position(number, r.track_number)
        && position(disc, r.disc_number.max(1))
    {
        Ok(())
    } else {
        Err(AppError::new(
            Code::TaggingFailed,
            "Kopie trägt nicht die Metadaten des Albums.",
        ))
    }
}
