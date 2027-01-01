use super::{
    Auth, Result, decode, internal,
    library::audits,
    scan::{probe, walk},
    storage,
};
use axum::{
    body::Body,
    http::{StatusCode, request::Parts},
    response::Response,
};
use cap_std::fs::Dir;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::{collections::HashMap, path::Path, sync::Arc};
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{Scheme, TrackPath},
    response::RequestId,
};

const ROOT: &str = "/api/v1/library/audits";
fn cancel_key(path: &str) -> Option<&str> {
    path.strip_prefix(ROOT)?
        .strip_prefix('/')?
        .strip_suffix("/cancel")
        .filter(|s| !s.is_empty() && !s.contains('/'))
}
pub(super) fn matches(path: &str) -> bool {
    cfg!(unix)
        && std::env::var("YTMDL_RUST_AUDITS").as_deref() == Ok("1")
        && probe::program().is_some()
        && (path == ROOT || cancel_key(path).is_some())
}
fn key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    #[serde(default)]
    mode: String,
}
pub(super) async fn handle(
    auth: &Auth,
    user: &str,
    parts: &Parts,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    if let Some(run) = cancel_key(parts.uri.path()) {
        let updated=sqlx::query("UPDATE library_audit_runs SET status='cancelled',finished_at=now(),error_summary='Audit cancelled by user.' WHERE id=$1 AND status='running'").bind(run).execute(&auth.db).await?;
        if updated.rows_affected() == 1 {
            auth.events.publish(
                run,
                "library_audit_cancelled",
                "cancelled",
                "Library audit cancelled",
            );
        } else if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM library_audit_runs WHERE id=$1)",
        )
        .bind(run)
        .fetch_one(&auth.db)
        .await?
        {
            return Err(AppError::new(Code::FileNotFound, "Audit run not found."));
        }
        return Ok(id.ok(json!({"status":"cancelled"})));
    }
    let request: Start = decode(&parts.headers, body).await?;
    let mode = if request.mode == "deep" {
        "deep"
    } else {
        "quick"
    };
    let root = auth.library_root.clone().ok_or_else(internal)?;
    if !matches!(storage::guard(&root), "verified" | "disabled") {
        return Err(AppError::new(
            Code::StorageGuardMismatch,
            "Speicherkennung stimmt nicht überein.",
        ));
    }
    let db = auth.db.clone();
    let events = auth.events.clone();
    let mut stop = events.stopped();
    let user = user.to_owned();
    // Finish registration and launch even if the initiating client disconnects.
    let response=tokio::spawn(async move{
 let run=key();
 let mut tx=db.begin().await?;
 sqlx::query("LOCK TABLE library_audit_runs IN SHARE ROW EXCLUSIVE MODE").execute(&mut *tx).await?;
 let row=sqlx::query("INSERT INTO library_audit_runs(id,mode,status,created_by) SELECT $1,$2,'running',$3 WHERE NOT EXISTS(SELECT 1 FROM library_audit_runs WHERE status='running') RETURNING *").bind(&run).bind(mode).bind(user).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::new(Code::AlreadyExists,"A library audit is already running."))?;
 let response=audits::run(row)?;
 tx.commit().await?;
 events.publish(&run,"library_audit_started","running",&format!("Library {mode} audit started"));
 tokio::spawn(async move{
 let result=tokio::select!{
 r=execute(&db,&root,&run,mode=="deep")=>r,
 _=stop.wait_for(|x|*x)=>Err(internal()),
 };
 match result{
 Ok(Some(count))=>events.publish(&run,"library_audit_completed","completed",&format!("Library audit completed with {count} findings")),
 Ok(None)=>(),
 Err(_)=>{let _=sqlx::query("UPDATE library_audit_runs SET status='failed',finished_at=now(),error_summary='Library audit interrupted.' WHERE id=$1 AND status='running'").bind(&run).execute(&db).await;}
 }
 });
 Ok::<_,AppError>(response)
 }).await.map_err(|_|internal())??;
    Ok(id.data(StatusCode::ACCEPTED, response))
}
#[derive(Default)]
struct Findings(Vec<Value>);
impl Findings {
    fn add(&mut self, code: &str, severity: &str, path: &str, t: &Value, proof: Value) {
        self.0.push(json!({"id":key(),"code":code,"severity":severity,"path":path,"track":t["id"],"release":t["release_id"],"proof":proof}));
    }
    async fn finish(self, db: &PgPool, run: &str, scanned: i32) -> Result<Option<usize>> {
        let mut tx = db.begin().await?;
        let count = self.0.len();
        let result=sqlx::query("UPDATE library_audit_runs SET status='completed',finished_at=now(),scanned=$2,findings_count=$3 WHERE id=$1 AND status='running'").bind(run).bind(scanned).bind(count as i32).execute(&mut *tx).await?;
        if result.rows_affected() != 1 {
            return Ok(None);
        }
        for batch in self.0.chunks(500) {
            sqlx::query("INSERT INTO library_audit_findings(id,run_id,finding_code,severity,relative_path,track_id,release_id,evidence)
 SELECT id,$1,code,severity,path,track,release,proof FROM jsonb_to_recordset($2::text::jsonb) AS f(id text,code text,severity text,path text,track text,release text,proof jsonb)").bind(run).bind(serde_json::to_string(batch).map_err(|_|internal())?).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(Some(count))
    }
}
fn text<'a>(t: &'a Value, k: &str) -> &'a str {
    t[k].as_str().unwrap_or_default()
}
fn expected(t: &Value, path: &str) -> String {
    relative(t, path, Scheme::Fullwidth)
}
pub(super) fn relative(t: &Value, path: &str, scheme: Scheme) -> String {
    let num = |key: &str| t[key].as_i64().unwrap_or_default() as i32;
    scheme.relative(
        &TrackPath {
            artist: text(t, "credit"),
            album: text(t, "record"),
            year: num("record_year"),
            kind: text(t, "kind"),
            title: text(t, "title"),
            number: num("track_number"),
            disc: num("disc_number"),
            discs: num("disc_total"),
        },
        Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    )
}
async fn execute(db: &PgPool, root: &Arc<Dir>, run: &str, deep: bool) -> Result<Option<usize>> {
    let dir = root.clone();
    let mut disk = tokio::task::spawn_blocking(move || walk(&dir))
        .await
        .map_err(|_| internal())?
        .map_err(|_| internal())?;
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    for path in sqlx::query_scalar::<_, String>("SELECT path FROM track_placements")
        .fetch_all(&mut *tx)
        .await?
    {
        disk.remove(&path);
    }
    let files = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT path,id,track_id FROM files ORDER BY path",
    )
    .fetch_all(&mut *tx)
    .await?;
    let tracks=sqlx::query_scalar::<_,String>("SELECT json_build_object('id',t.id,'release_id',t.release_id,'title',t.title,'album',t.album,'artists',t.artists_json,
 'track_number',t.track_number,'disc_number',t.disc_number,'disc_total',t.disc_total,'year',t.year,'isrc',t.isrc,'duration_ms',t.duration_ms,
 'lyrics',t.lyrics_state,'credit',CASE WHEN r.id IS NULL THEN coalesce(nullif(trim(t.album_artist),''),t.artists_json->>0) ELSE coalesce(nullif(trim(r.album_artist),''),r.artists_json->>0) END,
 'record',coalesce(r.title,nullif(trim(t.album),''),t.title),'record_year',coalesce(r.year,t.year),'kind',coalesce(r.release_type,'album'),
 'sources',(SELECT json_agg(source_id) FROM track_sources WHERE track_id=t.id AND kind='metadata'))::text FROM tracks t LEFT JOIN releases r ON r.id=t.release_id").fetch_all(&mut *tx).await?;
    let releases=sqlx::query("WITH present AS (SELECT t.release_id,count(*) AS n FROM tracks t WHERE EXISTS(SELECT 1 FROM files WHERE track_id=t.id) GROUP BY t.release_id UNION ALL SELECT release_id,count(*) FROM track_placements GROUP BY release_id)
 SELECT r.id,r.title,r.track_count,coalesce(sum(p.n),0)::bigint AS n,r.cover_url,r.year,r.release_type,coalesce(nullif(trim(r.album_artist),''),r.artists_json->>0,'') AS credit FROM releases r LEFT JOIN present p ON p.release_id=r.id GROUP BY r.id").fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let total = (disk.len() + files.len()) as i32;
    let scanned = disk.len() as i32;
    if sqlx::query("UPDATE library_audit_runs SET total=$2 WHERE id=$1 AND status='running'")
        .bind(run)
        .bind(total)
        .execute(db)
        .await?
        .rows_affected()
        == 0
    {
        return Ok(None);
    }
    let mut catalog = HashMap::new();
    for row in tracks {
        let t: Value = serde_json::from_str(&row).map_err(|_| internal())?;
        catalog.insert(text(&t, "id").to_owned(), t);
    }
    let mut found = Findings::default();
    let mut registered = HashMap::new();
    let mut active = HashMap::new();
    for (path, file, track) in &files {
        let t = track
            .as_ref()
            .and_then(|k| catalog.get(k))
            .unwrap_or(&Value::Null);
        registered.insert(path.as_str(), t);
        if !disk.contains_key(path) {
            found.add("FILE_MISSING","error",path,t,json!({"level":"EXACT_CATALOG_ID","expected_path":path,"details":"Database record exists, but physical file is missing from library storage."}));
        } else if let Some(track) = track {
            active.entry(track.as_str()).or_insert((file, path));
        }
        if t.is_null() {
            continue;
        }
        let dest = expected(t, path);
        if dest != *path {
            found.add("PATH_MISMATCH","info",path,t,json!({"level":"EXACT_CATALOG_ID","expected_path":dest,"actual_path":path,"details":"File path differs from current canonical library layout."}));
        }
        let state = text(t, "lyrics");
        if matches!(state, "available_synced" | "available_plain")
            && !["lrc", "txt"]
                .iter()
                .any(|ext| root.is_file(Path::new(path).with_extension(ext)))
        {
            found.add("LYRICS_MISSING","info",path,t,json!({"level":"EXACT_CATALOG_ID","expected_path":Path::new(path).with_extension("lrc"),"details":format!("Lyrics state is {state:?} but no local sidecar file exists.")}));
        }
    }
    for row in releases {
        let count = row.try_get::<i32, _>("track_count")?;
        let n = row.try_get::<i64, _>("n")?;
        let album: &str = row.try_get("title")?;
        let t = json!({"release_id":row.try_get::<&str,_>("id")?,"credit":row.try_get::<&str,_>("credit")?,"record":album,"record_year":row.try_get::<i32,_>("year")?,"kind":row.try_get::<&str,_>("release_type")?});
        if n < i64::from(count) {
            found.add("RELEASE_INCOMPLETE","info",album,&t,json!({"level":"EXACT_CATALOG_ID","details":format!("Release expects {count} tracks but only {n} are present in local library.")}));
        }
        if deep && !row.try_get::<&str, _>("cover_url")?.is_empty() {
            check_cover(root, &t, &mut found);
        }
    }
    let program = probe::program().ok_or_else(internal)?;
    let index = Index::new(&catalog);
    let mut last_update = std::time::Instant::now();
    for (i, (path, stamp)) in disk.into_iter().enumerate() {
        let entry = registered.get(path.as_str()).copied();
        if !deep {
            if entry.is_none() {
                found.add("FILE_UNTRACKED","warning",&path,&Value::Null,json!({"level":"UNKNOWN","actual_path":path,"size_bytes":stamp.2,"details":"Audio file exists on disk with no database registration."}));
            }
            continue;
        }
        if i % 8 == 0 || last_update.elapsed().as_secs() >= 1 {
            let progress = sqlx::query(
                "UPDATE library_audit_runs SET scanned=$2 WHERE id=$1 AND status='running'",
            )
            .bind(run)
            .bind(i as i32)
            .execute(db)
            .await?;
            if progress.rows_affected() == 0 {
                return Ok(None);
            }
            last_update = std::time::Instant::now();
        }
        let result = probe::inspect(root.clone(), path.clone(), &program).await;
        let tagged = matches!(
            Path::new(&path)
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("opus" | "ogg")
        );
        if let Some(t) = entry {
            if let Some((tags, _)) = result {
                if tagged && !t.is_null() {
                    let changes = probe::mismatches(t, &tags);
                    if !changes.is_empty() {
                        found.add("TAG_MISMATCH","warning",&path,t,json!({"level":"EXACT_CATALOG_ID","actual_path":path,"mismatched_tags":changes,"details":format!("Tags on disk diverge from authoritative catalog: {}",changes.join(", "))}));
                    }
                }
            } else {
                found.add("AUDIO_INVALID","error",&path,t,json!({"level":"EXACT_CATALOG_ID","actual_path":path,"size_bytes":stamp.2,"details":"Audio probe failed or file has 0 duration."}));
            }
        } else {
            let mut proof = json!({"level":"UNKNOWN","actual_path":path,"size_bytes":stamp.2,"details":"Audio file exists on disk with no catalog match."});
            let mut matched = &Value::Null;
            let mut code = "FILE_UNTRACKED";
            if let Some((tags, ms)) = result {
                proof["duration_ms"] = json!(ms);
                if tagged && let Some((t, level)) = index.identify(&tags, ms) {
                    matched = t;
                    proof["level"] = json!(level);
                    let title = text(t, "title");
                    if let Some((file, original)) = active.get(text(t, "id")) {
                        code = "LEGACY_DUPLICATE";
                        proof["canonical_file_id"] = json!(file);
                        proof["canonical_path"] = json!(original);
                        proof["details"] = json!(format!(
                            "Legacy file matches catalog track {title:?} which already has a valid canonical file."
                        ));
                    } else {
                        proof["details"] = json!(format!(
                            "Untracked file matches catalog track {title:?} ({level})."
                        ));
                    }
                }
            }
            found.add(code, "warning", &path, matched, proof);
        }
    }
    found.finish(db, run, scanned).await
}

