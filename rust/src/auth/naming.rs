//! Only migrate exact legacy names. A persistent journal covers the gap
//! between linking files, updating their database path, and unlinking sources.
use super::{
    Auth, Result,
    audit::relative,
    internal,
    repairs::evidence,
    storage,
    store::timestamp,
    stream,
    trash::restore::{destination, same},
};
use cap_std::fs::Dir;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::sync::RwLock;
use ytmdl_server::{
    apperr::{AppError, Code},
    layout::{Scheme, disambiguate},
};

const JOURNAL: &str = "library.naming_migration.journal";
const STATUS: &str = "library.naming_migration";
const MARKER: &str = "library.naming_scheme";
#[derive(Default)]
pub(super) struct Progress(RwLock<Value>);
impl Progress {
    pub(super) async fn snapshot(&self) -> Value {
        self.0.read().await.clone()
    }
}
#[derive(Serialize, Deserialize)]
struct Journal {
    file_id: String,
    track_id: String,
    from: String,
    to: String,
    sha256: String,
    size: u64,
}
struct Move {
    file: String,
    track: String,
    from: String,
    to: String,
    fallback: Option<String>,
}
fn conflict() -> AppError {
    AppError::new(Code::Conflict, "Dateinamen müssen überprüft werden.")
}
fn missing() -> AppError {
    AppError::new(
        Code::StorageUnavailable,
        "Bibliothek für Umbenennung nicht verfügbar.",
    )
}
async fn setting(conn: &mut PgConnection, key: &str, v: &str) -> Result<()> {
    sqlx::query("INSERT INTO settings (key,value,updated_at) VALUES ($1,$2,now()) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=now()")
 .bind(key).bind(v).execute(conn).await?;
    Ok(())
}
fn initial() -> Value {
    json!({"state":"pending","from_scheme":1,"to_scheme":2,"planned":0,"moved":0,"skipped":0,"folders_removed":0,"extras_carried":0})
}
fn add(status: &mut Value, key: &str) {
    status[key] = json!(status[key].as_u64().unwrap_or(0) + 1)
}
fn skip(status: &mut Value, from: &str, to: &str, reason: &str) {
    add(status, "skipped");
    if status["skipped"].as_u64().unwrap_or(0) <= 200
        && let Some(o) = status.as_object_mut()
        && let Some(skips) = o.entry("skips").or_insert_with(|| json!([])).as_array_mut()
    {
        skips.push(json!({"path":from,"target":to,"reason":reason}));
    }
}
async fn publish(conn: &mut PgConnection, auth: &Auth, status: &Value) -> Result<()> {
    setting(conn, STATUS, &status.to_string()).await?;
    *auth.naming.0.write().await = status.clone();
    Ok(())
}
fn parent(p: &str) -> Result<&str> {
    p.rsplit_once('/').map(|s| s.0).ok_or_else(conflict)
}
fn valid(path: &str) -> bool {
    !path.split('/').any(|p| {
        matches!(p, "" | "." | "..") || p.starts_with(".ytmdl-") || p.starts_with(".ytdm-")
    }) && stream::mime(Path::new(path)).is_some()
}
fn suffix(path: &str, suffix: &str) -> Option<String> {
    let (base, ext) = path.rsplit_once('.')?;
    let (dir, name) = base.rsplit_once('/')?;
    let n = name.floor_char_boundary(120usize.saturating_sub(suffix.len() + ext.len() + 1));
    Some(format!("{dir}/{}{suffix}.{ext}", &name[..n]))
}
fn plan(t: Value) -> Option<Move> {
    let from = t["path"].as_str()?;
    if !valid(from) {
        return None;
    }
    let old = relative(&t, from, Scheme::Legacy);
    let mut to = relative(&t, from, Scheme::Fullwidth);
    let fallback = if old == from {
        let (folder, name) = to.rsplit_once('/')?;
        let other = disambiguate(name, t["provider"].as_str()?, t["source"].as_str()?);
        (other != name).then(|| format!("{folder}/{other}"))
    } else {
        let (_, part) = from.rsplit_once(" [source-")?;
        let hash = part.split_once("].")?.0;
        if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let tag = format!(" [source-{hash}]");
        if suffix(&old, &tag)? != from {
            return None;
        }
        to = suffix(&to, &tag)?;
        None
    };
    if from == to {
        return None;
    }
    Some(Move {
        file: t["file"].as_str()?.into(),
        track: t["id"].as_str()?.into(),
        from: from.into(),
        to,
        fallback,
    })
}
async fn plans(conn: &mut PgConnection) -> Result<Vec<Move>> {
    let rows=sqlx::query_scalar::<_,String>("SELECT json_build_object('id',t.id,'file',f.id,'path',f.path,'provider',f.source_provider,'source',f.source_id,
 'title',t.title,'track_number',t.track_number,'disc_number',t.disc_number,'disc_total',t.disc_total,
 'credit',CASE WHEN r.id IS NULL THEN coalesce(nullif(trim(t.album_artist),''),t.artists_json->>0) ELSE coalesce(nullif(trim(r.album_artist),''),r.artists_json->>0) END,
 'record',coalesce(r.title,nullif(trim(t.album),''),t.title),'record_year',coalesce(r.year,t.year),'kind',coalesce(r.release_type,'album'))::text
 FROM files f JOIN tracks t ON f.track_id=t.id LEFT JOIN releases r ON t.release_id=r.id ORDER BY f.path").fetch_all(conn).await?;
    let mut moves = Vec::new();
    for row in rows {
        if let Some(m) = plan(serde_json::from_str(&row).map_err(|_| internal())?) {
            moves.push(m)
        }
    }
    Ok(moves)
}
fn regular(dir: &Dir, name: &str) -> Result<bool> {
    match dir.symlink_metadata(name) {
        Ok(m) if m.is_file() => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        _ => Err(conflict()),
    }
}
fn names(name: &str) -> Result<Vec<String>> {
    let mut files = vec![name.to_owned()];
    for ext in ["txt", "lrc"] {
        files.push(
            Path::new(name)
                .with_extension(ext)
                .to_str()
                .ok_or_else(conflict)?
                .to_owned(),
        );
    }
    Ok(files)
}
struct Pair {
    src: Dir,
    dst: Dir,
    a: Vec<String>,
    b: Vec<String>,
}
impl Pair {
    fn open(root: &Dir, from: &str, to: &str) -> Result<Self> {
        if from == to || !valid(from) || !valid(to) {
            return Err(conflict());
        }
        let (src, a) = destination(root, from)?;
        let (dst, b) = destination(root, to)?;
        Ok(Self {
            src,
            dst,
            a: names(&a)?,
            b: names(&b)?,
        })
    }
    fn link(&self) -> Result<()> {
        for (a, b) in self.a.iter().zip(&self.b) {
            if regular(&self.src, a)? {
                if !regular(&self.dst, b)? {
                    self.src
                        .hard_link(a, &self.dst, b)
                        .map_err(|_| conflict())?
                }
                if !same(&self.src, a, &self.dst, b) {
                    return Err(conflict());
                }
            }
        }
        Ok(())
    }
    fn cleanup(&self) -> Result<()> {
        for (a, b) in self.a.iter().zip(&self.b).rev() {
            if regular(&self.src, a)? {
                if !same(&self.src, a, &self.dst, b) {
                    return Err(conflict());
                }
                self.src.remove_file(a).map_err(|_| missing())?;
            }
        }
        Ok(())
    }
}
async fn digest(root: &Arc<Dir>, path: &str) -> Result<String> {
    let dir = root.clone();
    let p = path.to_owned();
    tokio::task::spawn_blocking(move || evidence(&dir, Path::new(&p)))
        .await
        .map_err(|_| internal())?
        .map_err(|_| missing())?
        .ok_or_else(missing)
}
async fn apply(conn: &mut PgConnection, root: &Arc<Dir>, j: &Journal) -> Result<()> {
    if j.from.split('/').count() != 3 || j.to.split('/').count() != 3 || j.sha256.len() != 64 {
        return Err(conflict());
    }
    let pair = Pair::open(root, &j.from, &j.to)?;
    let mut tx = conn.begin().await?;
    let path = sqlx::query_scalar::<_, String>(
        "SELECT path FROM files WHERE id=$1 AND track_id=$2 FOR UPDATE",
    )
    .bind(&j.file_id)
    .bind(&j.track_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(conflict)?;
    if path != j.from && path != j.to {
        return Err(conflict());
    }
    if shared(&mut tx, &j.file_id, &j.from, &j.to).await? {
        return Err(conflict());
    }
    let verify = if regular(&pair.src, &pair.a[0])? {
        &j.from
    } else {
        &j.to
    };
    if digest(root, verify).await? != j.sha256
        || !root
            .symlink_metadata(verify)
            .is_ok_and(|m| m.len() == j.size)
    {
        return Err(conflict());
    }
    pair.link()?;
    if digest(root, &j.to).await? != j.sha256 {
        return Err(conflict());
    }
    if path != j.to {
        sqlx::query("UPDATE files SET path=$1,updated_at=now() WHERE id=$2")
            .bind(&j.to)
            .bind(&j.file_id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE pg_temp.naming_paths SET stem=regexp_replace($1::text,'[.][^./]*$',''),folder=$2 WHERE id=$3")
        .bind(&j.to).bind(parent(&j.to)?).bind(&j.file_id).execute(&mut *tx).await?;
    tx.commit().await?;
    pair.cleanup()?;
    setting(conn, JOURNAL, "").await
}
async fn shared(conn: &mut PgConnection, file: &str, from: &str, to: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_temp.naming_paths
        WHERE id IS DISTINCT FROM $1 AND stem IN (regexp_replace($2::text,'[.][^./]*$',''),regexp_replace($3::text,'[.][^./]*$','')))
        OR EXISTS(SELECT 1 FROM files WHERE id<>$1 AND path IN ($2,$3))
        OR EXISTS(SELECT 1 FROM track_placements WHERE path IN ($2,$3))")
        .bind(file).bind(from).bind(to).fetch_one(conn).await?)
}
async fn move_one(
    conn: &mut PgConnection,
    root: &Arc<Dir>,
    m: &Move,
) -> Result<std::result::Result<String, &'static str>> {
    if !root.is_file(&m.from) {
        return Ok(Err("source_missing"));
    }
    let mut target = &m.to;
    if root.exists(target) {
        if let Some(other) = &m.fallback
            && sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path=$1 AND track_id<>$2)",
            )
            .bind(target)
            .bind(&m.track)
            .fetch_one(&mut *conn)
            .await?
        {
            target = other
        } else {
            return Ok(Err("target_exists"));
        }
    }
    if shared(conn, &m.file, &m.from, target).await? {
        return Ok(Err("folder_shared"));
    }
    let Ok(pair) = Pair::open(root, &m.from, target) else {
        return Ok(Err("outside_library"));
    };
    for name in &pair.b {
        if !matches!(regular(&pair.dst, name), Ok(false)) {
            return Ok(Err("target_exists"));
        }
    }
    for name in &pair.a {
        if regular(&pair.src, name).is_err() {
            return Ok(Err("outside_library"));
        }
    }
    let j = Journal {
        file_id: m.file.clone(),
        track_id: m.track.clone(),
        from: m.from.clone(),
        to: target.clone(),
        sha256: digest(root, &m.from).await?,
        size: root.symlink_metadata(&m.from).map_err(|_| missing())?.len(),
    };
    setting(
        conn,
        JOURNAL,
        &serde_json::to_string(&j).map_err(|_| internal())?,
    )
    .await?;
    apply(conn, root, &j).await?;
    Ok(Ok(target.clone()))
}

