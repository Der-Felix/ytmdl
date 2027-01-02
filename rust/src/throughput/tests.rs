use super::*;
use crate::logging::tests::Buffer;
use chrono::TimeDelta;

const WORKERS: Workers = Workers {
    max: 4,
    auto: true,
    effective: 2,
};

#[test]
fn drain_separates_windows() {
    let start = DateTime::UNIX_EPOCH;
    let hour = TimeDelta::hours(1);
    let r = Recorder::starting(start);
    r.inc(&["items", "completed"]);
    r.add(&["items", "completed"], 2);
    r.add(&["items", "unused"], 0);
    r.add_duration(&["cooldown", "youtube", "ms"], Duration::from_millis(1500));
    r.add_duration(&["cooldown", "soundcloud", "ms"], Duration::ZERO);
    r.gauge("items.ready", 7);
    r.gauge("items.ready", 3);

    let first = r.drain_at(start + hour);
    assert_eq!(
        first.counts,
        BTreeMap::from([
            ("items.completed".into(), 3),
            ("cooldown.youtube.ms".into(), 1500)
        ])
    );
    assert_eq!(first.gauges["items.ready"], Gauge { last: 3, max: 7 });
    assert_eq!((first.start, first.end), (start, start + hour));

    let second = r.drain_at(start + hour * 2);
    assert!(second.counts.is_empty());
    assert_eq!(second.gauges["items.ready"], Gauge { last: 3, max: 3 });
    assert_eq!(second.start, first.end);
}

#[test]
fn negative_gauge_keeps_its_peak() {
    let r = Recorder::new();
    r.gauge("level", -5);
    r.gauge("level", -9);
    assert_eq!(r.drain().gauges["level"], Gauge { last: -9, max: -5 });
}

#[test]
fn concurrent_use_loses_nothing() {
    let r = Recorder::new();
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                for n in 0..1000 {
                    r.inc(&["n"]);
                    r.gauge("g", n);
                }
            });
        }
    });
    let window = r.drain();
    assert_eq!(window.counts["n"], 16000);
    assert_eq!(window.gauges["g"].max, 999);
}

#[test]
fn outcomes_use_fixed_names() {
    let r = Recorder::new();
    r.outcome("completed", None);
    r.outcome("waiting_for_storage", None);
    r.outcome("skipped", Some(Code::TrackNotFound));
    r.outcome("failed", Some(Code::AlreadyExists));
    r.outcome("retry_wait", Some(Code::SessionUnavailable));
    r.outcome("failed", Some(Code::TrackNotFound));
    let counts: Vec<_> = r.drain().counts.into_iter().collect();
    let want = [
        ("items.completed", 1),
        ("items.error.TRACK_NOT_FOUND", 1),
        ("items.session_wait", 1),
        ("items.skipped", 2),
        ("items.waiting_for_storage", 1),
    ];
    assert_eq!(counts, want.map(|(name, n)| (name.to_owned(), n)));
}

#[test]
fn unknown_providers_never_become_a_name() {
    assert_eq!(family(" YTMusic "), "youtube");
    assert_eq!(family("youtube-family"), "youtube");
    assert_eq!(family("SoundCloud"), "soundcloud");
    assert_eq!(family("https://example.invalid/private"), "other");
}

#[test]
fn summary_matches_go() {
    let start = DateTime::UNIX_EPOCH;
    let r = Recorder::starting(start);
    r.outcome("completed", None);
    r.outcome("failed", Some(Code::TrackNotFound));
    r.gauge("items.ready", 7);
    r.gauge("items.ready", 3);
    let buffer = Buffer::default();
    let logger = Logger::new(buffer.clone(), "info", "json");
    let window = r.drain_at(start + TimeDelta::milliseconds(3_600_900));
    summarize(&logger, &window, WORKERS, false);
    let line = buffer.take();
    assert!(line.contains(r#""level":"INFO","msg":"throughput summary","#));
    let (_, tail) = line.split_once(r#""window_start""#).unwrap();
    assert_eq!(
        tail,
        concat!(
            r#":"1970-01-01T00:00:00Z","window_end":"1970-01-01T01:00:00Z","#,
            r#""window_seconds":3600,"partial":false,"max_workers":4,"auto_workers":true,"#,
            r#""effective_workers":2,"items.completed":1,"items.error.TRACK_NOT_FOUND":1,"#,
            r#""items.ready.last":3,"items.ready.max":7}"#,
            "\n"
        )
    );
}

#[tokio::test]
async fn reporter_logs_intervals_and_a_partial_end() {
    let recorder = Arc::new(Recorder::new());
    recorder.inc(&["early"]);
    let buffer = Buffer::default();
    let logger = Logger::new(buffer.clone(), "info", "json");
    let stop = CancellationToken::new();
    let interval = Duration::from_millis(20);
    let task = tokio::spawn(report(
        recorder.clone(),
        logger,
        interval,
        || WORKERS,
        stop.clone(),
    ));
    let mut out = String::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while out.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
            out = buffer.take();
        }
    })
    .await
    .unwrap();
    assert!(out.contains(r#""partial":false"#) && out.contains(r#""early":1"#));
    recorder.inc(&["late"]);
    stop.cancel();
    task.await.unwrap();
    let out = buffer.take();
    let last = out.lines().last().unwrap();
    assert!(last.contains(r#""partial":true"#));
    assert_eq!(out.matches(r#""late":1"#).count(), 1);
    assert!(!out.contains("early"));
}