fn check_cover(root: &Dir, t: &Value, found: &mut Findings) {
    let path = Path::new(&expected(t, "track.flac")).with_file_name("cover.jpg");
    if !path.parent().is_some_and(|p| root.is_dir(p)) {
        return;
    }
    let Some(name) = path.to_str() else { return };
    match root.symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => found.add(
            "COVER_MISSING",
            "warning",
            name,
            t,
            json!({"expected_path":name,"details":"Release directory does not contain cover.jpg."}),
        ),
        Ok(m) if m.is_file() => {
            let valid = m.len() <= 16 << 20
                && root
                    .open(&path)
                    .ok()
                    .and_then(|f| {
                        image::ImageReader::new(std::io::BufReader::new(f.into_std()))
                            .with_guessed_format()
                            .ok()?
                            .into_dimensions()
                            .ok()
                    })
                    .is_some();
            if !valid {
                found.add("COVER_INVALID","error",name,t,json!({"actual_path":name,"size_bytes":m.len(),"details":if m.len()==0{"Cover file exists but is 0 bytes."}else{"Cover image cannot be decoded."}}));
            }
        }
        _ => (),
    }
}
// Keep ambiguous identifiers out of automatic repair suggestions.
#[derive(Default)]
struct Index<'a> {
    source: HashMap<&'a str, Option<&'a Value>>,
    isrc: HashMap<&'a str, Option<&'a Value>>,
    names: HashMap<(String, String), Vec<&'a Value>>,
}
impl<'a> Index<'a> {
    fn new(catalog: &'a HashMap<String, Value>) -> Self {
        let mut index = Self::default();
        for t in catalog.values() {
            for s in t["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                index
                    .source
                    .entry(s)
                    .and_modify(|v| {
                        if *v != Some(t) {
                            *v = None
                        }
                    })
                    .or_insert(Some(t));
            }
            let isrc = text(t, "isrc");
            if !isrc.is_empty() {
                index
                    .isrc
                    .entry(isrc)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(t));
            }
            let title = text(t, "title").trim().to_lowercase();
            let artist = t["artists"][0]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            if !title.is_empty() && !artist.is_empty() {
                index.names.entry((title, artist)).or_default().push(t);
            }
        }
        index
    }
    fn identify(&self, tags: &probe::Tags, ms: i64) -> Option<(&'a Value, &'static str)> {
        let source = tags
            .get("source_id")
            .and_then(|s| self.source.get(s.as_str()));
        let isrc = tags.get("isrc").and_then(|s| self.isrc.get(s.as_str()));
        if let (Some(a), Some(b)) = (source, isrc)
            && a != b
        {
            return None;
        }
        if let Some(t) = source.or(isrc) {
            return Some(((*t)?, "EXACT_CATALOG_ID"));
        }
        let key = (
            tags.get("title")?.to_lowercase(),
            tags.get("artist")?.to_lowercase(),
        );
        let mut candidates = self.names.get(&key)?.iter().filter_map(|&t| {
            let d = t["duration_ms"].as_i64()?.abs_diff(ms);
            (d <= 3000).then_some((
                t,
                if d <= 1500 {
                    "STRONG_METADATA"
                } else {
                    "WEAK_METADATA"
                },
            ))
        });
        let first = candidates.next()?;
        candidates.next().is_none().then_some(first)
    }
}

#[test]
fn ambiguous_sources_never_select_a_recording() {
    let catalog = HashMap::from([
        (
            "a".into(),
            json!({"id":"a","sources":["same","unique"],"isrc":"ONE","artists":["Sample"],"title":"Test","duration_ms":10000}),
        ),
        (
            "b".into(),
            json!({"id":"b","sources":["same"],"isrc":"TWO","artists":["Sample"],"title":"Test","duration_ms":11000}),
        ),
    ]);
    let index = Index::new(&catalog);
    let mut tags = probe::Tags::from([("source_id".into(), "same".into())]);
    assert!(index.identify(&tags, 10000).is_none());
    tags.insert("source_id".into(), "unique".into());
    assert_eq!(index.identify(&tags, 10000).unwrap().0["id"], "a");
    tags.insert("isrc".into(), "TWO".into());
    assert!(index.identify(&tags, 10000).is_none());
    let tags = probe::Tags::from([
        ("artist".into(), "Sample".into()),
        ("title".into(), "Test".into()),
    ]);
    assert!(index.identify(&tags, 10000).is_none());
}