type Folders = BTreeMap<String, BTreeSet<String>>;
fn record(folders: &mut Folders, from: &str, to: &str) -> Result<()> {
    let old = parent(from)?;
    let new = parent(to)?;
    if old != new {
        folders.entry(old.into()).or_default().insert(new.into());
    }
    Ok(())
}
async fn extras(
    conn: &mut PgConnection,
    root: &Dir,
    folders: Folders,
    status: &mut Value,
) -> Result<()> {
    for (old, targets) in folders {
        if targets.len() != 1 {
            skip(status, &old, "", "folder_shared");
            continue;
        }
        let new = targets.first().ok_or_else(internal)?;
        if sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM pg_temp.naming_paths WHERE folder=$1)",
        )
        .bind(&old)
        .fetch_one(&mut *conn)
        .await?
        {
            skip(status, &old, new, "folder_shared");
            continue;
        }
        let (src, _) = destination(root, &format!("{old}/cover.jpg"))?;
        let (dst, _) = destination(root, &format!("{new}/cover.jpg"))?;
        let mut extras = Vec::new();
        let mut blocked = false;
        for entry in src.entries().map_err(|_| missing())? {
            let entry = entry.map_err(|_| missing())?;
            let Ok(name) = entry.file_name().into_string() else {
                blocked = true;
                break;
            };
            if name.starts_with('.')
                || !entry.file_type().is_ok_and(|f| f.is_file())
                || stream::mime(Path::new(&name)).is_some()
            {
                blocked = true;
                break;
            }
            extras.push(name)
        }
        if blocked {
            skip(status, &old, new, "folder_shared");
            continue;
        }
        for name in extras {
            if !same(&src, &name, &dst, &name) && src.hard_link(&name, &dst, &name).is_err() {
                skip(
                    status,
                    &format!("{old}/{name}"),
                    &format!("{new}/{name}"),
                    "extra_not_carried",
                );
                continue;
            }
            if same(&src, &name, &dst, &name) {
                src.remove_file(&name).map_err(|_| missing())?;
                add(status, "extras_carried")
            }
        }
        if root.remove_dir(&old).is_ok() {
            add(status, "folders_removed")
        }
    }
    Ok(())
}

