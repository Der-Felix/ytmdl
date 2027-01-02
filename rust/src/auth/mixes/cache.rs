//! Personal mixes computed ahead of the visit, one row per account and time zone.
//! Anything wrong with the cache falls back to computing them in the request.
use super::{begin, generate, period, zone};
use crate::auth::{Auth, Result, internal};
use axum::http::Request;
use chrono::{DateTime, NaiveDateTime, TimeDelta, Timelike, Utc};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row};
use std::{
    collections::HashMap,
    env,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Notify, OnceCell, Semaphore};

const TICK: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(600);
// Zones one account can keep warm.
const ZONES: i64 = 4;

/// Never serve a feed from before an exclusion changed or the history was cleared.
macro_rules! privacy {
    () => {
        "hashtextextended(concat(EXISTS(SELECT 1 FROM listening_history WHERE user_id=$1),
        (SELECT string_agg(id,',' ORDER BY id) FROM listening_exclusions WHERE user_id=$1)),0)"
    };
}

pub(in crate::auth) struct Feeds {
    pub enabled: bool,
    /// Feeds computed in requests at the same time. The refresher adds one.
    pub gate: Semaphore,
    wake: Notify,
    zone: OnceCell<String>,
}
impl Feeds {
    pub fn load(standalone: bool) -> Result<Self> {
        Ok(Self {
            enabled: match env::var("YTMDL_RUST_MIXES").as_deref() {
                Ok("1") => true,
                Ok("0") => false,
                Err(env::VarError::NotPresent) => standalone,
                _ => return Err(internal()),
            },
            gate: Semaphore::new(3),
            wake: Notify::new(),
            zone: OnceCell::new(),
        })
    }
    async fn default_zone(&self, db: &PgPool) -> Result<&str> {
        self.zone
            .get_or_try_init(|| async {
                let (parts, ()) = Request::new(()).into_parts();
                zone(&mut *db.acquire().await?, &parts).await
            })
            .await
            .map(String::as_str)
    }
    /// `None` means the request has to compute the mixes itself.
    pub async fn get(&self, db: &PgPool, user: &str, requested: &str) -> Option<Vec<Value>> {
        if !self.enabled {
            return None;
        }
        self.read(db, user, requested.trim())
            .await
            .unwrap_or_else(|_| {
                eprintln!("mix cache unavailable");
                None
            })
    }
    async fn read(&self, db: &PgPool, user: &str, requested: &str) -> Result<Option<Vec<Value>>> {
        let tz = if requested.is_empty() {
            self.default_zone(db).await?
        } else {
            requested
        };
        let row: Option<(String, String, NaiveDateTime, bool)> = sqlx::query_as(concat!(
            "SELECT feed,slot,now() AT TIME ZONE time_zone,requested_at<now()-interval '1 day'
            FROM mix_feeds WHERE user_id=$1 AND time_zone=$2 AND feed IS NOT NULL AND privacy=",
            privacy!()
        ))
        .bind(user)
        .bind(tz)
        .fetch_optional(db)
        .await?;
        let Some((feed, made, clock, touch)) = row else {
            return Ok(None);
        };
        if made != slot(clock) {
            return Ok(None);
        }
        if touch {
            self.request(db, user, tz).await?;
        }
        let feed: Vec<Value> = serde_json::from_str(&feed).map_err(|_| internal())?;
        // A new library fills up quickly, so look again instead of showing nothing.
        Ok(Some(feed).filter(|f| !f.is_empty()))
    }
    async fn request(&self, db: &PgPool, user: &str, tz: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO mix_feeds(user_id,time_zone) VALUES($1,$2)
            ON CONFLICT(user_id,time_zone) DO UPDATE SET requested_at=now()",
        )
        .bind(user)
        .bind(tz)
        .execute(db)
        .await?;
        Ok(())
    }
    /// Have the refresher compute the full feed soon.
    pub async fn ask(&self, db: &PgPool, user: &str, tz: &str) {
        match self.request(db, user, tz).await {
            Ok(()) => self.wake.notify_one(),
            Err(_) => eprintln!("mix cache unavailable"),
        }
    }
}

