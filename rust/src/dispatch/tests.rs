//! Queue behaviour against a disposable PostgreSQL. tests/dispatch_flow.py
//! provides it. The executor is synthetic and touches neither files nor network.
use super::*;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::sync::atomic::AtomicUsize;
use tokio::time::{Instant, sleep, timeout};

type Act = Box<dyn Fn(ItemRun) -> Work<'static, Result<Outcome>> + Send + Sync>;
struct Fake {
    act: Act,
    /// Tracks per target ID. Missing targets fail.
    plans: HashMap<&'static str, usize>,
    health: Mutex<Health>,
    started: Mutex<Vec<String>>,
    discarded: Mutex<Vec<String>>,
    staged: Vec<String>,
    active: AtomicUsize,
    peak: AtomicUsize,
}
impl Fake {
    fn new(act: Act) -> Self {
        Self {
            act,
            plans: HashMap::from([("one", 1), ("three", 3), ("none", 0)]),
            health: Mutex::new(Health {
                library: true,
                offline_staging: false,
                staging_space: true,
            }),
            started: Default::default(),
            discarded: Default::default(),
            staged: vec![],
            active: Default::default(),
            peak: Default::default(),
        }
    }
    fn started(&self) -> Vec<String> {
        lock(&self.started).clone()
    }
}
impl Executor for Fake {
    fn providers(&self) -> Providers {
        Providers {
            metadata: vec!["deezer".into()],
            media: vec!["ytmusic".into()],
        }
    }
    fn resolve(self: Arc<Self>, run: ResolveRun) -> Work<'static, Result<Plan>> {
        Box::pin(async move {
            run.progress(Status::ResolvingReleases, 0, 1).await?;
            if run.job.target_id == "hang" {
                std::future::pending::<()>().await;
            }
            let n = *self
                .plans
                .get(run.job.target_id.as_str())
                .ok_or_else(|| AppError::new(Code::ReleaseNotFound, "Synthetic"))?;
            let tracks = (0..n).map(|i| PlannedTrack {
                track: json!({"title":format!("Track {i}"),"artists":["Fixture"]}),
                label: format!("{}-{i}", run.job.id),
            });
            Ok(Plan {
                label: Some("Resolved".into()),
                tracks: tracks.collect(),
            })
        })
    }
    fn execute(self: Arc<Self>, run: ItemRun) -> Work<'static, Result<Outcome>> {
        lock(&self.started).push(run.item.label.clone());
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        Box::pin(async move {
            let result = (self.act)(run).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            result
        })
    }
    fn health(&self) -> Work<'_, Health> {
        Box::pin(async { *lock(&self.health) })
    }
    fn staged_items(&self) -> Work<'_, Vec<String>> {
        Box::pin(async { self.staged.clone() })
    }
    fn discard(&self, items: Vec<String>) -> Work<'_, ()> {
        Box::pin(async move { lock(&self.discarded).extend(items) })
    }
}

fn act<F, W>(f: F) -> Act
where
    F: Fn(ItemRun) -> W + Send + Sync + 'static,
    W: Future<Output = Result<Outcome>> + Send + 'static,
{
    Box::new(move |run| Box::pin(f(run)))
}
async fn download(run: &ItemRun) -> Result<Outcome> {
    run.matching().await?;
    run.downloading("ytmusic", "media", "https://example.invalid/", 95.0)
        .await?;
    run.verified("ytmusic").await?;
    let _permit = run.finalizing().await?;
    Ok(Outcome::Completed {
        track_id: "fixture".into(),
        file_id: "file".into(),
    })
}
async fn until_cancelled(run: &ItemRun) -> Result<Outcome> {
    run.matching().await?;
    run.cancelled().await;
    Err(AppError::new(Code::DownloadFailed, "interrupted"))
}