async fn migrate(
    auth: &Auth,
    root: &Arc<Dir>,
    conn: &mut PgConnection,
    status: &mut Value,
) -> Result<()> {
    storage::check(root.clone()).await?;
    storage::probe(root).map_err(|_| missing())?;
    // The dedicated connection owns the inventory for this run. Index it once
    // instead of scanning the entire library for every possible shared sidecar.
    sqlx::query("CREATE TEMP TABLE naming_paths AS SELECT id,regexp_replace(path,'[.][^./]*$','') AS stem,regexp_replace(path,'/[^/]+$','') AS folder FROM (SELECT id,path FROM files UNION ALL SELECT NULL::text,path FROM track_placements) p")
        .execute(&mut *conn).await?;
    for statement in [
        "CREATE INDEX ON naming_paths(stem)",
        "CREATE INDEX ON naming_paths(folder)",
        "CREATE INDEX ON naming_paths(id)",
        "ANALYZE naming_paths",
    ] {
        sqlx::query(statement).execute(&mut *conn).await?;
    }
    let mut folders = Folders::new();
    if let Some(raw) = sqlx::query_scalar::<_, String>(
        "SELECT value FROM settings WHERE key=$1 AND trim(value)<>''",
    )
    .bind(JOURNAL)
    .fetch_optional(&mut *conn)
    .await?
    {
        let j: Journal = serde_json::from_str(&raw).map_err(|_| conflict())?;
        apply(conn, root, &j).await?;
        record(&mut folders, &j.from, &j.to)?;
        add(status, "moved");
    }
    let moves = plans(conn).await?;
    status["planned"] = json!(moves.len() + status["moved"].as_u64().unwrap_or_default() as usize);
    if !moves.is_empty() && !moves.iter().any(|m| root.is_file(&m.from)) {
        return Err(missing());
    }
    publish(conn, auth, status).await?;
    let mut deferred = Vec::new();
    let mut sources = moves
        .iter()
        .map(|m| m.from.as_str())
        .collect::<BTreeSet<_>>();
    let stop = auth.events.stopped();
    for pass in 0..2 {
        let current = if pass == 0 {
            moves.iter().collect::<Vec<_>>()
        } else {
            std::mem::take(&mut deferred)
        };
        for m in current {
            if *stop.borrow() {
                return Err(missing());
            }
            if pass == 0 && sources.contains(m.to.as_str()) {
                deferred.push(m);
                continue;
            }
            storage::check(root.clone()).await?;
            match move_one(conn, root, m).await? {
                Ok(target) => {
                    add(status, "moved");
                    record(&mut folders, &m.from, &target)?;
                }
                Err(reason) => skip(status, &m.from, &m.to, reason),
            }
            sources.remove(m.from.as_str());
            *auth.naming.0.write().await = status.clone();
        }
    }
    extras(conn, root, folders, status).await?;
    status["finished_at"] = json!(timestamp(Utc::now()));
    if status["skipped"] == 0 {
        status["state"] = json!("completed");
        setting(conn, MARKER, "2").await?;
    } else {
        status["state"] = json!("incomplete");
    }
    Ok(())
}