fn slot(clock: NaiveDateTime) -> String {
    format!("{}|{}", clock.date(), period(clock.hour()))
}

/// What a feed depends on, read in the transaction that computes it.
pub(super) struct Mark {
    now: DateTime<Utc>,
    clock: NaiveDateTime,
    privacy: i64,
    taste: i64,
    library: i64,
}
impl Mark {
    pub async fn read(conn: &mut PgConnection, user: &str, tz: &str) -> Result<Self> {
        let (now, clock, privacy, taste, library) = sqlx::query_as(concat!(
            "SELECT now(),now() AT TIME ZONE $2,",
            privacy!(),
            ",hashtextextended(concat_ws('|',
            (SELECT concat(count(*),',',sum(play_count),',',max(last_played_at)) FROM listening_history WHERE user_id=$1),
            (SELECT concat(count(*),',',sum(hashtextextended(track_id,0))) FROM favorite_tracks WHERE user_id=$1),
            (SELECT concat(count(*),',',sum(skip_count),',',max(last_skipped_at)) FROM track_skips WHERE user_id=$1)),0),
            COALESCE((SELECT max(xid) FROM library_changes),0)"
        ))
        .bind(user)
        .bind(tz)
        .fetch_one(conn)
        .await?;
        Ok(Self {
            now,
            clock,
            privacy,
            taste,
            library,
        })
    }
    pub async fn store(&self, db: &PgPool, user: &str, tz: &str, feed: &[Value]) -> Result<()> {
        // A slower, older computation must not replace a newer one.
        sqlx::query(
            "INSERT INTO mix_feeds(user_id,time_zone,feed,slot,privacy,taste,library,computed_at)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)
            ON CONFLICT(user_id,time_zone) DO UPDATE SET feed=EXCLUDED.feed,slot=EXCLUDED.slot,
            privacy=EXCLUDED.privacy,taste=EXCLUDED.taste,library=EXCLUDED.library,computed_at=EXCLUDED.computed_at
            WHERE mix_feeds.computed_at IS NULL OR mix_feeds.computed_at<=EXCLUDED.computed_at",
        )
        .bind(user)
        .bind(tz)
        .bind(serde_json::to_string(feed).map_err(|_| internal())?)
        .bind(slot(self.clock))
        .bind(self.privacy)
        .bind(self.taste)
        .bind(self.library)
        .bind(self.now)
        .execute(db)
        .await?;
        Ok(())
    }
}

struct Entry {
    user_id: String,
    time_zone: String,
    slot: String,
    privacy: i64,
    taste: i64,
    library: i64,
    computed_at: Option<DateTime<Utc>>,
}
impl Entry {
    fn due(&self, mark: &Mark, started: DateTime<Utc>) -> bool {
        let Some(computed) = self.computed_at else {
            return true;
        };
        let age = mark.now - computed;
        self.slot != slot(mark.clock)
            || self.privacy != mark.privacy
            // An update can change how mixes are made.
            || computed < started
            || (self.taste != mark.taste && age > TimeDelta::minutes(10))
            // Downloads change the library all the time.
            || (self.library != mark.library && age > TimeDelta::minutes(30))
            || age > TimeDelta::hours(6)
    }
}

async fn refresh(db: &PgPool, entry: &Entry, started: DateTime<Utc>) -> Result<()> {
    let (user, tz) = (&entry.user_id, &entry.time_zone);
    let mut tx = begin(db).await?;
    // Nobody waits for this one, so a large library may take longer than a request.
    sqlx::query("SET LOCAL statement_timeout='60s'")
        .execute(&mut *tx)
        .await?;
    let mark = Mark::read(&mut tx, user, tz).await?;
    if !entry.due(&mark, started) {
        return Ok(());
    }
    let feed = generate(&mut tx, user, tz, "", false).await?;
    tx.commit().await?;
    mark.store(db, user, tz, &feed).await
}

