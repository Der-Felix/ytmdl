//! Prepare a private copy of each recording before replacing any library file.
use super::{Auth, Result, internal, storage, trash};
use axum::response::Response;
use cap_std::fs::{Dir, OpenOptions};
use lofty::{
    config::WriteOptions,
    file::{AudioFile, TaggedFileExt},
    ogg::{OggPictureStorage, tag::VorbisComments},
    picture::{Picture, PictureType},
    tag::{ItemKey, Tag, TagExt, TagType},
};
use serde_json::{Value, json};
use std::{
    fs::{File, Metadata},
    io::{Read, Seek},
    sync::Arc,
};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

pub(super) fn key(path: &str) -> Option<&str> {
    path.strip_prefix("/api/v1/library/tracks/")?
        .strip_suffix("/retag")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
fn missing() -> AppError {
    AppError::new(Code::FileNotFound, "No library files found for this track.")
}
fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Audio-Metadaten konnten nicht sicher geschrieben werden.",
    )
}
fn changed() -> AppError {
    AppError::new(Code::Conflict, "Datei wurde zwischenzeitlich geändert.")
}
pub(super) fn open(dir: &Dir, name: &str) -> Result<File> {
    let mut opt = OpenOptions::new();
    opt.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opt.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = dir.open_with(name, &opt).map_err(|_| missing())?.into_std();
    if !f
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 512 << 20)
    {
        return Err(invalid());
    }
    Ok(f)
}
fn artwork(dir: &Dir) -> Option<Picture> {
    ["cover.jpg", "cover.png"].into_iter().find_map(|name| {
        let mut f = open(dir, name).ok()?;
        if f.metadata().ok()?.len() > 16 << 20 {
            return None;
        }
        let mut bytes = Vec::new();
        f.by_ref()
            .take((16 << 20) + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 16 << 20
            || !(bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
        {
            return None;
        }
        let mut pic = Picture::from_reader(&mut &bytes[..]).ok()?;
        pic.set_pic_type(PictureType::CoverFront);
        Some(pic)
    })
}
pub(super) fn tag_private(
    dir: &Dir,
    name: &str,
    t: &Value,
    source: &Value,
    cover: Option<&[u8]>,
) -> Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let mut opts = OpenOptions::new();
    opts.read(true).write(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = dir
        .open_with(name, &opts)
        .map_err(|_| missing())?
        .into_std();
    let meta = file.metadata().map_err(|_| missing())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid());
        }
    }
    if !meta.is_file() || meta.len() == 0 || meta.len() > 512 << 20 {
        return Err(invalid());
    }
    let pic = cover
        .map(|mut bytes| {
            let mut pic = Picture::from_reader(&mut bytes).map_err(|_| invalid())?;
            pic.set_pic_type(PictureType::CoverFront);
            Ok::<Picture, AppError>(pic)
        })
        .transpose()?;
    write(&mut file, t, source, pic)?;
    file.sync_all().map_err(|_| internal())?;
    file.rewind().map_err(|_| internal())?;
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut file, &mut hash).map_err(|_| internal())?;
    Ok((hex::encode(hash.finalize()), size))
}
fn write(file: &mut File, t: &Value, source: &Value, pic: Option<Picture>) -> Result<i32> {
    use ItemKey::*;
    file.rewind().map_err(|_| internal())?;
    let input = lofty::read_from(file).map_err(|_| invalid())?;
    let ty = input.primary_tag_type();
    let get = |k: &str| t[k].as_str().unwrap_or("").trim();
    let num = |k: &str| t[k].as_i64().unwrap_or(0);
    let mut artists: Vec<_> = t["artists_json"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if artists.is_empty() {
        artists.push("Unknown Artist")
    }
    let title = match get("title") {
        "" => "Unknown Title",
        s => s,
    };
    let album_artist = match get("album_artist") {
        "" => artists[0],
        s => s,
    };
    let disc = num("disc_number").max(1);
    let mut tags = Tag::new(ty);
    let mut vorbis = VorbisComments::new();
    let mut field = |k, name: &str, value: &str| {
        if !value.is_empty() {
            tags.insert_text(k, value.into());
            vorbis.insert(name.into(), value.into());
        }
    };
    field(TrackTitle, "TITLE", title);
    field(AlbumTitle, "ALBUM", get("album"));
    field(AlbumArtist, "ALBUMARTIST", album_artist);
    field(Isrc, "ISRC", get("isrc"));
    if t["compilation"] == true || album_artist.eq_ignore_ascii_case("Various Artists") {
        field(FlagCompilation, "COMPILATION", "1");
    }
    for (k, name, n) in [
        (TrackNumber, "TRACKNUMBER", num("track_number")),
        (TrackTotal, "TRACKTOTAL", num("track_total")),
        (DiscNumber, "DISCNUMBER", disc),
        (DiscTotal, "DISCTOTAL", disc.max(num("disc_total"))),
        (RecordingDate, "DATE", num("year")),
    ] {
        if n > 0 {
            field(k, name, &n.to_string());
        }
    }
    file.rewind().map_err(|_| internal())?;
    if ty == TagType::VorbisComments {
        for artist in artists {
            vorbis.push("ARTIST".into(), artist.into());
        }
        for (key, col) in [
            ("SOURCE", "source_provider"),
            ("SOURCE_ID", "source_id"),
            ("SOURCE_URL", "source_url"),
        ] {
            if let Some(s) = source[col]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                vorbis.insert(key.into(), s.into());
            }
        }
        if let Some(p) = pic {
            vorbis.insert_picture(p, None).map_err(|_| invalid())?;
        }
        vorbis
            .save_to(file, WriteOptions::default())
            .map_err(|_| invalid())?;
    } else {
        tags.insert_text(TrackArtist, artists.join("; "));
        if let Some(p) = pic {
            tags.push_picture(p);
        }
        tags.save_to(file, WriteOptions::default())
            .map_err(|_| invalid())?;
    }
    file.rewind().map_err(|_| internal())?;
    let output = lofty::read_from(file).map_err(|_| invalid())?;
    if output
        .primary_tag()
        .and_then(|tag| tag.get_string(TrackTitle))
        != Some(title)
        || input.properties().duration() != output.properties().duration()
    {
        return Err(invalid());
    }
    i32::try_from(output.properties().duration().as_millis()).map_err(|_| invalid())
}
#[cfg(unix)]
fn same(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && a.modified().ok() == b.modified().ok()
        && a.mode() == b.mode()
}
#[cfg(not(unix))]
fn same(_: &Metadata, _: &Metadata) -> bool {
    false
}
struct Copy {
    dir: Dir,
    name: String,
    tmp: String,
    backup: String,
    old: Metadata,
    new: Option<Metadata>,
    installed: bool,
    committed: bool,
}
impl Copy {
    fn matches(&self, name: &str, meta: &Metadata) -> bool {
        open(&self.dir, name).is_ok_and(|f| f.metadata().is_ok_and(|m| same(&m, meta)))
    }
    fn install(&mut self) -> Result<()> {
        if !self.matches(&self.name, &self.old)
            || !self.matches(&self.tmp, self.new.as_ref().ok_or_else(internal)?)
        {
            return Err(changed());
        }
        self.dir
            .hard_link(&self.name, &self.dir, &self.backup)
            .map_err(|_| internal())?;
        if !self.matches(&self.backup, &self.old) {
            return Err(changed());
        }
        self.dir
            .rename(&self.tmp, &self.dir, &self.name)
            .map_err(|_| internal())?;
        self.installed = true;
        Ok(())
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        if !self.installed {
            let _ = self.dir.remove_file(&self.tmp);
        }
        if !self.matches(&self.backup, &self.old) {
            return;
        }
        if self.committed || !self.installed {
            let _ = self.dir.remove_file(&self.backup);
        } else if self
            .new
            .as_ref()
            .is_some_and(|m| self.matches(&self.name, m))
        {
            let _ = self.dir.rename(&self.backup, &self.dir, &self.name);
        }
    }
}
fn embed(file: &mut File, bytes: &[u8]) -> Result<i32> {
    file.rewind().map_err(|_| internal())?;
    let input = lofty::read_from(file).map_err(|_| invalid())?;
    let mut tag = input
        .primary_tag()
        .cloned()
        .unwrap_or_else(|| Tag::new(input.primary_tag_type()));
    let mut picture = Picture::from_reader(&mut &bytes[..]).map_err(|_| invalid())?;
    picture.set_pic_type(PictureType::CoverFront);
    tag.remove_picture_type(PictureType::CoverFront);
    tag.push_picture(picture);
    file.rewind().map_err(|_| internal())?;
    tag.save_to(file, WriteOptions::default())
        .map_err(|_| invalid())?;
    file.rewind().map_err(|_| internal())?;
    let output = lofty::read_from(file).map_err(|_| invalid())?;
    if input.properties().duration() != output.properties().duration()
        || output
            .primary_tag()
            .and_then(|t| t.get_picture_type(PictureType::CoverFront))
            .map(Picture::data)
            != Some(bytes)
    {
        return Err(invalid());
    }
    i32::try_from(output.properties().duration().as_millis()).map_err(|_| invalid())
}
fn stage(
    root: &Dir,
    t: &Value,
    source: &Value,
    expected: Option<&str>,
    cover: Option<&[u8]>,
) -> Result<(Copy, i64, i32)> {
    let mut dir = root.try_clone().map_err(|_| internal())?;
    let mut parts = source["path"]
        .as_str()
        .ok_or_else(invalid)?
        .split('/')
        .peekable();
    let name = loop {
        let part = parts.next().ok_or_else(invalid)?;
        if matches!(part, "" | "." | "..") || part.starts_with(".ytmdl-") {
            return Err(invalid());
        }
        if parts.peek().is_none() {
            break part.to_owned();
        }
        dir = trash::child(&dir, part)?.ok_or_else(missing)?;
    };
    let input = open(&dir, &name)?;
    let old = input.metadata().map_err(|_| missing())?;
    let tmp = format!(".ytmdl-{}.tmp", uuid::Uuid::new_v4());
    let backup = format!("{tmp}.bak");
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = dir
        .open_with(&tmp, &opts)
        .map_err(|_| internal())?
        .into_std();
    let mut copy = Copy {
        dir,
        name,
        tmp,
        backup,
        old,
        new: None,
        installed: false,
        committed: false,
    };
    if std::io::copy(&mut input.take(copy.old.len() + 1), &mut file).map_err(|_| internal())?
        != copy.old.len()
    {
        return Err(changed());
    }
    if let Some(hash) = expected {
        use sha2::{Digest, Sha256};
        file.rewind().map_err(|_| internal())?;
        let mut digest = Sha256::new();
        std::io::copy(&mut file, &mut digest).map_err(|_| internal())?;
        if hex::encode(digest.finalize()) != hash {
            return Err(changed());
        }
    }
    let duration = match cover {
        Some(data) => embed(&mut file, data)?,
        None => write(&mut file, t, source, artwork(&copy.dir))?,
    };
    file.set_permissions(copy.old.permissions())
        .map_err(|_| internal())?;
    file.sync_all().map_err(|_| internal())?;
    let meta = file.metadata().map_err(|_| internal())?;
    let size = meta.len() as i64;
    copy.new = Some(meta);
    Ok((copy, size, duration))
}
pub(super) async fn apply(
    tx: sqlx::Transaction<'_, sqlx::Postgres>,
    root: Arc<Dir>,
    key: String,
    expected: Option<(String, String)>,
) -> Result<()> {
    rewrite(tx, root, key, expected, None).await
}
pub(super) async fn rewrite(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    root: Arc<Dir>,
    key: String,
    expected: Option<(String, String)>,
    cover: Option<(String, axum::body::Bytes)>,
) -> Result<()> {
    let track = sqlx::query_scalar::<_, String>(
        "SELECT to_jsonb(t)::text FROM tracks t WHERE id=$1 FOR UPDATE",
    )
    .bind(&key)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::new(Code::TrackNotFound, "Track not found."))?;
    let track: Value = serde_json::from_str(&track).map_err(|_| internal())?;
    if let Some((release, _)) = &cover
        && track["release_id"] != *release
    {
        return Err(changed());
    }
    let busy = sqlx::query_scalar::<_,bool>(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE type='track'
          AND status NOT IN ('completed','failed','cancelled')
          AND (target_id=$1 OR target_id IN (SELECT source_id FROM track_sources WHERE track_id=$1)))"
    ).bind(&key).fetch_one(&mut *tx).await?;
    if busy {
        return Err(AppError::new(
            Code::AlreadyExists,
            "Cannot retag track while a download job is active.",
        ));
    }
    let files = sqlx::query_scalar::<_, String>(
        "SELECT to_jsonb(f)::text FROM files f WHERE track_id=$1 AND ($2::text IS NULL OR path=$2) ORDER BY id FOR UPDATE",
    )
    .bind(&key)
    .bind(expected.as_ref().map(|(path,_)|path))
    .fetch_all(&mut *tx)
    .await?;
    if files.is_empty() {
        return Err(missing());
    }
    storage::check(root.clone()).await?;
    let mut staged = tokio::task::spawn_blocking(move || {
        files
            .iter()
            .map(|row| {
                let f: Value = serde_json::from_str(row).map_err(|_| internal())?;
                Ok((
                    f["id"].as_str().ok_or_else(internal)?.to_owned(),
                    stage(
                        &root,
                        &track,
                        &f,
                        expected.as_ref().map(|(_, hash)| hash.as_str()),
                        cover.as_ref().map(|(_, data)| data.as_ref()),
                    )?,
                ))
            })
            .collect::<Result<Vec<_>>>()
    })
    .await
    .map_err(|_| internal())??;
    for (id, (_, size, ms)) in &staged {
        sqlx::query("UPDATE files SET size_bytes=$2,duration_ms=$3,updated_at=now() WHERE id=$1")
            .bind(id)
            .bind(size)
            .bind(ms)
            .execute(&mut *tx)
            .await?;
    }
    for (_, (copy, _, _)) in &mut staged {
        copy.install()?;
    }
    tx.commit().await?;
    for (_, (copy, _, _)) in &mut staged {
        copy.committed = true;
    }
    Ok(())
}
pub(super) async fn handle(auth: &Auth, path: &str, id: &RequestId) -> Result<Response> {
    tokio::spawn(apply(
        auth.db.begin().await?,
        auth.library_root.clone().ok_or_else(internal)?,
        key(path).ok_or_else(internal)?.into(),
        None,
    ))
    .await
    .map_err(|_| internal())??;
    Ok(id.ok(json!({"ok":true})))
}