async fn run(auth: &Auth, root: &Arc<Dir>) -> Result<bool> {
    let mut conn = auth.db.acquire().await?;
    conn.close_on_drop();
    if !sqlx::query_scalar::<_, bool>(
        "SELECT pg_try_advisory_lock(7311403,hashtext(current_schema()))",
    )
    .fetch_one(&mut *conn)
    .await?
    {
        return Ok(false);
    }
    let mut status = initial();
    status["state"] = json!("running");
    status["started_at"] = json!(timestamp(Utc::now()));
    match migrate(auth, root, &mut conn, &mut status).await {
        Ok(()) => {
            publish(&mut conn, auth, &status).await?;
            Ok(true)
        }
        Err(e) => {
            let wait = e.code.is_storage_wait();
            status["state"] = json!(if wait {
                "waiting_for_storage"
            } else {
                "failed"
            });
            status["last_error"] = json!(e.message);
            publish(&mut conn, auth, &status).await?;
            Ok(!wait)
        }
    }
}
pub(crate) async fn start(
    auth: Option<Arc<Auth>>,
) -> std::result::Result<Option<tokio::task::JoinHandle<()>>, &'static str> {
    match std::env::var("YTMDL_RUST_NAMING").as_deref() {
        Ok("0") | Err(std::env::VarError::NotPresent) => return Ok(None),
        Ok("1") if cfg!(unix) => (),
        _ => return Err("invalid naming migration mode"),
    }
    let auth = auth.ok_or("naming migration requires an application pool")?;
    let root = auth
        .library_root
        .clone()
        .ok_or("naming migration requires a library root")?;
    let enabled = match std::env::var("MUSICDL_LIBRARY_AUTO_RENAME").as_deref() {
        Ok("false" | "0") => false,
        Ok("true" | "1") | Err(std::env::VarError::NotPresent) => true,
        _ => return Err("invalid naming migration setting"),
    };
    let (scheme,saved)=sqlx::query_as::<_,(Option<String>,Option<String>)>("SELECT (SELECT value FROM settings WHERE key=$1),(SELECT value FROM settings WHERE key=$2)").bind(MARKER).bind(STATUS).fetch_one(&auth.db).await.map_err(|_|"cannot load naming status")?;
    let mut status = saved
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|s| s["to_scheme"] == 2)
        .unwrap_or_else(initial);
    let completed = match scheme.as_deref() {
        Some("2") => true,
        None | Some("1") => false,
        _ => return Err("unsupported library naming scheme"),
    };
    if completed {
        status["state"] = json!("completed")
    } else if !enabled {
        status["state"] = json!("disabled")
    } else if status["state"] == "running" || status["state"] == "completed" {
        status["state"] = json!("pending")
    }
    *auth.naming.0.write().await = status;
    if completed || !enabled {
        return Ok(None);
    }
    let mut stop = auth.events.stopped();
    let mut wait = match std::env::var("YTMDL_NAMING_DELAY_SECONDS") {
        Err(std::env::VarError::NotPresent) => 15,
        Ok(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=3600).contains(n))
            .ok_or("invalid naming startup delay")?,
        _ => return Err("invalid naming startup delay"),
    };
    Ok(Some(tokio::spawn(async move {
        loop {
            tokio::select! {
            _=stop.wait_for(|s|*s)=>break,
            _=tokio::time::sleep(Duration::from_secs(wait))=>()
            }
            match run(&auth, &root).await {
                Ok(true) => break,
                Ok(false) => (),
                Err(_) => {
                    let mut status = auth.naming.0.write().await;
                    status["state"] = json!("failed");
                    status["last_error"] = json!("Naming migration interrupted.");
                }
            }
            wait = 600;
        }
    })))
}