/// One feed after the other, for every account that is signed in somewhere.
async fn pass(
    auth: &Auth,
    started: DateTime<Utc>,
    failed: &mut HashMap<(String, String), Instant>,
) -> Result<()> {
    let db = &auth.db;
    sqlx::query(
        "DELETE FROM mix_feeds m USING (SELECT user_id,time_zone,requested_at,
        row_number() OVER(PARTITION BY user_id ORDER BY requested_at DESC,time_zone) AS n FROM mix_feeds) r
        WHERE m.user_id=r.user_id AND m.time_zone=r.time_zone AND m.requested_at=r.requested_at
        AND (r.n>$1 OR r.requested_at<now()-interval '30 days')",
    )
    .bind(ZONES)
    .execute(db)
    .await?;
    let rows = sqlx::query(
        "SELECT u.id,COALESCE(m.time_zone,$1),COALESCE(m.slot,''),
        COALESCE(m.privacy,0),COALESCE(m.taste,0),COALESCE(m.library,0),m.computed_at
        FROM users u LEFT JOIN mix_feeds m ON m.user_id=u.id
        WHERE u.enabled AND EXISTS(SELECT 1 FROM sessions s WHERE s.user_id=u.id
            AND s.expires_at>now() AND s.last_seen_at>now()-interval '168 hours')
        ORDER BY m.computed_at NULLS FIRST,u.id",
    )
    .bind(auth.mixes.default_zone(db).await?)
    .fetch_all(db)
    .await?;
    failed.retain(|_, at| at.elapsed() < RETRY);
    for row in rows {
        let entry = Entry {
            user_id: row.try_get(0)?,
            time_zone: row.try_get(1)?,
            slot: row.try_get(2)?,
            privacy: row.try_get(3)?,
            taste: row.try_get(4)?,
            library: row.try_get(5)?,
            computed_at: row.try_get(6)?,
        };
        let key = (entry.user_id.clone(), entry.time_zone.clone());
        if !failed.contains_key(&key) && refresh(db, &entry, started).await.is_err() {
            eprintln!("mix refresh failed");
            failed.insert(key, Instant::now());
        }
    }
    Ok(())
}

pub(crate) fn start(auth: Option<Arc<Auth>>) -> Option<tokio::task::JoinHandle<()>> {
    let auth = auth.filter(|a| a.mixes.enabled)?;
    let mut stop = auth.events.stopped();
    Some(tokio::spawn(async move {
        let started = Utc::now();
        let mut failed = HashMap::new();
        loop {
            tokio::select! {
                _=stop.wait_for(|s|*s)=>break,
                result=pass(&auth,started,&mut failed)=>if result.is_err() {
                    eprintln!("mix refresh interrupted");
                }
            }
            tokio::select! {
                _=stop.wait_for(|s|*s)=>break,
                _=async {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    let _=tokio::time::timeout(TICK,auth.mixes.wake.notified()).await;
                }=>()
            }
        }
    }))
}

#[test]
fn refreshes_when_the_source_changed_but_not_all_the_time() {
    let now: DateTime<Utc> = "2027-01-02T11:30:00Z".parse().unwrap();
    let mark = Mark {
        now,
        clock: now.naive_utc(),
        privacy: 1,
        taste: 1,
        library: 1,
    };
    let started = now - TimeDelta::days(1);
    // (minutes old, slot, privacy, taste, library)
    let due = |age, made: &str, privacy, taste, library| {
        Entry {
            user_id: "a".into(),
            time_zone: "UTC".into(),
            slot: made.into(),
            privacy,
            taste,
            library,
            computed_at: Some(now - TimeDelta::minutes(age)),
        }
        .due(&mark, started)
    };
    let today = "2027-01-02|1";
    assert_eq!(slot(mark.clock), today);
    assert!(!due(5, today, 1, 1, 1));
    assert!(due(5, "2027-01-02|0", 1, 1, 1));
    assert!(due(5, "2027-01-01|1", 1, 1, 1));
    assert!(due(0, today, 2, 1, 1));
    assert!(!due(5, today, 1, 2, 2) && due(11, today, 1, 2, 1));
    assert!(!due(11, today, 1, 1, 2) && due(31, today, 1, 1, 2));
    assert!(due(361, today, 1, 1, 1));
    assert!(due(60 * 24 + 1, today, 1, 1, 1));
}
