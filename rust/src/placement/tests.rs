//! Needs the disposable cluster and silent files of tests/placement_flow.py.
use super::*;
use lofty::{
    config::WriteOptions,
    file::TaggedFileExt,
    tag::{ItemKey, Tag, TagExt},
};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::{fs, path::PathBuf};

fn base() -> PathBuf {
    std::env::var_os("YTMDL_PLACEMENT_TEST")
        .expect("run tests/placement_flow.py")
        .into()
}
fn handle(path: &Path) -> Dir {
    Dir::open_ambient_dir(path, cap_std::ambient_authority()).unwrap()
}
struct Fixture {
    library: Library,
    path: PathBuf,
}
async fn attach(name: &str) -> Fixture {
    let url = format!("postgresql://localhost/{name}?host={}", base().display());
    let db = PgPoolOptions::new()
        .max_connections(6)
        .connect(&url)
        .await
        .unwrap();
    let path = base().join(name);
    fs::create_dir_all(&path).unwrap();
    let root = Arc::new(handle(&path));
    Fixture {
        library: Library::new(db, root, 4000, |_| Ok(())),
        path,
    }
}
async fn fixture(name: &'static str) -> Fixture {
    let url = format!("postgresql://localhost/postgres?host={}", base().display());
    let db = PgPoolOptions::new().connect(&url).await.unwrap();
    let create = sqlx::AssertSqlSafe(format!("CREATE DATABASE {name} TEMPLATE base"));
    sqlx::raw_sql(create).execute(&db).await.unwrap();
    attach(name).await
}
impl Fixture {
    async fn sql(&self, text: &'static str) {
        sqlx::raw_sql(text).execute(&self.library.db).await.unwrap();
    }
    async fn count(&self, text: &'static str) -> i64 {
        sqlx::query_scalar(text)
            .fetch_one(&self.library.db)
            .await
            .unwrap()
    }
    /// Everything on disk, including leftovers of unfinished work.
    fn files(&self) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, out)
                } else {
                    out.push(path.strip_prefix(root).unwrap().display().to_string())
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.path, &self.path, &mut out);
        out.sort();
        out
    }
    fn read(&self, path: &str) -> Vec<u8> {
        fs::read(self.path.join(path)).unwrap()
    }
    async fn source(&self, track: Value) -> Result<Option<Copy>> {
        let track: Track = serde_json::from_value(track).unwrap();
        Ok(match self.library.lookup(&track).await? {
            Lookup::Elsewhere(existing) => Some(Copy {
                track,
                existing,
                staging: handle(&base()),
                cover: None,
                artist_id: None,
            }),
            _ => None,
        })
    }
    async fn copy(&self, track: Value) -> Result<Option<Stored>> {
        let Some(copy) = self.source(track).await? else {
            return Ok(None);
        };
        self.place(copy).await
    }
    async fn place(&self, copy: Copy) -> Result<Option<Stored>> {
        let wanted = copy.track.clone();
        self.library
            .place_copy(copy, move |dir, name| tag(dir, name, &wanted))
            .await
    }
}
fn tag(dir: &Dir, name: &str, t: &Track) -> Result<()> {
    let mut options = cap_std::fs::OpenOptions::new();
    let mut file = dir
        .open_with(name, options.read(true).write(true))
        .unwrap()
        .into_std();
    let mut tags = Tag::new(lofty::read_from(&mut file).unwrap().primary_tag_type());
    tags.insert_text(ItemKey::TrackTitle, t.title().into());
    tags.insert_text(ItemKey::AlbumTitle, t.recording.album.clone());
    tags.insert_text(ItemKey::TrackNumber, t.recording.track_number.to_string());
    tags.insert_text(ItemKey::DiscNumber, t.recording.disc_number.to_string());
    std::io::Seek::rewind(&mut file).unwrap();
    tags.save_to(&mut file, WriteOptions::default()).unwrap();
    Ok(())
}
fn sample() -> Value {
    json!({"title":"Song","artists":["Artist"],"album":"Album","album_artist":"Artist","track_number":1,"disc_number":1,
 "duration_ms":20000,"source_provider":"deezer","source_id":"1","release_id":"r1","release_type":"album"})
}
fn on(release: &str) -> Value {
    let mut track = sample();
    track["album"] = json!(release);
    track["release_id"] = json!(release);
    track
}
fn download(track: Value, file: &str) -> Download {
    let (sha256, size) = files::digest(fs::File::open(base().join(file)).unwrap()).unwrap();
    Download {
        track: serde_json::from_value(track).unwrap(),
        source: Source {
            provider: "youtube".into(),
            id: "m1".into(),
            url: String::new(),
        },
        staged: Staged {
            dir: handle(&base()),
            name: file.into(),
            sha256,
            size,
            audio: Audio {
                duration_ms: 20000,
                ..Default::default()
            },
        },
        cover: Some(b"\xff\xd8\xffcover".to_vec()),
        lyrics: Some(Lyrics {
            provider: "test".into(),
            text: Text::Synced("[00:01.00]text".into()),
            checked_at: Utc::now(),
        }),
        artist_id: None,
    }
}
const SONG: &str = "Artist/Album/01 - Song.flac";

