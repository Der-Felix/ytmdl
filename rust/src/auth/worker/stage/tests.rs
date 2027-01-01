use super::*;
use crate::dispatch::ItemStatus;
use serde_json::Value;
use std::fs;

const ITEM: &str = "00112233445566778899aabbccddeeff";
const OTHER: &str = "ffeeddccbbaa99887766554433221100";
const JPEG: &[u8] = b"\xff\xd8\xffsynthetic";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let name = format!("ytmdl-stage-{}", uuid::Uuid::new_v4().simple());
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn store(&self) -> StageStore {
        StageStore::open(&self.0, 0, 0).unwrap()
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(ITEM).join(name)
    }
    fn edit(&self, change: impl FnOnce(&mut Value)) {
        let path = self.file(RECORD);
        let mut doc = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        change(&mut doc);
        fs::write(path, doc.to_string()).unwrap();
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn item() -> Item {
    Item {
        id: ITEM.into(),
        job_id: "job".into(),
        position: 0,
        status: ItemStatus::WaitingStorage,
        label: "Example".into(),
        track: json!({"title": "First", "duration_ms": 15_000}),
        attempts: 1,
        max_attempts: 5,
        staging_relpath: String::new(),
        staged_size: 0,
        staged_sha256: String::new(),
    }
}
fn download(work: &Attempt, lyrics: Option<Text>) -> Download {
    fs::write(work.path().join("audio.opus"), b"synthetic audio").unwrap();
    Download {
        track: serde_json::from_value(item().track).unwrap(),
        source: Source {
            provider: "youtube".into(),
            id: "fixture0001".into(),
            url: "https://example.invalid/1".into(),
        },
        staged: Staged {
            dir: work.dir().unwrap(),
            name: "audio.opus".into(),
            sha256: hex::encode(Sha256::digest(b"synthetic audio")),
            size: 15,
            audio: Audio {
                codec: "opus".into(),
                container: "ogg".into(),
                bitrate_kbps: 141.5,
                sample_rate: 48_000,
                channels: 2,
                duration_ms: 15_007,
            },
        },
        cover: Some(JPEG.to_vec()),
        lyrics: lyrics.map(|text| Lyrics {
            provider: "lrclib".into(),
            text,
            checked_at: "2027-01-01T10:00:00Z".parse().unwrap(),
        }),
        artist_id: None,
    }
}
/// Stage one result and return the item as its row describes it.
async fn staged(store: &StageStore, lyrics: Option<Text>) -> Item {
    let work = store.begin(ITEM).await.unwrap();
    let d = download(&work, lyrics);
    let mut item = item();
    item.staging_relpath = store.keep(ITEM, &d).await.unwrap();
    item.staged_sha256 = d.staged.sha256.clone();
    item.staged_size = d.staged.size as i64;
    assert!(work.path().join("audio.opus").exists());
    item
}

#[tokio::test]
async fn survives_a_restart() {
    let root = Temp::new();
    let text = Text::Synced("[00:01.00] synthetic".into());
    let item = staged(&root.store(), Some(text)).await;
    assert_eq!(item.staging_relpath, format!("{ITEM}/audio.opus"));
    let mut names: Vec<_> = fs::read_dir(root.0.join(ITEM))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["audio.opus", COVERS[0], RECORD]);

    let store = root.store();
    assert!(store.holds(ITEM));
    // Nothing but discard gives the result up, so a failed move can be repeated.
    for _ in 0..2 {
        let d = store
            .resume(&item, Some("artist".into()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(d.staged.sha256, item.staged_sha256);
        assert_eq!((d.staged.size, &*d.staged.name), (15, "audio.opus"));
        assert_eq!(d.staged.dir.read("audio.opus").unwrap(), b"synthetic audio");
        assert_eq!(
            (&*d.source.provider, &*d.source.id),
            ("youtube", "fixture0001")
        );
        assert_eq!(d.source.url, "https://example.invalid/1");
        let audio = &d.staged.audio;
        assert_eq!((&*audio.codec, &*audio.container), ("opus", "ogg"));
        assert_eq!((audio.sample_rate, audio.channels), (48_000, 2));
        assert_eq!((audio.bitrate_kbps, audio.duration_ms), (141.5, 15_007));
        assert_eq!(d.cover.as_deref(), Some(JPEG));
        assert_eq!(d.artist_id.as_deref(), Some("artist"));
        assert_eq!(d.track.recording.title, "First");
        let lyrics = d.lyrics.unwrap();
        assert_eq!(lyrics.provider, "lrclib");
        assert_eq!(lyrics.checked_at.to_rfc3339(), "2027-01-01T10:00:00+00:00");
        assert!(matches!(lyrics.text, Text::Synced(t) if t == "[00:01.00] synthetic"));
    }
    // The process can stop after the record and before the row.
    assert!(store.resume(&self::item(), None).await.unwrap().is_some());
    store.discard(vec![ITEM.into(), OTHER.into()]).await;
    assert!(!root.0.join(ITEM).exists());
    assert!(store.resume(&item, None).await.unwrap().is_none());
}

#[tokio::test]
async fn lyrics_answers_are_kept() {
    let root = Temp::new();
    let store = root.store();
    for (text, expected) in [
        (None, "open"),
        (Some(Text::NotFound), "missing"),
        (Some(Text::Instrumental), "instrumental"),
        (Some(Text::Plain("synthetic".into())), "plain"),
    ] {
        // Staging again replaces the earlier result.
        let item = staged(&store, text).await;
        let found = store.resume(&item, None).await.unwrap().unwrap().lyrics;
        let found = match found.map(|l| l.text) {
            None => "open",
            Some(Text::NotFound) => "missing",
            Some(Text::Instrumental) => "instrumental",
            Some(Text::Plain(_)) => "plain",
            Some(Text::Synced(_)) => "synced",
        };
        assert_eq!(found, expected);
    }
}

/// What the Go worker writes, including its fields without a Rust counterpart.
#[tokio::test]
async fn resumes_a_go_record() {
    let root = Temp::new();
    fs::create_dir(root.0.join(ITEM)).unwrap();
    fs::write(root.file("01 - First.opus"), b"synthetic audio").unwrap();
    fs::write(root.file("meta.json"), "{}").unwrap();
    let sha = hex::encode(Sha256::digest(b"synthetic audio"));
    let doc = json!({
        "version": 1, "item_id": ITEM, "audio": "01 - First.opus", "sha256": sha, "size": 15,
        "source": {"provider": "youtube", "id": "x", "url": "u", "title": "t", "duration_ms": 15000},
        "download": {"path": "", "info": {"codec": "opus", "container": "ogg", "bitrate_kbps": 141.5,
            "sample_rate": 48000, "channels": 2, "duration_ms": 15000, "size_bytes": 15},
            "plan": "keep", "source_codec": "opus", "native_opus": true, "format_kind": "audio_only",
            "transferred_bytes": 15},
        "score": 97.5, "lyrics": {"checked": false, "checked_at": "0001-01-01T00:00:00Z"},
        "staged_at": "2027-01-01T10:00:00.123456789Z",
    });
    fs::write(root.file(RECORD), doc.to_string()).unwrap();
    let mut item = item();
    item.staging_relpath = format!("{ITEM}/01 - First.opus");
    (item.staged_sha256, item.staged_size) = (sha, 15);
    let d = root.store().resume(&item, None).await.unwrap().unwrap();
    assert_eq!((&*d.source.id, d.staged.audio.channels), ("x", 2));
    assert!(d.lyrics.is_none() && d.cover.is_none());
}

#[tokio::test]
async fn unusable_results_are_removed() {
    type Damage = fn(&Temp, &mut Item);
    let cases: [(&str, Damage); 12] = [
        ("audio missing", |t, _| {
            fs::remove_file(t.file("audio.opus")).unwrap()
        }),
        ("same size, other bytes", |t, _| {
            fs::write(t.file("audio.opus"), b"synthetic audiO").unwrap()
        }),
        ("truncated", |t, _| {
            fs::write(t.file("audio.opus"), b"s").unwrap()
        }),
        ("audio is a link", |t, _| {
            fs::rename(t.file("audio.opus"), t.0.join("outside")).unwrap();
            std::os::unix::fs::symlink(t.0.join("outside"), t.file("audio.opus")).unwrap();
        }),
        ("other item", |t, _| t.edit(|d| d["item_id"] = json!(OTHER))),
        ("path as name", |t, _| {
            t.edit(|d| d["audio"] = json!("../audio.opus"))
        }),
        ("version", |t, _| t.edit(|d| d["version"] = json!(2))),
        ("size", |t, _| t.edit(|d| d["size"] = json!(16))),
        ("broken record", |t, _| {
            fs::write(t.file(RECORD), "{").unwrap()
        }),
        ("row hash", |_, i| i.staged_sha256 = "0".repeat(64)),
        ("row size", |_, i| i.staged_size = 14),
        ("row path", |_, i| {
            i.staging_relpath = format!("{OTHER}/audio.opus")
        }),
    ];
    for (name, damage) in cases {
        let root = Temp::new();
        let store = root.store();
        let mut item = staged(&store, None).await;
        damage(&root, &mut item);
        assert!(store.resume(&item, None).await.unwrap().is_none(), "{name}");
        assert!(!root.0.join(ITEM).exists(), "{name}");
        if name == "audio is a link" {
            assert!(root.0.join("outside").exists());
        }
        // The next attempt starts clean.
        let item = staged(&store, None).await;
        assert!(store.resume(&item, None).await.unwrap().is_some(), "{name}");
    }
    // A damaged cover only loses the file beside the audio.
    let root = Temp::new();
    let store = root.store();
    let item = staged(&store, None).await;
    fs::write(root.file(COVERS[0]), b"other").unwrap();
    assert!(
        store
            .resume(&item, None)
            .await
            .unwrap()
            .unwrap()
            .cover
            .is_none()
    );
}

#[tokio::test]
async fn a_failed_keep_leaves_the_attempt_usable() {
    let root = Temp::new();
    let store = root.store();
    let work = store.begin(ITEM).await.unwrap();
    let mut d = download(&work, None);
    fs::create_dir(root.file(PARTIAL)).unwrap();
    assert!(store.keep(ITEM, &d).await.is_err());
    assert!(!store.holds(ITEM) && !root.file("audio.opus").exists());
    assert!(work.path().join("audio.opus").exists());
    for name in ["../audio.opus", RECORD, ".hidden", ""] {
        d.staged.name = name.into();
        assert!(store.keep(ITEM, &d).await.is_err(), "{name}");
    }
}

#[tokio::test]
async fn attempts_and_unrelated_files() {
    let root = Temp::new();
    let outside = Temp::new();
    fs::write(outside.0.join("precious"), b"keep").unwrap();
    let store = root.store();
    staged(&store, None).await;
    // A killed process does not run Drop.
    fs::create_dir(root.file(".ytdm-attempt-stale")).unwrap();
    std::os::unix::fs::symlink(&outside.0, root.file(".ytdm-attempt-link")).unwrap();
    let work = store.begin(ITEM).await.unwrap();
    assert!(!root.file(".ytdm-attempt-stale").exists());
    assert!(work.path().starts_with(root.0.join(ITEM)) && store.holds(ITEM));
    drop(work);

    let linked = "a".repeat(32);
    let file = "b".repeat(32);
    std::os::unix::fs::symlink(&outside.0, root.0.join(&linked)).unwrap();
    fs::write(root.0.join(&file), b"file").unwrap();
    fs::create_dir(root.0.join("other")).unwrap();
    fs::create_dir(root.0.join("C".repeat(32))).unwrap();
    assert_eq!(store.staged_items().await, [ITEM]);
    let all = [&linked, &file, "other", "", ".", "..", "../x", "/", ITEM];
    store.discard(all.map(Into::into).into()).await;
    assert!(!root.0.join(ITEM).exists());
    for kept in [&linked, &file, "other", &"C".repeat(32)] {
        assert!(root.0.join(kept).symlink_metadata().is_ok(), "{kept}");
    }
    assert!(outside.0.join("precious").exists());
    for bad in [&linked, &file, "other", "../x"] {
        assert!(store.begin(bad).await.is_err(), "{bad}");
        assert!(!store.holds(bad));
    }
}

#[tokio::test]
async fn limits() {
    let root = Temp::new();
    staged(&root.store(), None).await;
    let bytes = used(&root.store().root, &mut HashSet::new(), 0) as i64;
    let check = async |free, max| {
        let store = StageStore::open(&root.0, free, max).unwrap();
        store.check().await.map_err(|e| e.code)
    };
    assert_eq!(check(0, 0).await, Ok(()));
    assert_eq!(check(-1, -1).await, Ok(()));
    assert_eq!(check(1, bytes).await, Ok(()));
    assert_eq!(check(0, bytes - 1).await, Err(Code::StagingLowSpace));
    assert_eq!(check(i64::MAX, 0).await, Err(Code::StagingLowSpace));
    // The attempt and the kept file share their bytes.
    fs::hard_link(root.file("audio.opus"), root.0.join("second")).unwrap();
    assert_eq!(check(0, bytes).await, Ok(()));
}
