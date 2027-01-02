use super::{super::storage::tests::Temp, *};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::{fs, sync::atomic::Ordering};
use tokio::time::{sleep, timeout};

const SHORT: Duration = Duration::from_millis(30);

fn fixture(id: &str, status: Status) -> Session {
    Session {
        id: id.into(),
        family: FAMILY.into(),
        cookie_ref: format!("managed://cookies/{id}"),
        enabled: true,
        health: Health {
            status,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn setup(sessions: &[Session], config: Config, db: Option<PgPool>) -> (Temp, Arc<Pool>) {
    let temp = Temp::new();
    for session in sessions {
        fs::write(temp.0.join(format!("{}.cookies.txt", session.id)), "x").unwrap();
    }
    let storage = Arc::new(Storage::open(&temp.0, None, &[]).unwrap());
    let pool = Pool::new(config, storage, db);
    for session in sessions {
        pool.sync(session, false);
    }
    (temp, pool)
}
fn healthy(ids: &[&str]) -> (Temp, Arc<Pool>) {
    let sessions: Vec<_> = ids.iter().map(|i| fixture(i, Status::Healthy)).collect();
    setup(&sessions, fast(), None)
}
fn fast() -> Config {
    Config {
        session_rate: 1000.0,
        family_rate: 1000.0,
        ..Default::default()
    }
}
/// Every write fails at once. Nothing listens below the missing directory.
fn offline() -> PgPool {
    PgPoolOptions::new()
        .acquire_timeout(SHORT)
        .connect_lazy_with(PgConnectOptions::new().socket("/nonexistent-ytmdl-test"))
}
fn error(code: Code) -> AppError {
    AppError::new(code, "fixture")
}
fn advance(pool: &Pool, seconds: i64) {
    pool.skew.fetch_add(seconds, Ordering::Relaxed);
}
fn minutes(pool: &Pool, id: &str) -> i64 {
    let until = pool.health(id).unwrap().cooldown.unwrap();
    ((until - pool.now()).as_seconds_f64() / 60.0).round() as i64
}
fn pause(pool: &Pool) -> f64 {
    lock(&pool.state)
        .pause(pool.now())
        .map_or(0.0, |d| d.as_secs_f64())
}

#[tokio::test]
async fn selection_order_and_probe_limits() {
    let mut used = fixture("a", Status::Healthy);
    used.health.last_used = Some(Utc::now() - TimeDelta::hours(1));
    let sessions = [
        used,
        fixture("c", Status::Healthy),
        fixture("b", Status::Healthy),
        fixture("d", Status::AuthFailed),
    ];
    let config = Config {
        leases: 2,
        ..fast()
    };
    let (_temp, pool) = setup(&sessions, config, None);
    assert_eq!(pool.worker_capacity(), Some(6));
    let mut leases = Vec::new();
    for _ in 0..6 {
        leases.push(pool.acquire().await.unwrap());
    }
    let order: Vec<_> = leases.iter().map(Lease::id).collect();
    assert_eq!(order, ["b", "c", "a", "b", "c", "a"]);
    assert!(leases[0].cookie().ends_with("b.cookies.txt"));
    assert_eq!(pool.availability(), Availability::Busy);

    // Unproven sessions get one lease whatever the configured limit is.
    let (_temp, pool) = setup(
        &[fixture("u", Status::Unknown)],
        Config {
            leases: 3,
            ..fast()
        },
        None,
    );
    let lease = pool.acquire().await.unwrap();
    assert!(timeout(SHORT, pool.acquire()).await.is_err());
    drop(lease);
    assert_eq!(pool.health("u").unwrap().status, Status::Unknown);
    let config = Config {
        allow_unknown: false,
        ..fast()
    };
    let (_temp, pool) = setup(&[fixture("u", Status::Unknown)], config, None);
    assert_eq!(pool.availability(), Availability::Unusable);
    let err = pool.acquire().await.err().unwrap();
    assert_eq!(err.retry_after(), Some(RETRY));
    let mut off = fixture("u", Status::Healthy);
    off.enabled = false;
    pool.sync(&off, false);
    assert_eq!(pool.worker_capacity(), None);
    assert_eq!(
        pool.acquire().await.err().unwrap().code,
        Code::SessionNotFound
    );
}

#[tokio::test]
async fn session_cooldowns_escalate_and_expire() {
    let (_temp, pool) = healthy(&["a"]);
    for expected in [1, 2, 5, 15, 30, 60, 60] {
        pool.record("a", Err(&error(Code::SessionRateLimited)));
        assert_eq!(minutes(&pool, "a"), expected);
    }
    // Earlier failures of another kind do not make a first challenge a repeat.
    for expected in [24, 72, 72] {
        pool.record("a", Err(&error(Code::SessionBotChallenge)));
        assert_eq!(minutes(&pool, "a"), expected * 60);
    }
    let err = pool.acquire().await.err().unwrap();
    assert_eq!(err.code, Code::SessionUnavailable);
    assert!(err.retry_after().unwrap() > Duration::from_secs(71 * 3600));
    advance(&pool, 72 * 3600);
    let lease = pool.acquire().await.unwrap();
    assert!(timeout(SHORT, pool.acquire()).await.is_err());
    let mut recovered = pool.recovered.subscribe();
    lease.release(Ok(()));
    assert!(recovered.has_changed().unwrap());
    recovered.mark_unchanged();
    let health = pool.health("a").unwrap();
    assert_eq!((health.status, health.failures), (Status::Healthy, 0));
    assert!(health.cooldown.is_none() && health.reason.is_empty());
    pool.record("a", Ok(()));
    assert!(!recovered.has_changed().unwrap(), "steady state woke jobs");

    pool.record("a", Err(&error(Code::SessionAuthFailed)));
    advance(&pool, 365 * 86400);
    assert_eq!(pool.availability(), Availability::Unusable);
    let row = fixture("a", Status::Unknown);
    pool.sync(&row, false);
    assert_eq!(pool.health("a").unwrap().status, Status::AuthFailed);
    pool.sync(&row, true);
    let health = pool.health("a").unwrap();
    assert_eq!(health.status, Status::Unknown);
    assert!(health.last_failure.is_some() && !health.reason.is_empty());
}

#[tokio::test]
async fn failures_stay_in_their_scope() {
    let (_temp, pool) = healthy(&["a", "b"]);
    for code in [
        Code::TrackNotFound,
        Code::MediaAgeRestricted,
        Code::MediaVerifyFailed,
        Code::ToolUnavailable,
        Code::Internal,
        Code::SessionUnavailable,
    ] {
        pool.acquire().await.unwrap().release(Err(&error(code)));
    }
    assert!(!pool.cooling());
    let failures = |id| pool.health(id).unwrap().failures;
    assert_eq!((failures("a"), failures("b")), (0, 0));

    let lease = pool.acquire().await.unwrap();
    pool.record("a", Err(&error(Code::ProviderUnavailable)));
    assert_eq!(pause(&pool).round(), 60.0);
    assert_eq!(pool.health("a").unwrap().status, Status::Healthy);
    assert_eq!(pool.worker_capacity(), Some(0));
    for err in [
        pool.acquire().await.err().unwrap(),
        lease.execution().await.err().unwrap(),
    ] {
        assert_eq!(err.code, Code::SessionUnavailable);
        assert!(err.retry_after().unwrap() > Duration::from_secs(50));
    }
    // A download that already has its source still finishes.
    assert!(pool.execution("a").await.unwrap().is_some());
    lease.release(Ok(()));
    assert!(!pool.cooling());
}

#[tokio::test]
async fn family_pause_escalates() {
    let limited = error(Code::ProviderRateLimited);
    let (_temp, pool) = healthy(&["a"]);
    for step in [120.0, 240.0, 360.0, 360.0] {
        pool.record("a", Err(&limited));
        let length = pause(&pool);
        assert!((step * 0.899..=step * 1.1).contains(&length), "{length}");
        pool.record("a", Err(&limited));
        pool.record("a", Err(&error(Code::ProviderUnavailable)));
        assert!(pause(&pool) >= length - 1.0);
        advance(&pool, 400);
    }
    assert_eq!(lock(&pool.state).strikes, 4);
    drop(pool.acquire().await.unwrap());
    pool.record("a", Err(&error(Code::TrackNotFound)));
    assert_eq!(lock(&pool.state).strikes, 4);
    advance(&pool, 31 * 60);
    pool.record("a", Err(&limited));
    assert!(pause(&pool) <= 132.0, "quiet period kept the escalation");
    pool.record("a", Ok(()));
    assert_eq!(lock(&pool.state).strikes, 0);
}

#[tokio::test]
async fn waiters_are_never_lost() {
    let (_temp, pool) = healthy(&["a"]);
    let lease = pool.acquire().await.unwrap();
    let spawn = |pool: &Arc<Pool>| {
        let pool = pool.clone();
        tokio::spawn(async move { pool.acquire().await })
    };
    let (first, second) = (spawn(&pool), spawn(&pool));
    let other = pool.clone();
    let excluded = tokio::spawn(async move {
        let ids = HashSet::from(["a".to_owned()]);
        other.acquire_excluding(&ids).await.unwrap().is_none()
    });
    assert!(timeout(SHORT, excluded).await.unwrap().unwrap());
    sleep(SHORT).await;
    first.abort();
    drop(lease);
    let lease = timeout(SHORT * 10, second).await.unwrap().unwrap().unwrap();

    // The last session becoming unusable releases everyone with a retry time.
    let waiting = [spawn(&pool), spawn(&pool), spawn(&pool)];
    sleep(SHORT).await;
    lease.release(Err(&error(Code::SessionBotChallenge)));
    for task in waiting {
        let result = timeout(SHORT * 10, task).await.unwrap().unwrap();
        assert_eq!(result.err().unwrap().code, Code::SessionUnavailable);
    }

    let (_temp, pool) = healthy(&["a", "b"]);
    let (a, b) = (pool.acquire().await.unwrap(), pool.acquire().await.unwrap());
    let other = pool.clone();
    let alternate = tokio::spawn(async move {
        let ids = HashSet::from(["a".to_owned()]);
        other.acquire_excluding(&ids).await.unwrap().unwrap()
    });
    sleep(SHORT).await;
    drop(a);
    sleep(SHORT).await;
    assert!(!alternate.is_finished());
    drop(b);
    let alternate = timeout(SHORT * 10, alternate).await.unwrap().unwrap();
    assert_eq!(alternate.id(), "b");
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_leases_stay_exclusive() {
    let (_temp, pool) = healthy(&["a", "b", "c"]);
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..200 {
        let pool = pool.clone();
        tasks.spawn(async move {
            let Ok(lease) = timeout(Duration::from_millis(i % 7 + 1), pool.acquire()).await else {
                return;
            };
            let lease = lease.unwrap();
            assert!(lock(&pool.state).entries.iter().all(|e| e.leases <= 1));
            tokio::task::yield_now().await;
            if i % 2 == 0 {
                lease.release(Ok(()));
            }
        });
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    assert!(lock(&pool.state).entries.iter().all(|e| e.leases == 0));
    for _ in 0..3 {
        std::mem::forget(timeout(SHORT, pool.acquire()).await.unwrap().unwrap());
    }
}

#[tokio::test]
async fn processes_and_changes_exclude_each_other() {
    let (_temp, pool) = healthy(&["a", "b"]);
    let run = pool.execution("a").await.unwrap().unwrap();
    assert!(pool.in_use("a") && pool.claim("a").is_err());
    assert!(timeout(SHORT, pool.execution("a")).await.is_err());
    assert!(pool.execution("b").await.unwrap().is_some());
    drop(run);
    let retained = pool.retain("a").unwrap();
    assert!(pool.claim("a").is_err());
    drop(retained);
    let lease = pool.acquire().await.unwrap();
    assert!(pool.claim(lease.id()).is_err());
    drop(lease);
    let claim = pool.claim("a").unwrap();
    assert!(claim.is_some() && pool.claim("a").is_err());
    assert!(timeout(SHORT, pool.execution("a")).await.is_err());
    drop(claim);
    assert!(!pool.in_use("a"));
    assert!(pool.claim("missing").unwrap().is_none());
    assert!(pool.cookie("a").is_some() && pool.cookie("missing").is_none());
}

#[tokio::test]
async fn unsaved_health_is_reported_until_resolved() {
    let sessions = [fixture("a", Status::Healthy), fixture("b", Status::Healthy)];
    let (temp, pool) = setup(&sessions, fast(), Some(offline()));
    let stale = pool.acquire().await.unwrap();
    assert_eq!(stale.id(), "a");
    let ticket = pool.record("a", Err(&error(Code::SessionAuthFailed)));
    assert!(ticket > 0);
    pool.stored(ticket).await;
    assert!(pool.flush().await.is_err());
    assert!(pool.flush().await.is_err(), "reading cleared the failure");
    pool.remove("a");
    pool.flush().await.unwrap();

    // The open lease outlives its session and a new one under the same id.
    fs::write(temp.0.join("a.cookies.txt"), "x").unwrap();
    pool.sync(&fixture("a", Status::Healthy), false);
    stale.release(Err(&error(Code::SessionAuthFailed)));
    assert_eq!(pool.health("a").unwrap().status, Status::Healthy);
    pool.flush().await.unwrap();

    // Removal while the write is running leaves no failure behind.
    pool.record("b", Err(&error(Code::SessionRateLimited)));
    tokio::task::yield_now().await;
    pool.remove("b");
    pool.flush().await.unwrap();

    // A steady success is written at most once a minute.
    assert!(pool.record("a", Ok(())) > 0);
    assert_eq!(pool.record("a", Ok(())), 0);
    advance(&pool, 61);
    assert!(pool.record("a", Ok(())) > 0);
    assert!(pool.close(Duration::from_secs(5)).await.is_err());
    assert_eq!(pool.record("a", Err(&error(Code::SessionAuthFailed))), 0);
    assert_eq!(pool.health("a").unwrap().status, Status::AuthFailed);
}
