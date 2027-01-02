use super::{Auth, Result, library::search::fold, storage, stream};
use cap_std::fs::Dir;
use chrono::{DateTime, Utc};
use std::{sync::Arc, time::Duration};
use ytmdl_server::apperr::{AppError, Code};

pub(super) fn plain(text: &str, synced: bool) -> String {
    let mut value = if synced {
        text.lines()
            .filter_map(|line| {
                let mut rest = line.trim();
                while let Some((_stamp, body)) =
                    rest.strip_prefix('[').and_then(|s| s.split_once(']'))
                {
                    rest = body.trim()
                }
                (!rest.is_empty()).then_some(rest)
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        text.trim().to_owned()
    };
    value.retain(|c| c != '\0');
    value.truncate(value.floor_char_boundary(64 << 10));
    value
}

async fn batch(auth: &Auth, root: &Arc<Dir>) -> Result<usize> {
    if !matches!(storage::guard(root), "disabled" | "verified") {
        return Err(AppError::new(
            Code::StorageGuardMismatch,
            "Speicherkennung stimmt nicht überein.",
        ));
    }
    let candidates=sqlx::query_as::<_,(String,Option<DateTime<Utc>>)>(
 "SELECT t.id,t.lyrics_checked_at FROM tracks t LEFT JOIN track_lyrics_search s ON s.track_id=t.id
 WHERE t.lyrics_state IN ('available_synced','available_plain')
 AND (s.track_id IS NULL OR s.source_checked_at IS DISTINCT FROM t.lyrics_checked_at) ORDER BY t.id LIMIT 200"
 ).fetch_all(&auth.db).await?;
    for (key, checked) in &candidates {
        let body = match stream::read_lyrics(&auth.db, root, key).await {
            Ok(Some((_, text, synced))) => plain(&text, synced),
            Ok(None) => String::new(),
            Err(e) if e.code == Code::FileNotFound => String::new(),
            Err(e) => return Err(e),
        };
        let normalized = fold(&body).0;
        // A simultaneous refresh or removal takes precedence over a stale read.
        sqlx::query("INSERT INTO track_lyrics_search(track_id,body,document,source_checked_at,indexed_at)
 SELECT id,$2::text,to_tsvector('simple',$3::text),lyrics_checked_at,now() FROM tracks
 WHERE id=$1 AND lyrics_state IN ('available_synced','available_plain') AND lyrics_checked_at IS NOT DISTINCT FROM $4::timestamptz FOR SHARE
 ON CONFLICT(track_id) DO UPDATE SET body=EXCLUDED.body,document=EXCLUDED.document,source_checked_at=EXCLUDED.source_checked_at,indexed_at=now()")
 .bind(key).bind(body).bind(normalized).bind(checked).execute(&auth.db).await?;
    }
    if candidates.len() < 200 {
        sqlx::query("DELETE FROM track_lyrics_search s USING tracks t WHERE t.id=s.track_id AND t.lyrics_state NOT IN('available_synced','available_plain')").execute(&auth.db).await?;
    }
    Ok(candidates.len())
}
pub(crate) fn start(
    auth: Option<Arc<Auth>>,
) -> std::result::Result<Option<tokio::task::JoinHandle<()>>, &'static str> {
    match std::env::var("YTMDL_RUST_LYRICS_INDEX").as_deref() {
        Ok("0") | Err(std::env::VarError::NotPresent) => return Ok(None),
        Ok("1") => (),
        _ => return Err("invalid lyrics index mode"),
    }
    let auth = auth.ok_or("lyrics index requires an application pool")?;
    let root = auth
        .library_root
        .clone()
        .ok_or("lyrics index requires a library root")?;
    let mut stop = auth.events.stopped();
    let mut delay = match std::env::var("YTMDL_LYRICS_INDEX_DELAY_SECONDS") {
        Err(std::env::VarError::NotPresent) => 45,
        Ok(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=3600).contains(n))
            .ok_or("invalid lyrics index startup delay")?,
        _ => return Err("invalid lyrics index startup delay"),
    };
    Ok(Some(tokio::spawn(async move {
        loop {
            tokio::select! {
            _=stop.wait_for(|s|*s)=>break,
            _=tokio::time::sleep(Duration::from_secs(delay))=>()
            }
            tokio::select! {
            _=stop.wait_for(|s|*s)=>break,
            result=tokio::time::timeout(Duration::from_secs(300),batch(&auth,&root))=>{
            delay=match result{
            Ok(Ok(200))=>2,
            Ok(Ok(_))=>600,
            _=>{eprintln!("lyrics index pass interrupted");600}
            }
            }
            }
        }
    })))
}
#[test]
fn strips_multiple_stamps_and_bounds_unicode() {
    assert_eq!(
        plain(
            "[ar:Fixture]\n[00:02.30][00:03.34] one\n[broken\n two ",
            true
        ),
        "one\n[broken\ntwo"
    );
    assert_eq!(plain("[label] test\0", false), "[label] test");
    assert_eq!(plain(&"測".repeat(22000), false).len(), 65535);
}