#[tokio::test]
#[ignore = "needs tests/placement_flow.py"]
async fn same_result_as_go() {
    let f = attach("rust_side").await;
    let steps: Vec<Value> =
        serde_json::from_slice(&fs::read(base().join("steps.json")).unwrap()).unwrap();
    let mut results = Vec::new();
    for (i, step) in steps.into_iter().enumerate() {
        if step["copy"] == true {
            let track: Track = serde_json::from_value(step["track"].clone()).unwrap();
            results.push(match f.library.lookup(&track).await.unwrap() {
                Lookup::Missing => "missing",
                Lookup::Held { .. } => "held",
                Lookup::Elsewhere(_) => {
                    f.copy(step["track"].clone()).await.unwrap().unwrap();
                    "copied"
                }
            });
            continue;
        }
        let mut d = download(step["track"].clone(), step["file"].as_str().unwrap());
        d.source = serde_json::from_value(step["source"].clone()).unwrap();
        d.staged.audio = serde_json::from_value(step["audio"].clone()).unwrap();
        d.artist_id = step["artist_id"].as_str().map(str::to_owned);
        d.lyrics.as_mut().unwrap().text = Text::Plain(format!("text {}", d.source.id));
        let stored = f.library.place_download(d).await;
        assert!(stored.is_ok(), "step {i}: {:?}", stored.err());
    }
    fs::write(base().join("rust_side.json"), json!(results).to_string()).unwrap();
}

