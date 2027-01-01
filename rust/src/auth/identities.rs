//! Online identity upgrade. Use the same session and per-key locks as the
//! catalogue writer. Only change rows that still match the observed fields.
use super::{Auth, Result, internal, store::timestamp};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection};
use std::{sync::Arc, time::Duration};
use tokio::sync::RwLock;
use ytmdl_server::{
    discography::{KeyVerdict, reread},
    matcher::Recording,
};

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub(super) struct Status {
    from_scheme: i32,
    to_scheme: i32,
    state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<String>,
    pending: i64,
    examined: i64,
    rewritten: i64,
    unchanged: i64,
    held: i64,
    deferred: i64,
    remaining: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    holds: Vec<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    last_error: String,
}
#[derive(Default)]
pub(super) struct Progress(RwLock<Status>);
impl Progress {
    pub(super) async fn snapshot(&self) -> Status {
        self.0.read().await.clone()
    }
}
struct Record {
    id: String,
    title: String,
    artists: String,
    identity_key: String,
    release_id: Option<String>,
}
impl Status {
    fn hold(&mut self, row: &Record, reason: &str, collision: Option<(&str, &str)>) {
        self.held += 1;
        if self.holds.len() >= 200 {
            return;
        }
        let render = |s: &str| s.replace('\u{1f}', " | ");
        let mut hold = json!({"track_id":row.id,"step":"unbracketed-remix-title","reason":reason,"key":render(&row.identity_key)});
        if !row.title.is_empty() {
            hold["title"] = json!(row.title)
        }
        if let Some((new, other)) = collision {
            hold["new_key"] = json!(render(new));
            hold["conflicting_track_id"] = json!(other);
        }
        self.holds.push(hold);
    }
    async fn carry(&mut self, conn: &mut PgConnection, row: &Record) -> Result<()> {
        self.examined += 1;
        let Ok(names) = serde_json::from_str::<Option<Vec<String>>>(&row.artists) else {
            self.hold(row, "not_derivable", None);
            return Ok(());
        };
        let recording = Recording {
            artists: names.unwrap_or_default(),
            title: row.title.clone(),
            ..Default::default()
        };
        let target = match reread(&recording, &row.identity_key) {
            KeyVerdict::NotDerivable => {
                self.hold(row, "not_derivable", None);
                return Ok(());
            }
            KeyVerdict::Current => row.identity_key.clone(),
            KeyVerdict::Rewrite(new) => new,
        };
        let mut tx = conn.begin().await?;
        let rewrite = target != row.identity_key;
        if rewrite {
            let mut keys = [&target, &row.identity_key];
            keys.sort();
            for key in keys {
                sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
                    .bind(format!("identity:{key}"))
                    .execute(&mut *tx)
                    .await?;
            }
            let other = sqlx::query_scalar::<_, String>(
                "SELECT id FROM tracks WHERE identity_key=$1 AND id<>$2 ORDER BY id LIMIT 1",
            )
            .bind(&target)
            .bind(&row.id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(other) = other {
                tx.rollback().await?;
                self.hold(row, "collision", Some((&target, &other)));
                return Ok(());
            }
        }
        let count=sqlx::query("UPDATE tracks SET identity_key=$1,identity_scheme=2
 WHERE id=$2 AND identity_scheme=1 AND identity_key=$3 AND title=$4 AND artists_json=$5::text::jsonb AND release_id IS NOT DISTINCT FROM $6")
 .bind(&target).bind(&row.id).bind(&row.identity_key).bind(&row.title).bind(&row.artists).bind(&row.release_id).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        if count == 0 {
            self.deferred += 1
        } else if rewrite {
            self.rewritten += 1
        } else {
            self.unchanged += 1
        }
        Ok(())
    }
    async fn save(&self, conn: &mut PgConnection) -> Result<()> {
        sqlx::query("INSERT INTO settings (key,value,updated_at) VALUES ('catalog.identity_migration',$1,now()) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=now()")
 .bind(serde_json::to_string(self).map_err(|_|internal())?).execute(conn).await?;

        Ok(())
    }
}
async fn run(auth: &Auth) -> Result<bool> {
    let mut conn = auth.db.acquire().await?;
    // Session advisory locks must never return to the shared pool.
    conn.close_on_drop();
    if !sqlx::query_scalar::<_, bool>(
        "SELECT pg_try_advisory_lock(7311402,hashtext(current_schema()))",
    )
    .fetch_one(&mut *conn)
    .await?
    {
        auth.identity.0.write().await.state = "waiting_for_other_process".into();
        return Ok(false);
    }
    let pending = sqlx::query_scalar("SELECT count(*) FROM tracks WHERE identity_scheme<2")
        .fetch_one(&mut *conn)
        .await?;
    let last = auth.identity.snapshot().await;
    if pending == 0 && last.state == "completed" {
        return Ok(true);
    }
    let mut status = Status {
        from_scheme: last.from_scheme,
        to_scheme: 2,
        state: "running".into(),
        pending,
        started_at: Some(timestamp(Utc::now())),
        ..Default::default()
    };
    status.save(&mut conn).await?;
    *auth.identity.0.write().await = status.clone();
    let stop = auth.events.stopped();
    let mut after = None::<String>;
    loop {
        let rows=sqlx::query_as::<_,(String,String,String,String,Option<String>)>("SELECT id,title,artists_json::text AS artists,identity_key,release_id FROM tracks WHERE identity_scheme=1 AND ($1::text IS NULL OR id>$1) ORDER BY id LIMIT 200").bind(&after).fetch_all(&mut *conn).await?;
        if rows.is_empty() {
            break;
        }
        for (id, title, artists, identity_key, release_id) in rows {
            let row = Record {
                id,
                title,
                artists,
                identity_key,
                release_id,
            };
            if *stop.borrow() {
                return Ok(true);
            }
            status.carry(&mut conn, &row).await?;
            after = Some(row.id);
        }
        status.save(&mut conn).await?;
        *auth.identity.0.write().await = status.clone();
    }
    let mut tx = conn.begin().await?;
    status.remaining = sqlx::query_scalar("SELECT count(*) FROM tracks WHERE identity_scheme<2")
        .fetch_one(&mut *tx)
        .await?;
    status.finished_at = Some(timestamp(Utc::now()));
    if status.remaining == 0 {
        sqlx::query("INSERT INTO settings(key,value,updated_at) VALUES('catalog.identity_scheme','2',now()) ON CONFLICT(key) DO UPDATE SET value='2',updated_at=now()").execute(&mut *tx).await?;
        status.state = "completed".into()
    } else {
        status.state = "incomplete".into()
    }
    status.save(&mut tx).await?;
    tx.commit().await?;
    *auth.identity.0.write().await = status;
    Ok(true)
}
pub(crate) async fn start(
    auth: Option<Arc<Auth>>,
) -> std::result::Result<Option<tokio::task::JoinHandle<()>>, &'static str> {
    match std::env::var("YTMDL_RUST_IDENTITIES").as_deref() {
        Ok("0") | Err(std::env::VarError::NotPresent) => return Ok(None),
        Ok("1") => (),
        _ => return Err("invalid identity task mode"),
    }
    let auth = auth.ok_or("identity migration requires an application pool")?;
    let enabled = match std::env::var("MUSICDL_LIBRARY_IDENTITY_MIGRATION").as_deref() {
        Ok("false" | "0") => false,
        Ok("true" | "1") | Err(std::env::VarError::NotPresent) => true,
        _ => return Err("invalid identity migration setting"),
    };
    let (scheme,saved)=sqlx::query_as::<_,(Option<String>,Option<String>)>("SELECT (SELECT value FROM settings WHERE key='catalog.identity_scheme'),(SELECT value FROM settings WHERE key='catalog.identity_migration')").fetch_one(&auth.db).await.map_err(|_|"cannot load identity status")?;
    let applied = scheme
        .as_deref()
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(1);
    if applied > 2 {
        return Err("unsupported catalogue identity scheme");
    }
    let mut status = saved
        .and_then(|s| serde_json::from_str::<Status>(&s).ok())
        .filter(|s| s.to_scheme == 2)
        .unwrap_or_else(|| Status {
            from_scheme: applied,
            to_scheme: 2,
            state: if applied == 2 { "completed" } else { "pending" }.into(),
            ..Default::default()
        });
    if matches!(
        status.state.as_str(),
        "running" | "waiting_for_other_process"
    ) || (status.state == "completed" && applied < 2)
    {
        status.state = "pending".into();
    }
    if !enabled && status.state != "completed" {
        status.state = "disabled".into()
    }
    *auth.identity.0.write().await = status;
    if !enabled {
        return Ok(None);
    }
    let mut stop = auth.events.stopped();
    let mut wait = match std::env::var("YTMDL_IDENTITY_DELAY_SECONDS") {
        Err(std::env::VarError::NotPresent) => 15,
        Ok(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=3600).contains(n))
            .ok_or("invalid identity startup delay")?,
        _ => return Err("invalid identity startup delay"),
    };
    Ok(Some(tokio::spawn(async move {
        loop {
            tokio::select! {
            _=stop.wait_for(|s|*s)=>break,
            _=tokio::time::sleep(Duration::from_secs(wait))=>()
            }
            match run(&auth).await {
                Ok(true) => break,
                Ok(false) => (),
                Err(_) => {
                    let mut status = auth.identity.0.write().await;
                    status.state = "failed".into();
                    status.last_error = "Identity migration interrupted.".into();
                }
            }
            wait = 600;
        }
    })))
}