async fn database(name: &str) -> PgPool {
    let socket = std::env::var("YTMDL_DISPATCH_SOCKET").expect("run tests/dispatch_flow.py");
    assert!(socket.starts_with("/tmp/ytmdl-dispatch."));
    let options = PgConnectOptions::new_without_pgpass().socket(socket);
    let admin = PgPool::connect_with(options.clone().database("postgres"))
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE DATABASE {name} TEMPLATE fixture"
    )))
    .execute(&admin)
    .await
    .unwrap();
    admin.close().await;
    PgPoolOptions::new()
        .max_connections(8)
        .connect_with(options.database(name))
        .await
        .unwrap()
}
async fn sql(db: &PgPool, query: &'static str) {
    sqlx::raw_sql(query).execute(db).await.unwrap();
}
async fn text(db: &PgPool, query: &'static str) -> String {
    sqlx::query_scalar::<_, Option<String>>(query)
        .fetch_one(db)
        .await
        .unwrap()
        .unwrap_or_default()
}
/// Item states of a job in order, for example `completed,pending`.
async fn items(db: &PgPool, job: &str) -> String {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT string_agg(status,',' ORDER BY position) FROM job_items WHERE job_id=$1",
    )
    .bind(job)
    .fetch_one(db)
    .await
    .unwrap()
    .unwrap_or_default()
}
async fn status(db: &PgPool, job: &str) -> String {
    store::job(db, job)
        .await
        .unwrap()
        .unwrap()
        .status
        .as_str()
        .into()
}
macro_rules! eventually {
    ($value:expr, $expected:expr) => {{
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            let value = $value;
            if value == $expected {
                break;
            }
            assert!(
                Instant::now() < end,
                "{} stayed {value:?}",
                stringify!($value)
            );
            sleep(Duration::from_millis(20)).await;
        }
    }};
}
/// Queue a job the way the API does: row and notification in one transaction.
async fn enqueue(db: &PgPool, id: &str, target: &str, priority: i32) {
    let mut tx = db.begin().await.unwrap();
    sqlx::query("INSERT INTO jobs(id,type,status,target_id,media_provider,priority,created_at,updated_at) VALUES($1,'release','queued',$2,'ytmusic',$3,clock_timestamp(),now())")
        .bind(id).bind(target).bind(priority).execute(&mut *tx).await.unwrap();
    notify(&mut tx, json!({"id":id,"created":true})).await;
    tx.commit().await.unwrap();
}
async fn notify(conn: &mut sqlx::PgConnection, change: Value) {
    sqlx::query("SELECT pg_notify('ytmdl_job_controls',$1)")
        .bind(change.to_string())
        .execute(conn)
        .await
        .unwrap();
}
async fn set(db: &PgPool, key: &str, value: &str) {
    sqlx::query("WITH s AS (INSERT INTO settings(key,value,updated_at) VALUES($1,$2,now()) ON CONFLICT(key) DO UPDATE SET value=excluded.value RETURNING 1) SELECT pg_notify('ytmdl_settings_changed','') FROM s")
        .bind(key).bind(value).execute(db).await.unwrap();
}
/// The writes of auth::jobs::cancel.
async fn cancel(db: &PgPool, id: &str) {
    let mut tx = db.begin().await.unwrap();
    for query in [
        "UPDATE jobs SET status='cancelled',finished_at=now() WHERE id=$1",
        "UPDATE job_items SET status='cancelled',finished_at=now() WHERE job_id=$1 AND status NOT IN('completed','failed','skipped')",
    ] {
        sqlx::query(query).bind(id).execute(&mut *tx).await.unwrap();
    }
    notify(&mut tx, json!({"id":id,"cancel":true})).await;
    tx.commit().await.unwrap();
}
fn options(db: &PgPool, fake: &Arc<Fake>) -> Options {
    Options {
        db: db.clone(),
        executor: fake.clone(),
        cooldowns: Default::default(),
        settings: Settings::default(),
        track_timeout: Duration::from_secs(30),
    }
}
async fn start(db: &PgPool, fake: &Arc<Fake>) -> Arc<Dispatcher> {
    Dispatcher::start(options(db, fake)).await.unwrap()
}
async fn stop(dispatcher: &Dispatcher) {
    timeout(Duration::from_secs(10), dispatcher.stop())
        .await
        .expect("stop hangs");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn startup_recovers_interrupted_work() {
    let db = database("recovery").await;
    sql(&db, "INSERT INTO jobs(id,type,status,target_id,paused,total,created_at,updated_at) VALUES
        ('broken','release','downloading','x',false,3,now(),now()),
        ('lost','release','resolving_tracks','one',false,0,now(),now()),
        ('held','release','queued','one',true,0,now(),now()),
        ('done','release','completed','x',false,1,now(),now());
        INSERT INTO job_items(id,job_id,position,status,track_json,label,attempts,staged_sha256,next_retry_at,created_at,updated_at) VALUES
        ('b0','broken',0,'completed','{}','b0',1,'',NULL,now(),now()),
        ('b1','broken',1,'downloading','{}','b1',2,'abc',NULL,now(),now()),
        ('b2','broken',2,'retry_wait','{}','b2',3,'',now()+interval '1 hour',now(),now()),
        ('d0','done',0,'failed','{}','d0',5,'',NULL,now(),now())").await;
    let mut fake = Fake::new(act(|run| async move {
        if run.item.id == "b1" {
            assert_eq!(
                (run.item.attempts, run.item.staged_sha256.as_str()),
                (2, "abc")
            );
        }
        download(&run).await
    }));
    fake.staged = ["b0", "b1", "b2", "d0", "unknown"].map(Into::into).into();
    let fake = Arc::new(fake);
    let dispatcher = start(&db, &fake).await;
    let mut pruned = lock(&fake.discarded)[..2].to_vec();
    pruned.sort();
    assert_eq!(pruned, ["b0", "d0"]);
    eventually!(items(&db, "broken").await, "completed,completed,retry_wait");
    eventually!(status(&db, "lost").await, "completed");
    eventually!(status(&db, "broken").await, "retry_wait");
    assert_eq!(status(&db, "held").await, "queued");
    assert_eq!(
        text(&db, "SELECT attempts::text FROM job_items WHERE id='b2'").await,
        "3"
    );
    // The API admits changes only while the listener holds its lock.
    assert_eq!(text(&db, "SELECT count(*)::text FROM pg_locks WHERE database=(SELECT oid FROM pg_database WHERE datname=current_database()) AND locktype='advisory' AND classid=192701 AND objid=1 AND mode='ShareLock'").await, "1");
    // A second dispatcher would run the same items.
    let Err(err) = Dispatcher::start(options(&db, &fake)).await else {
        panic!("two dispatchers on one queue")
    };
    assert_eq!(err.code, Code::Conflict);
    // Resuming discovers the tracks recovery left alone.
    sql(&db, r#"UPDATE jobs SET paused=false WHERE id='held'; SELECT pg_notify('ytmdl_job_controls','{"id":"held","pause":true}')"#).await;
    eventually!(status(&db, "held").await, "completed");
    stop(&dispatcher).await;
    assert_eq!(
        text(
            &db,
            "SELECT count(*)::text FROM pg_locks WHERE database=(SELECT oid FROM pg_database WHERE datname=current_database()) AND locktype='advisory'"
        )
        .await,
        "0"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn priority_fairness_and_settings() {
    let db = database("priority").await;
    set(&db, "queue.paused", "true").await;
    set(&db, "downloads.max_workers", "1").await;
    let fake = Arc::new(Fake::new(act(|run| async move {
        sleep(Duration::from_millis(60)).await;
        download(&run).await
    })));
    let dispatcher = start(&db, &fake).await;
    let mut events = dispatcher.events();
    enqueue(&db, "low", "three", 0).await;
    enqueue(&db, "high", "three", 2).await;
    enqueue(&db, "late", "one", 1).await;
    for job in ["low", "high", "late"] {
        eventually!(status(&db, job).await, "matching");
    }
    assert_eq!(dispatcher.snapshot().await["paused"], true);
    sql(&db, r#"UPDATE jobs SET priority=3 WHERE id='late'; SELECT pg_notify('ytmdl_job_controls','{"id":"late","priority":true}')"#).await;
    sleep(Duration::from_millis(200)).await;
    assert!(fake.started().is_empty());
    set(&db, "queue.paused", "false").await;
    for job in ["low", "high", "late"] {
        eventually!(status(&db, job).await, "completed");
    }
    assert_eq!(
        fake.started(),
        [
            "late-0", "high-0", "high-1", "high-2", "low-0", "low-1", "low-2"
        ]
    );
    assert_eq!(fake.peak.load(Ordering::SeqCst), 1);
    assert_eq!(
        text(
            &db,
            "SELECT label||total||completed FROM jobs WHERE id='low'"
        )
        .await,
        "Resolved33"
    );
    let mut names = Vec::new();
    while let Ok(event) = events.try_recv() {
        assert_eq!(event.data["job_id"], event.job.as_str());
        names.push(event.name);
    }
    for name in [
        "job.created",
        "job.priority_changed",
        "job.status",
        "job.item",
        "job.completed",
    ] {
        assert!(names.contains(&name), "{name}");
    }

    // With two workers a second job is not starved by the first.
    set(&db, "queue.paused", "true").await;
    set(&db, "downloads.max_workers", "2").await;
    lock(&fake.started).clear();
    enqueue(&db, "a", "three", 3).await;
    enqueue(&db, "b", "three", 0).await;
    eventually!(status(&db, "b").await, "matching");
    set(&db, "queue.paused", "false").await;
    eventually!(status(&db, "b").await, "completed");
    let mut first = fake.started()[..2].to_vec();
    first.sort();
    assert_eq!(first, ["a-0", "b-0"]);
    assert_eq!(fake.peak.load(Ordering::SeqCst), 2);
    stop(&dispatcher).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn cancel_and_pause_reach_running_work() {
    let db = database("cancel").await;
    let fake = Arc::new(Fake::new(act(
        |run| async move { until_cancelled(&run).await },
    )));
    let dispatcher = start(&db, &fake).await;
    enqueue(&db, "job", "three", 2).await;
    eventually!(items(&db, "job").await, "matching,matching,pending");
    assert_eq!(
        dispatcher.snapshot().await["current"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // A paused job starts nothing new and keeps what is running.
    sql(&db, r#"UPDATE jobs SET paused=true WHERE id='job'; SELECT pg_notify('ytmdl_job_controls','{"id":"job","pause":true}')"#).await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.active.load(Ordering::SeqCst), 2);
    cancel(&db, "job").await;
    eventually!(fake.active.load(Ordering::SeqCst), 0);
    eventually!(lock(&fake.discarded).len() >= 3, true);
    eventually!(dispatcher.snapshot().await["current"].clone(), json!([]));
    assert_eq!(items(&db, "job").await, "cancelled,cancelled,cancelled");
    assert_eq!(status(&db, "job").await, "cancelled");
    assert_eq!(fake.started().len(), 2);
    // Catalogue lookups stop as well and free the resolver.
    enqueue(&db, "lookup", "hang", 2).await;
    eventually!(status(&db, "lookup").await, "resolving_releases");
    cancel(&db, "lookup").await;
    enqueue(&db, "missing", "unknown", 2).await;
    enqueue(&db, "empty", "none", 2).await;
    eventually!(status(&db, "missing").await, "failed");
    eventually!(status(&db, "empty").await, "completed");
    assert_eq!(
        text(&db, "SELECT error_code FROM jobs WHERE id='missing'").await,
        "RELEASE_NOT_FOUND"
    );
    assert_eq!(status(&db, "lookup").await, "cancelled");
    stop(&dispatcher).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn retries_are_bounded() {
    let db = database("retry").await;
    let fake = Arc::new(Fake::new(act(|run| async move {
        match run.item.position {
            0 => {
                run.matching().await?;
                Err(AppError::new(Code::DownloadFailed, "Synthetic"))
            }
            1 => panic!("synthetic executor crash"),
            _ => until_cancelled(&run).await,
        }
    })));
    let mut options = options(&db, &fake);
    options.track_timeout = Duration::from_millis(100);
    let dispatcher = Dispatcher::start(options).await.unwrap();
    enqueue(&db, "job", "three", 2).await;
    eventually!(items(&db, "job").await, "retry_wait,failed,retry_wait");
    assert_eq!(
        text(&db, "SELECT string_agg(error_code||attempts||(next_retry_at>now()),',' ORDER BY position) FROM job_items WHERE position<>1").await,
        "DOWNLOAD_FAILED1true,TRACK_TIMEOUT1true"
    );
    sql(
        &db,
        r#"UPDATE job_items SET attempts=4,next_retry_at=now() WHERE position=0;
        UPDATE job_items SET status='skipped' WHERE position=2;
        SELECT pg_notify('ytmdl_job_controls','{"wake":true}')"#,
    )
    .await;
    eventually!(status(&db, "job").await, "failed");
    assert_eq!(
        text(&db, "SELECT error_code||failed||skipped FROM jobs").await,
        "DOWNLOAD_FAILED21"
    );
    assert_eq!(
        text(&db, "SELECT attempts::text FROM job_items WHERE position=0").await,
        "5"
    );
    // The writes of auth::jobs::retry for one item.
    sql(
        &db,
        r#"UPDATE job_items SET status='pending',attempts=0,next_retry_at=NULL WHERE position=0;
        UPDATE jobs SET status='queued',finished_at=NULL;
        SELECT pg_notify('ytmdl_job_controls','{"id":"job","retry":true}')"#,
    )
    .await;
    eventually!(items(&db, "job").await, "retry_wait,failed,skipped");
    stop(&dispatcher).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn provider_block_pauses_without_spending_attempts() {
    let db = database("blocked").await;
    let open = Arc::new(AtomicBool::new(false));
    let seen = open.clone();
    let fake = Arc::new(Fake::new(act(move |run| {
        let open = seen.load(Ordering::SeqCst);
        async move {
            if open {
                sleep(Duration::from_millis(300)).await;
                return download(&run).await;
            }
            run.matching().await?;
            Err(AppError::new(Code::SessionBotChallenge, "Synthetic"))
        }
    })));
    let dispatcher = start(&db, &fake).await;
    enqueue(&db, "job", "three", 2).await;
    eventually!(items(&db, "job").await.contains("retry_wait"), true);
    eventually!(fake.active.load(Ordering::SeqCst), 0);
    sleep(Duration::from_millis(200)).await;
    assert!(fake.started().len() <= 2);
    assert_eq!(
        text(&db, "SELECT sum(attempts)::text FROM job_items").await,
        "0"
    );
    let state = dispatcher.snapshot().await;
    assert_eq!(state["provider_pauses"][0]["phase"], "paused");
    assert_eq!(
        state["provider_pauses"][0]["reason_code"],
        "SESSION_BOT_CHALLENGE"
    );
    assert!(
        state["pause_text"]
            .as_str()
            .unwrap()
            .starts_with("YouTube pausiert bis ")
    );
    assert!(dispatcher.cooldowns.remaining("youtube").is_some());

    // One probe first. Its verified download opens the family for the rest.
    open.store(true, Ordering::SeqCst);
    lock(&fake.started).clear();
    fake.peak.store(0, Ordering::SeqCst);
    sql(&db, "UPDATE job_items SET next_retry_at=now()").await;
    assert!(dispatcher.probe_now());
    sleep(Duration::from_millis(150)).await;
    assert_eq!(fake.started().len(), 1);
    assert_eq!(
        dispatcher.snapshot().await["provider_pauses"][0]["phase"],
        "probing"
    );
    eventually!(status(&db, "job").await, "completed");
    assert_eq!(dispatcher.snapshot().await["provider_pauses"], json!([]));
    stop(&dispatcher).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn shutdown_requeues_and_storage_waits() {
    let db = database("shutdown").await;
    let busy = Arc::new(Fake::new(act(
        |run| async move { until_cancelled(&run).await },
    )));
    let dispatcher = start(&db, &busy).await;
    enqueue(&db, "job", "one", 2).await;
    eventually!(items(&db, "job").await, "matching");
    assert_eq!(dispatcher.admission()["accepting"], true);
    dispatcher.begin_shutdown();
    assert_eq!(dispatcher.admission()["accepting"], false);
    stop(&dispatcher).await;
    // A shutdown is no cancellation.
    assert_eq!(items(&db, "job").await, "pending");
    assert_eq!(status(&db, "job").await, "queued");
    assert!(lock(&busy.discarded).is_empty());

    let first = AtomicBool::new(true);
    let fake = Arc::new(Fake::new(act(move |run| {
        let away = first.swap(false, Ordering::SeqCst);
        async move {
            if away {
                return Err(AppError::new(Code::StorageUnavailable, "Synthetic"));
            }
            download(&run).await
        }
    })));
    lock(&fake.health).library = false;
    let dispatcher = start(&db, &fake).await;
    eventually!(items(&db, "job").await, "waiting_for_storage");
    eventually!(status(&db, "job").await, "waiting_for_storage");
    assert_eq!(dispatcher.snapshot().await["storage_healthy"], false);
    sql(&db, "UPDATE job_items SET next_retry_at=now()").await;
    dispatcher.wake.notify_one();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.started().len(), 1);
    lock(&fake.health).library = true;
    dispatcher.wake.notify_one();
    eventually!(status(&db, "job").await, "completed");
    stop(&dispatcher).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs tests/dispatch_flow.py"]
async fn lost_connection_catches_up() {
    let db = database("reconnect").await;
    let fake = Arc::new(Fake::new(act(|run| async move {
        if run.job.id == "stuck" {
            return until_cancelled(&run).await;
        }
        download(&run).await
    })));
    let dispatcher = start(&db, &fake).await;
    enqueue(&db, "stuck", "one", 2).await;
    eventually!(items(&db, "stuck").await, "matching");
    sql(&db, "SELECT pg_terminate_backend(pid) FROM pg_locks WHERE database=(SELECT oid FROM pg_database WHERE datname=current_database()) AND locktype='advisory' AND classid=192701 AND objid=1").await;
    eventually!(dispatcher.admission()["accepting"].clone(), false);
    // Nobody hears these notifications.
    cancel(&db, "stuck").await;
    enqueue(&db, "new", "one", 2).await;
    set(&db, "downloads.max_workers", "7").await;
    eventually!(dispatcher.admission()["accepting"].clone(), true);
    eventually!(status(&db, "new").await, "completed");
    eventually!(fake.active.load(Ordering::SeqCst), 0);
    assert_eq!(dispatcher.settings().borrow().max_workers, 7);
    assert_eq!(status(&db, "stuck").await, "cancelled");
    stop(&dispatcher).await;
}
