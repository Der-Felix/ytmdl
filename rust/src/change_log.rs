//! Keep logical catalogue transaction numbers monotone after a restore.
use sqlx::PgPool;
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

pub async fn start(db: &PgPool) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE library_sync_state SET xid_offset=greatest(xid_offset,
        greatest(horizon,purged_before,(SELECT coalesce(max(xid),0)+1 FROM library_changes))
        - pg_current_xact_id()::text::bigint)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO library_sync_starts(mark) SELECT mark FROM library_sync_state")
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
pub async fn tidy(db: &PgPool) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("WITH latest AS (
        SELECT kind,id,max(xid) AS xid FROM library_changes GROUP BY kind,id HAVING count(*)>1
    ) DELETE FROM library_changes c USING latest l WHERE c.kind=l.kind AND c.id=l.id AND c.xid<l.xid")
        .execute(&mut *tx).await?;
    sqlx::query("WITH expired AS (
        DELETE FROM library_changes WHERE changed_at<now()-interval '2160 hours' RETURNING xid
    ) UPDATE library_sync_state SET purged_before=greatest(purged_before,(SELECT max(xid)+1 FROM expired))
      WHERE EXISTS(SELECT 1 FROM expired)").execute(&mut *tx).await?;
    sqlx::query("DELETE FROM library_sync_starts s WHERE EXISTS (
        SELECT 1 FROM library_sync_starts n WHERE n.id>s.id AND n.started_at<now()-interval '2160 hours')")
        .execute(&mut *tx).await?;
    tx.commit().await
}
pub async fn maintain(db: PgPool, stop: tokio::sync::oneshot::Receiver<()>) {
    let mut ticks = interval_at(
        Instant::now() + Duration::from_secs(300),
        Duration::from_secs(3600),
    );
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut previous = None;
    tokio::pin!(stop);
    loop {
        tokio::select! {_=&mut stop=>return,_=ticks.tick()=>{}}
        if let Ok((oldest,next))=sqlx::query_as::<_,(i64,i64)>("SELECT pg_snapshot_xmin(s)::text::bigint,pg_snapshot_xmax(s)::text::bigint FROM pg_current_snapshot() s").fetch_one(&db).await{
            if previous==Some(oldest)&&oldest<next{eprintln!("A long-lived transaction is delaying catalogue sync.");}
            previous=Some(oldest);
        }
        if tidy(&db).await.is_err() {
            eprintln!("Catalogue change retention failed. Will retry next hour.");
        }
    }
}