#[tokio::test]
#[ignore = "needs tests/placement_flow.py"]
async fn failures_leave_no_trace() {
    let f = fixture("failures").await;
    f.sql(
        "CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RAISE EXCEPTION ''refused''; END';
 CREATE FUNCTION vanish() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN PERFORM pg_terminate_backend(pg_backend_pid()); RETURN NULL; END';
 CREATE TRIGGER now BEFORE INSERT OR UPDATE ON files FOR EACH ROW EXECUTE FUNCTION refuse()",
    )
    .await;
    let place = |file| f.library.place_download(download(sample(), file));
    assert!(place("a.flac").await.is_err());
    assert!(f.files().is_empty(), "{:?}", f.files());
    assert_eq!(f.count("SELECT count(*) FROM tracks").await, 0);
    f.sql("DROP TRIGGER now ON files").await;

    let stored = place("a.flac").await.unwrap();
    assert_eq!(stored.path, SONG);
    let before = f.files();
    assert_eq!(before.len(), 3);
    let original = f.read(SONG);
    // A refused commit, then a connection that dies while committing.
    for trigger in ["refuse()", "vanish()"] {
        let create = format!(
            "CREATE CONSTRAINT TRIGGER late AFTER UPDATE ON files DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION {trigger}"
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(create))
            .execute(&f.library.db)
            .await
            .unwrap();
        assert!(place("b.flac").await.is_err());
        assert_eq!(f.read(SONG), original, "{trigger}");
        assert_eq!(f.files(), before);
        f.sql("DROP TRIGGER late ON files").await;
    }
    let again = place("b.flac").await.unwrap();
    assert_eq!(
        (again.track_id, again.file_id),
        (stored.track_id, stored.file_id)
    );
    assert_ne!(f.read(SONG), original);
    assert_eq!(f.files(), before);

    // Wrong checksum, wrong runtime, refused storage and a running rename.
    let code = |r: Result<Stored>| r.unwrap_err().code;
    let mut d = download(sample(), "a.flac");
    d.staged.sha256 = "0".repeat(64);
    let wrong = code(f.library.place_download(d).await);
    assert_eq!(wrong, Code::MediaVerifyFailed);
    let mut d = download(sample(), "a.flac");
    d.staged.audio.duration_ms = 40000;
    let wrong = code(f.library.place_download(d).await);
    assert_eq!(wrong, Code::MediaVerifyFailed);
    let mut closed = f.library.clone();
    closed.guard = |_| Err(AppError::new(Code::StorageGuardMismatch, ""));
    let refused = code(closed.place_download(download(sample(), "a.flac")).await);
    assert_eq!(refused, Code::StorageGuardMismatch);
    let mut rename = f.library.db.acquire().await.unwrap();
    sqlx::query("SELECT pg_advisory_lock(7311403,hashtext(current_schema()))")
        .execute(&mut *rename)
        .await
        .unwrap();
    assert_eq!(code(place("a.flac").await), Code::StorageUnavailable);
    assert_eq!(f.files(), before);
}

#[tokio::test]
#[ignore = "needs tests/placement_flow.py"]
async fn foreign_files_are_kept() {
    let f = fixture("foreign_files").await;
    let album = f.path.join("Artist/Album");
    fs::create_dir_all(&album).unwrap();
    fs::copy(base().join("a.flac"), f.path.join(SONG)).unwrap();
    for name in ["cover.png", "01 - Song.txt"] {
        fs::write(album.join(name), "mine").unwrap();
    }
    // Byte identical and uncatalogued: what an interrupted attempt leaves.
    let stored = f
        .library
        .place_download(download(sample(), "a.flac"))
        .await
        .unwrap();
    assert_eq!(stored.path, SONG);
    assert_eq!(f.files().len(), 3);
    assert_eq!(f.read("Artist/Album/cover.png"), b"mine");
    assert_eq!(f.read("Artist/Album/01 - Song.txt"), b"mine");
    let unknown = "SELECT count(*) FROM tracks WHERE lyrics_state='unknown'";
    assert_eq!(f.count(unknown).await, 1);

    // The same bytes never move a row from one recording to another.
    let mut other = sample();
    other["artists"] = json!(["Someone else"]);
    let second = f
        .library
        .place_download(download(other, "a.flac"))
        .await
        .unwrap();
    assert!(second.path.contains(" [source-"), "{}", second.path);
    assert_ne!(second.track_id, stored.track_id);
    let owners = "SELECT count(DISTINCT track_id) FROM files";
    assert_eq!(f.count(owners).await, 2);

    // Both names taken by unrelated files, and a link out of the library.
    let mut third = sample();
    third["title"] = json!("Third");
    let name = "01 - Third.flac";
    for name in [name.to_owned(), disambiguate(name, "youtube", "m1")] {
        fs::write(album.join(name), "foreign").unwrap();
    }
    let before = f.files();
    let result = f.library.place_download(download(third, "a.flac")).await;
    assert_eq!(result.unwrap_err().code, Code::PathConflict);
    std::os::unix::fs::symlink(base(), f.path.join("Linked")).unwrap();
    let mut linked = sample();
    linked["album_artist"] = json!("Linked");
    linked["title"] = json!("Linked");
    let result = f.library.place_download(download(linked, "a.flac")).await;
    assert_eq!(result.unwrap_err().code, Code::PathConflict);
    fs::remove_file(f.path.join("Linked")).unwrap();
    assert_eq!(f.files(), before);
    assert_eq!(f.count("SELECT count(*) FROM tracks").await, 2);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/placement_flow.py"]
async fn copies_and_concurrency() {
    let f = fixture("copies").await;
    assert!(f.copy(on("Hits")).await.unwrap().is_none());
    let (a, b) = tokio::join!(
        f.library.place_download(download(sample(), "o.opus")),
        f.library.place_download(download(sample(), "o.opus"))
    );
    assert_eq!(a.unwrap().track_id, b.unwrap().track_id);
    assert_eq!(f.count("SELECT count(*) FROM files").await, 1);

    // Two callers that both decided to copy place one file.
    let first = f.source(on("Hits")).await.unwrap().unwrap();
    let second = f.source(on("Hits")).await.unwrap().unwrap();
    let (a, b) = tokio::join!(f.place(first), f.place(second));
    let copies: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().flatten().collect();
    assert_eq!(copies.len(), 1);
    let path = copies[0].path.as_str();
    assert_eq!(path, "Artist/Hits/01 - Song.opus");
    assert!(copies[0].file_id.is_none());
    assert_eq!(f.read("Artist/Hits/01 - Song.lrc"), b"[00:01.00]text");
    let linked = "SELECT count(*) FROM track_placements p JOIN files f ON f.id=p.source_file_id AND f.track_id=p.track_id";
    assert_eq!(f.count(linked).await, 1);
    let (sha, size) = files::digest(&f.read(path)[..]).unwrap();
    let row: (String, i64) = sqlx::query_as("SELECT sha256,size_bytes FROM track_placements")
        .fetch_one(&f.library.db)
        .await
        .unwrap();
    assert_eq!(row, (sha, size as i64));
    let home = "SELECT count(*) FROM tracks t JOIN releases r ON r.id=t.release_id WHERE r.source_id='r1' AND t.album='Album'";
    assert_eq!(f.count(home).await, 1);

    // An untagged copy is refused. A lost copy is placed again.
    let before = f.files();
    let copy = f.source(on("Other")).await.unwrap().unwrap();
    let result = f.library.place_copy(copy, |_, _| Ok(())).await;
    assert_eq!(result.unwrap_err().code, Code::TaggingFailed);
    assert_eq!(f.files(), before);
    fs::remove_file(f.path.join(path)).unwrap();
    assert!(f.copy(on("Hits")).await.unwrap().is_some());
    assert_eq!(f.files(), before);

    // A download never takes over the file of a placement.
    let mut other = on("Hits");
    other["artists"] = json!(["Someone else"]);
    let kept = f.read(path);
    let stored = f
        .library
        .place_download(download(other, "o.opus"))
        .await
        .unwrap();
    assert_ne!(stored.path, path);
    assert_eq!(f.read(path), kept);

    // A dropped caller still ends with matching files and rows.
    let task = tokio::spawn({
        let (library, d) = (f.library.clone(), download(on("Late"), "o.opus"));
        async move { library.place_download(d).await }
    });
    tokio::time::sleep(Duration::from_millis(5)).await;
    task.abort();
    let _ = task.await;
    drop(f.library.slot.lock().await);
    assert!(!f.files().iter().any(|p| p.contains(".ytmdl-")));
    let rows: Vec<String> = sqlx::query_scalar("SELECT path FROM files")
        .fetch_all(&f.library.db)
        .await
        .unwrap();
    assert!(rows.iter().all(|p| f.path.join(p).is_file()));
}
