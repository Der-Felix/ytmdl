//! A stub plays yt-dlp. It answers from files, logs its arguments and writes
//! silence. Nothing here reaches a network, except loopback in one opt-in test.
use super::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

struct Lab {
    root: PathBuf,
    config: Config,
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
impl Lab {
    /// `answers` is the body of a shell `case` on all arguments.
    fn new(answers: &str) -> Self {
        let root = std::env::temp_dir().join(format!("ytmdl-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("attempt")).unwrap();
        fs::write(root.join("silence"), silence()).unwrap();
        let stub = root.join("yt-dlp");
        fs::write(
            &stub,
            format!(
                "#!/bin/sh\nlab='{}'\necho \"$*\" >> \"$lab/log\"\ncase \"$*\" in\n{answers}\n*) echo 'ERROR: unexpected call' >&2; exit 1;;\nesac\n",
                root.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        let endpoint = |provider| Endpoint {
            provider,
            requests_per_second: 0.0,
            burst: 0,
        };
        Self {
            config: Config {
                ytdlp: stub,
                ffmpeg: None,
                player_clients: String::new(),
                query_timeout: Duration::from_secs(20),
                providers: [Provider::YtMusic, Provider::YouTube, Provider::SoundCloud]
                    .map(endpoint)
                    .into(),
                default_provider: Provider::YtMusic,
                search_limit: 10,
                duration_tolerance_ms: 4000,
                retries: 2,
                combined: None,
            },
            root,
        }
    }
    fn only(mut self, provider: Provider) -> Self {
        self.config.providers.retain(|e| e.provider == provider);
        self.config.default_provider = provider;
        self
    }
    fn transport(&self) -> Transport {
        Transport::new(self.config.clone()).unwrap()
    }
    fn attempt(&self) -> PathBuf {
        self.root.join("attempt")
    }
    fn log(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn silence() -> Vec<u8> {
    let mut wav = b"RIFF".to_vec();
    wav.extend(8036u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(8000u32.to_le_bytes());
    wav.resize(8044, 128);
    wav
}
fn track() -> Recording {
    Recording {
        title: "Quiet Example".into(),
        artists: vec!["Fixture".into()],
        album_artist: "Fixture".into(),
        duration_ms: 100_000,
        ..Default::default()
    }
}
fn request(target: &Recording) -> Request<'_> {
    Request {
        target,
        provider: None,
        manual: true,
        cookies: None,
        min_score: 70.0,
        rate_limit: "",
        gate: &(),
        progress: None,
    }
}
fn flat(id: &str) -> String {
    format!(
        r#"echo '{{"id":"{id}","title":"Fixture - Quiet Example","duration":100,"webpage_url":"https://www.youtube.com/watch?v={id}"}}'"#
    )
}
fn full(id: &str, formats: &str) -> String {
    format!(
        r#"echo '{{"id":"{id}","title":"Fixture - Quiet Example","duration":100,"webpage_url":"https://www.youtube.com/watch?v={id}","url":"https://cdn.invalid/expiring","formats":[{formats}]}}'"#
    )
}
const AUDIO: &str = r#"{"format_id":"140","acodec":"mp4a.40.2","vcodec":"none","abr":128,"ext":"m4a"},{"format_id":"251","acodec":"opus","vcodec":"none","abr":110,"ext":"webm"},{"format_id":"18","acodec":"mp4a","vcodec":"avc1","tbr":300}"#;
const MUXED: &str = r#"{"format_id":"22","acodec":"mp4a.40.2","vcodec":"avc1","tbr":900,"filesize":9000},{"format_id":"18","acodec":"mp4a.40.2","vcodec":"avc1","tbr":300,"filesize":null,"filesize_approx":8100}"#;
const WRITE: &str = r#"cat "$lab/silence" > source.webm"#;
const MISSING: &str = "echo 'ERROR: [youtube] x: Requested format is not available' >&2; exit 1";

#[tokio::test]
async fn finds_ranks_and_transfers_the_matching_source() {
    let lab = Lab::new(&format!(
        "*music.youtube.com/search*) echo noise; {}; {};;\n*--dump-json*watch?v=good_______*) {};;\n*--no-simulate*) echo '@YTDM-PROGRESS@4022|8044|NA|NA|1'; {WRITE};;",
        flat("good_______"),
        flat("other______").replace("Quiet Example", "Unrelated Song"),
        full("good_______", AUDIO),
    ));
    let (target, seen) = (track(), AtomicUsize::new(0));
    let progress = |p: Progress| {
        assert_eq!((p.total_bytes, p.percent), (8044, 50.0));
        seen.fetch_add(1, Ordering::Relaxed);
    };
    let cookies = lab.root.join("cookies.txt");
    fs::write(&cookies, "# synthetic").unwrap();
    let request = Request {
        cookies: Some(&cookies),
        rate_limit: "2M",
        progress: Some(&progress),
        ..request(&target)
    };
    let transport = lab.transport();
    let media = transport.acquire(&request, &lab.attempt()).await.unwrap();
    assert_eq!(media.path, lab.attempt().join("source.webm"));
    assert_eq!(fs::read(&media.path).unwrap(), silence());
    assert_eq!(media.size_bytes, 8044);
    let source = &media.source;
    assert_eq!((source.id.as_str(), source.attempts), ("good_______", 1));
    assert_eq!(source.provider, Provider::YtMusic);
    assert!(source.score >= 70.0 && !source.format.combined);
    assert_eq!(source.format.id, "251");
    assert!(source.url.starts_with("https://www.youtube.com/watch"));
    assert_eq!(seen.load(Ordering::Relaxed), 1);
    let log = lab.log();
    assert_eq!(log.len(), 3);
    assert!(log.iter().all(|l| l.contains("--cookies")));
    assert!(log[2].contains(
        "-f 251/bestaudio[acodec^=opus]/bestaudio -o source.%(ext)s --limit-rate 2M -- "
    ));

    // The attempt is used now, and a repeated search needs no process.
    let err = transport
        .acquire(&request, &lab.attempt())
        .await
        .unwrap_err();
    assert_eq!(err.code, Code::Internal);
    assert_eq!(lab.log().len(), 3);
}

#[tokio::test]
async fn a_named_video_is_read_once_and_only_accepted_as_the_same_recording() {
    let lab = Lab::new(&format!(
        "*--dump-json*watch?v=named______*) {};;\n*search*) exit 0;;",
        full("named______", AUDIO)
    ));
    let mut target = track();
    target.source_id = "named______".into();
    target.source_provider = "youtube".into();
    let transport = lab.transport();
    let source = transport.resolve(&request(&target)).await.unwrap();
    assert_eq!((source.score, source.id.as_str()), (100.0, "named______"));
    assert_eq!(lab.log().len(), 1);
    target.duration_ms = 200_000;
    let err = transport.resolve(&request(&target)).await.unwrap_err();
    assert_eq!(err.code, Code::TrackNotFound);
}

#[tokio::test]
async fn candidate_failures_fall_back_and_are_summed_up() {
    let answers = |first: &str, second: &str| {
        format!(
            "*search*) {}; {};;\n*watch?v=first______*) {first};;\n*watch?v=second_____*) {second};;",
            flat("first______"),
            flat("second_____"),
        )
    };
    let age = "echo 'ERROR: [youtube] x: Sign in to confirm your age' >&2; exit 1";
    let gone = "echo 'ERROR: [youtube] x: Video unavailable' >&2; exit 1";
    let target = track();

    let lab = Lab::new(&answers(gone, &full("second_____", AUDIO)));
    let source = lab.transport().resolve(&request(&target)).await.unwrap();
    assert_eq!((source.id.as_str(), source.attempts), ("second_____", 2));

    for (first, second, code, no_format, text) in [
        (
            age,
            age,
            Code::MediaAgeRestricted,
            false,
            "konnte aufgelöst",
        ),
        (age, gone, Code::TrackNotFound, false, "konnte aufgelöst"),
        (
            MISSING,
            MISSING,
            Code::TrackNotFound,
            true,
            "nutzbare Tonspur.",
        ),
    ] {
        let lab = Lab::new(&answers(first, second)).only(Provider::YtMusic);
        let err = lab
            .transport()
            .resolve(&request(&target))
            .await
            .unwrap_err();
        assert_eq!((err.code, err.no_usable_format), (code, no_format));
        assert!(err.message.contains(text) && !err.charges_session());
    }
}

#[tokio::test]
async fn a_refusal_stops_at_once_and_names_who_refused() {
    let target = track();
    for (line, code, charged) in [
        (
            "Sign in to confirm you're not a bot",
            Code::SessionBotChallenge,
            true,
        ),
        (
            "HTTP Error 429: Too Many Requests",
            Code::ProviderRateLimited,
            true,
        ),
        ("nsig extraction failed", Code::ToolExtractionBroken, false),
    ] {
        let lab = Lab::new(&format!(
            "*search*) {}; {};;\n*watch*) echo \"ERROR: [youtube] x: {line}\" >&2; exit 1;;",
            flat("first______"),
            flat("second_____")
        ));
        let err = lab
            .transport()
            .resolve(&request(&target))
            .await
            .unwrap_err();
        assert_eq!((err.code, err.charges_session()), (code, charged), "{line}");
        assert_eq!(err.family, Some(Family::YouTube));
        assert_eq!(lab.log().len(), 2);
    }
    let lab = Lab::new("*scsearch*) echo 'ERROR: HTTP Error 429' >&2; exit 1;;")
        .only(Provider::SoundCloud);
    let err = lab
        .transport()
        .resolve(&request(&target))
        .await
        .unwrap_err();
    assert_eq!(err.family, Some(Family::SoundCloud));
    assert!(err.code.retryable() && !err.charges_session());

    let mut lab = Lab::new("");
    lab.config.ytdlp = lab.root.join("missing");
    let err = lab
        .transport()
        .resolve(&request(&target))
        .await
        .unwrap_err();
    assert_eq!(err.code, Code::ToolUnavailable);
}

#[tokio::test]
async fn poor_matches_are_refused() {
    let lab = Lab::new(&format!(
        "*search*) {};;",
        flat("other______").replace("Quiet Example", "Something Else Entirely")
    ));
    let target = track();
    let err = lab
        .transport()
        .resolve(&request(&target))
        .await
        .unwrap_err();
    assert_eq!(err.code, Code::MatchFailed);
    assert!(
        err.message
            .contains("\"Fixture - Quiet Example\" (best score ")
    );
    assert!(err.message.ends_with("required 70.0)."));
}

#[tokio::test]
async fn soundcloud_gets_no_session_and_no_preview() {
    let item = |formats: &str| {
        format!(
            r#"echo '{{"id":"7","title":"Quiet Example","uploader":"Fixture","duration":100,"webpage_url":"https://soundcloud.com/fixture/quiet","formats":[{formats}]}}'"#
        )
    };
    let preview = r#"{"format_id":"http_mp3_preview","acodec":"mp3","vcodec":"none","abr":320}"#;
    let whole = r#"{"format_id":"http_mp3_128","acodec":"mp3","vcodec":"none","abr":128}"#;
    let target = track();
    for (formats, found) in [
        (format!("{preview},{whole}"), true),
        (preview.to_owned(), false),
    ] {
        let lab = Lab::new(&format!(
            "*search*) {0};;\n*--dump-json*) {0};;\n*--no-simulate*) {WRITE};;",
            item(&formats)
        ))
        .only(Provider::SoundCloud);
        let cookies = lab.root.join("cookies.txt");
        fs::write(&cookies, "# synthetic").unwrap();
        let request = Request {
            cookies: Some(&cookies),
            ..request(&target)
        };
        let result = lab.transport().acquire(&request, &lab.attempt()).await;
        if found {
            assert_eq!(result.unwrap().source.format.id, "http_mp3_128");
            assert!(lab.log()[2].contains("/bestaudio[format_id!$=_preview] -o"));
        } else {
            assert_eq!(result.unwrap_err().code, Code::TrackNotFound);
        }
        assert!(lab.log().iter().all(|l| !l.contains("--cookies")));
    }
}

#[tokio::test]
async fn combined_streams_need_permission_and_a_budget() {
    let answers = |transfer: &str| {
        format!(
            "*search*) {};;\n*--dump-json*watch*) {};;\n*--no-simulate*) {transfer};;",
            flat("video______"),
            full("video______", MUXED)
        )
    };
    let target = track();
    let lab = Lab::new(&answers(WRITE)).only(Provider::YouTube);
    let err = lab
        .transport()
        .resolve(&request(&target))
        .await
        .unwrap_err();
    assert_eq!(err.code, Code::TrackNotFound);

    let run = |transfer: &str, max_bytes, millis| {
        let mut lab = Lab::new(&answers(transfer)).only(Provider::YouTube);
        lab.config.combined = Some(Budget {
            max_bytes,
            timeout: Duration::from_millis(millis),
        });
        let target = target.clone();
        async move {
            let result = lab
                .transport()
                .acquire(&request(&target), &lab.attempt())
                .await;
            (result, lab.log().len())
        }
    };
    let (media, _) = run(WRITE, 10_000, 20_000).await;
    let format = media.unwrap().source.format;
    // The cheapest known transfer, not the best picture.
    assert!(format.combined && format.id == "18" && format.video_codec == "avc1");

    for (transfer, max, millis, calls) in [
        (WRITE, 8_050, 20_000, 2),
        (
            "echo '@YTDM-PROGRESS@9001|NA|NA|NA|NA'; sleep 30",
            9_000,
            20_000,
            3,
        ),
        (
            "echo 'File is larger than max-filesize (9 > 8). Aborting.'",
            9_000,
            20_000,
            3,
        ),
        ("sleep 30", 9_000, 200, 3),
    ] {
        let start = Instant::now();
        let (result, log) = run(transfer, max, millis).await;
        assert_eq!(result.unwrap_err().code, Code::TransferBudgetExceeded);
        assert_eq!(log, calls, "{transfer}");
        assert!(start.elapsed() < Duration::from_secs(15));
    }
}

#[derive(Default)]
struct Rules {
    youtube: Option<Pause>,
    soundcloud: Option<Pause>,
    busy: bool,
    held: Arc<AtomicUsize>,
}
struct Held(Arc<AtomicUsize>);
impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Gate for Rules {
    fn paused(&self, family: Family) -> Option<Pause> {
        match family {
            Family::YouTube => self.youtube,
            Family::SoundCloud => self.soundcloud,
        }
    }
    fn enter(&self, _: Family) -> Work<'_, Result<Permit, AppError>> {
        Box::pin(async {
            if self.busy {
                return Err(AppError::new(Code::SessionUnavailable, "busy")
                    .with_retry_after(Duration::from_secs(9)));
            }
            self.held.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Held(self.held.clone())) as Permit)
        })
    }
}

#[tokio::test]
async fn pauses_defer_without_contact() {
    let lab = Lab::new("*search*) exit 0;;");
    let target = track();
    let transport = lab.transport();
    let wait = |secs| Some(Pause::Until(Duration::from_secs(secs)));
    for (youtube, soundcloud, manual, code, retry, calls) in [
        (wait(60), None, false, Code::SessionUnavailable, Some(60), 0),
        (wait(1), None, false, Code::SessionUnavailable, Some(900), 0),
        (
            Some(Pause::NoSession),
            None,
            false,
            Code::SessionNotFound,
            None,
            0,
        ),
        (
            wait(60),
            wait(20),
            true,
            Code::SessionUnavailable,
            Some(20),
            0,
        ),
        (
            Some(Pause::NoSession),
            wait(20),
            true,
            Code::SessionUnavailable,
            Some(20),
            0,
        ),
        (None, wait(20), true, Code::SessionUnavailable, Some(20), 2),
        (wait(60), None, true, Code::SessionUnavailable, Some(60), 1),
        (None, None, true, Code::TrackNotFound, None, 3),
    ] {
        let gate = Rules {
            youtube,
            soundcloud,
            ..Default::default()
        };
        let request = Request {
            manual,
            gate: &gate,
            ..request(&target)
        };
        let err = transport.resolve(&request).await.unwrap_err();
        assert_eq!(err.code, code);
        assert_eq!(err.retry_after, retry.map(Duration::from_secs));
        assert!(!err.charges_session());
        assert_eq!(gate.held.load(Ordering::SeqCst), 0);
        // Empty answers are never reused, so every contact is logged.
        assert_eq!(
            fs::read_to_string(lab.root.join("log")).map_or(0, |l| l.lines().count()),
            calls
        );
        let _ = fs::remove_file(lab.root.join("log"));
    }
    let gate = Rules {
        busy: true,
        ..Default::default()
    };
    let request = Request {
        gate: &gate,
        ..request(&target)
    };
    let err = AppError::from(transport.resolve(&request).await.unwrap_err());
    assert_eq!(err.code, Code::SessionUnavailable);
    assert_eq!(err.retry_after(), Some(Duration::from_secs(9)));
}

#[tokio::test]
async fn cancelling_ends_every_process() {
    let lab = Lab::new("*search*) sleep 60 & echo $! > \"$lab/child\"; wait;;");
    let (target, gate) = (track(), Rules::default());
    let transport = lab.transport();
    let request = Request {
        gate: &gate,
        ..request(&target)
    };
    let child = lab.root.join("child");
    let started = async {
        loop {
            if let Ok(pid) = fs::read_to_string(&child)
                .unwrap_or_default()
                .trim()
                .parse::<i32>()
            {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let pid = tokio::select! {
        result = transport.resolve(&request) => panic!("{result:?}"),
        pid = started => pid,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    // The permit returns after the processes are gone.
    // SAFETY: signal 0 only asks whether the process exists.
    while gate.held.load(Ordering::SeqCst) > 0 || unsafe { libc::kill(pid, 0) } == 0 {
        assert!(Instant::now() < deadline, "the helper process survived");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The stop arrives while the shell forks. A child that is just being created
/// misses the first signal.
#[tokio::test]
async fn stopping_during_a_fork_leaves_nothing_behind() {
    let mut runs = tokio::task::JoinSet::new();
    for _ in 0..60 {
        runs.spawn(async {
            let mut lab = Lab::new(&format!(
                "*search*) {};;\n*--dump-json*) {};;\n*) echo $$ > \"$lab/leader\"; echo '@YTDM-PROGRESS@9001|NA|NA|NA|NA'; sleep 20;;",
                flat("video______"),
                full("video______", MUXED)
            ))
            .only(Provider::YouTube);
            lab.config.combined = Some(Budget {
                max_bytes: 9000,
                ..Default::default()
            });
            let target = track();
            let result = lab
                .transport()
                .acquire(&request(&target), &lab.attempt())
                .await;
            assert_eq!(result.unwrap_err().code, Code::TransferBudgetExceeded);
            let leader = fs::read_to_string(lab.root.join("leader")).unwrap();
            leader.trim().parse::<i32>().unwrap()
        });
    }
    let groups = runs.join_all().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    // SAFETY: signal 0 only asks whether the group exists.
    let left = groups
        .iter()
        .filter(|g| unsafe { libc::kill(-**g, 0) } == 0);
    assert_eq!(left.count(), 0);
}

#[tokio::test]
async fn slow_queries_and_bad_attempts_fail() {
    let mut lab = Lab::new("*search*) sleep 30;;\n*) exit 0;;").only(Provider::YtMusic);
    lab.config.query_timeout = Duration::from_millis(200);
    let target = track();
    let request = request(&target);
    let transport = lab.transport();
    let err = transport.resolve(&request).await.unwrap_err();
    assert_eq!(err.code, Code::ProviderUnavailable);

    let mut source = Source {
        provider: Provider::YtMusic,
        id: "x".into(),
        url: "https://music.youtube.com/watch?v=x".into(),
        title: String::new(),
        uploader: String::new(),
        duration_ms: 0,
        score: 0.0,
        attempts: 1,
        format: Selected {
            id: "251".into(),
            codec: "opus".into(),
            container: "webm".into(),
            bitrate_kbps: 0.0,
            sample_rate: 0,
            channels: 0,
            filesize: 0,
            combined: false,
            video_codec: String::new(),
        },
    };
    let code = async |source: &Source, dir: &Path| {
        transport
            .fetch(&request, source, dir)
            .await
            .unwrap_err()
            .code
    };
    // A clean exit without a file is no success.
    assert_eq!(code(&source, &lab.attempt()).await, Code::DownloadFailed);
    symlink(lab.attempt(), lab.root.join("link")).unwrap();
    for name in ["absent", "link", "silence"] {
        assert_eq!(code(&source, &lab.root.join(name)).await, Code::Internal);
    }
    fs::write(lab.attempt().join("source.webm.part"), "old").unwrap();
    assert_eq!(code(&source, &lab.attempt()).await, Code::Internal);
    for url in [
        "file:///etc/hosts",
        "https://youtube.com.invalid/watch?v=x",
        "https://notyoutube.com/",
        "--exec",
    ] {
        source.url = url.into();
        assert_eq!(code(&source, &lab.attempt()).await, Code::InvalidRequest);
    }
    let missing = lab.root.join("no-cookies");
    let with_cookies = Request {
        cookies: Some(&missing),
        ..request
    };
    let err = transport.resolve(&with_cookies).await.unwrap_err();
    assert_eq!(err.code, Code::SessionNotFound);
}

#[tokio::test]
async fn results_without_runtime_are_completed() {
    let bare = |id: &str, title: &str| {
        format!(
            r#"echo '{{"id":"{id}","title":"{title}","url":"https://www.youtube.com/watch?v={id}"}}'"#
        )
    };
    let lab = Lab::new(&format!(
        "*search*) {}; {}; {}; {};;\n*watch?v=wanted_____*) {};;\n*watch*) echo 'ERROR: timed out' >&2; exit 1;;",
        bare("a__________", "Nothing"),
        bare("b__________", "Nothing"),
        bare("c__________", "Nothing"),
        bare("wanted_____", "Quiet Example"),
        full("wanted_____", AUDIO).replace("\"title\"", "\"artist\":\"Fixture\",\"title\""),
    ));
    let target = track();
    let source = lab.transport().resolve(&request(&target)).await.unwrap();
    assert_eq!(source.id, "wanted_____");
    // One search and three lookups. The answer is reused for the formats.
    assert_eq!(lab.log().len(), 4);
}

#[test]
fn classification_follows_the_go_rules() {
    use Code::*;
    let challenge = "WARNING: [youtube] x: n challenge solving failed: Some formats may be missing";
    let format = "ERROR: [youtube] x: Requested format is not available. Use --list-formats";
    for (stderr, code) in [
        (format.to_owned(), TrackNotFound),
        (format!("{challenge}\n{format}"), ToolExtractionBroken),
        (
            format!("WARNING: Only images are available for download\n{format}"),
            ToolExtractionBroken,
        ),
        (
            format!("WARNING: YouTube is forcing SABR streaming for this client\n{format}"),
            TrackNotFound,
        ),
        (
            format!("{challenge}\nERROR: [youtube] x: Video unavailable"),
            MediaUnavailable,
        ),
        (
            "ERROR: This session has been rate-limited by YouTube".into(),
            SessionRateLimited,
        ),
        (
            "ERROR: [youtube] x: Video unavailable. Try again later".into(),
            ProviderRateLimited,
        ),
        (
            "ERROR: [youtube] x: Sign in to confirm your age".into(),
            MediaAgeRestricted,
        ),
        (
            "ERROR: [youtube] x: Sign in to confirm your age\nERROR: Connection reset by peer"
                .into(),
            SessionAuthFailed,
        ),
        (
            "ERROR: [youtube] x: verify your age, are you old enough? Login required".into(),
            SessionAuthFailed,
        ),
        (
            "ERROR: [youtube] x: This video is only available to Music Premium members".into(),
            MediaPremiumRequired,
        ),
        (
            "ERROR: [youtube] x: This video is unavailable".into(),
            MediaUnavailable,
        ),
        (
            "ERROR: [youtube] x: This video is unavailable, check your account".into(),
            ProviderUnavailable,
        ),
        (
            "ERROR: [youtube] x: This video is DRM protected".into(),
            TrackNotFound,
        ),
        ("ERROR: Unsupported URL: x".into(), InvalidRequest),
        (
            "WARNING: cookies are expired\n  Too Many Requests\nERROR: [youtube] x: Private video"
                .into(),
            MediaUnavailable,
        ),
        ("ERROR: something new".into(), ProviderUnavailable),
        (String::new(), ProviderUnavailable),
    ] {
        assert_eq!(classify::query(&stderr).code, code, "{stderr}");
    }
    assert!(classify::query(format).no_format);
    assert_eq!(
        classify::download("WARNING: connection reset\nERROR: unable to rename file").code,
        DownloadFailed
    );
    assert_eq!(
        classify::download("ERROR: Read timed out").code,
        ProviderUnavailable
    );
}

#[test]
fn reads_titles_credits_and_addresses() {
    let read = |provider, json: serde_json::Value| {
        search::candidate(provider, &Info::read(&json, true)).map(|c| c.recording)
    };
    let video = |title: &str, uploader: &str| {
        read(
            Provider::YouTube,
            serde_json::json!({"id":"x","title":title,"uploader":uploader,"duration":null}),
        )
        .unwrap()
    };
    let row = video("One feat. Two - Song", "Channel");
    assert_eq!(
        (row.artists, row.title),
        (vec!["One".into(), "Two".into()], "Song".into())
    );
    let row = video("Løve - FiLow", "filow");
    assert_eq!(
        (row.artists, row.title),
        (vec!["FiLow".into()], "Løve".into())
    );
    let row = video("Song", "Ärzte - Topic");
    assert_eq!(
        (row.artists, row.uploader),
        (vec!["Ärzte".into()], "Ärzte".into())
    );
    assert!(video("Song", "Channel").artists.is_empty());
    for (provider, json) in [
        (
            Provider::YouTube,
            serde_json::json!({"id":"UCx","title":"Channel"}),
        ),
        (
            Provider::YouTube,
            serde_json::json!({"id":"x","is_live":true}),
        ),
        (
            Provider::YouTube,
            serde_json::json!({"id":"x","webpage_url":"https://youtube.com/playlist?list=1"}),
        ),
        (
            Provider::YouTube,
            serde_json::json!({"id":"x","webpage_url":"https://example.invalid/watch?v=x"}),
        ),
        (
            Provider::SoundCloud,
            serde_json::json!({"id":"1","webpage_url":"https://soundcloud.com/a/sets/b"}),
        ),
        (
            Provider::SoundCloud,
            serde_json::json!({"id":"1","webpage_url":"https://soundcloud.com/a"}),
        ),
    ] {
        assert!(read(provider, json.clone()).is_none(), "{json}");
    }
    let item = serde_json::json!({"id":"1","title":"Song","channel":"Other","webpage_url":"https://soundcloud.com/a/b"});
    assert!(read(Provider::SoundCloud, item).unwrap().artists.is_empty());
    let mut live = track();
    live.release_type = "live".into();
    assert_eq!(search::query(&live), "Fixture Quiet Example live");
    live.title = "Alive (Live)".into();
    assert_eq!(search::query(&live), "Fixture Alive (Live)");
    assert_eq!("YTMusic".parse::<Provider>().unwrap(), Provider::YtMusic);
    assert!("deezer".parse::<Provider>().is_err());
}

#[test]
fn stream_choice_respects_protection_and_unknown_codecs() {
    let pick = |formats: serde_json::Value, combined| {
        let info = Info::read(&serde_json::json!({"id":"x","formats":formats}), false);
        match formats::choose(&info, Provider::YouTube, combined) {
            Choice::Stream(stream) => Some(stream),
            _ => None,
        }
    };
    let audio = |id: &str, codec: Option<&str>, abr: f64, drm: serde_json::Value| serde_json::json!({"format_id":id,"acodec":codec,"vcodec":"none","abr":abr,"has_drm":drm});
    let id = |formats, combined| pick(formats, combined).map(|s| s.id);
    let (no, maybe) = (serde_json::Value::Null, serde_json::json!("maybe"));
    let all = [
        audio("unknown", None, 999.0, no.clone()),
        audio("locked", Some("opus"), 160.0, true.into()),
        audio("aac", Some("aac"), 256.0, no.clone()),
        audio("opus", Some("opus"), 64.0, maybe),
    ];
    assert_eq!(id(all.to_vec().into(), false).unwrap(), "opus");
    assert_eq!(id(all[..3].to_vec().into(), false).unwrap(), "aac");
    assert_eq!(id(all[..2].to_vec().into(), false).unwrap(), "unknown");
    assert!(id(all[1..2].to_vec().into(), true).is_none());
    // Such an ID would change the selector expression.
    let odd = pick(vec![audio("a+b/best", Some("opus"), 1.0, no)].into(), false).unwrap();
    assert_eq!(
        odd.selector(Provider::YouTube),
        "bestaudio[acodec^=opus]/bestaudio"
    );
    for extra in [
        serde_json::json!({"acodec":"ac-3"}),
        serde_json::json!({"acodec":null}),
        serde_json::json!({"abr":32}),
        serde_json::json!({"has_drm":true}),
        serde_json::json!({"protocol":"ism"}),
        serde_json::json!({"format_note":"Teaser"}),
    ] {
        let mut format = serde_json::json!({"format_id":"1","acodec":"aac","vcodec":"avc1"});
        assert!(pick(vec![format.clone()].into(), true).is_some());
        for (key, value) in extra.as_object().unwrap() {
            format[key] = value.clone();
        }
        assert!(pick(vec![format].into(), true).is_none(), "{extra}");
    }
}

#[tokio::test]
async fn starts_are_paced_per_provider() {
    let mut lab = Lab::new("*search*) exit 0;;").only(Provider::SoundCloud);
    lab.config.providers[0].requests_per_second = 5.0;
    lab.config.providers[0].burst = 2;
    let (target, transport) = (track(), lab.transport());
    let start = Instant::now();
    for _ in 0..4 {
        let _ = transport.resolve(&request(&target)).await;
    }
    assert!(start.elapsed() >= Duration::from_millis(390));
    assert_eq!(lab.log().len(), 4);
}

/// Runs the installed yt-dlp against a loopback server that serves silence.
#[tokio::test]
async fn real_tool_accepts_the_arguments() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(binary) = std::env::var("YTMDL_TEST_YTDLP") else {
        return;
    };
    let mut lab = Lab::new("");
    lab.config.ytdlp = binary.into();
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/silence.wav", server.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = server.accept().await {
            tokio::spawn(async move {
                let mut head = [0; 4096];
                let read = socket.read(&mut head).await.unwrap_or(0);
                let body = silence();
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(answer.as_bytes()).await;
                if !head[..read].starts_with(b"HEAD") {
                    let _ = socket.write_all(&body).await;
                }
            });
        }
    });
    let transport = lab.transport();
    let caller = Caller {
        provider: Provider::SoundCloud,
        cookies: None,
        gate: &(),
    };
    let infos = transport.extract(&caller, &url).await.unwrap();
    let Choice::Stream(format) = formats::choose(&infos[0], Provider::SoundCloud, false) else {
        panic!("no stream in {infos:?}");
    };
    let seen = AtomicUsize::new(0);
    let progress = |p: Progress| {
        seen.fetch_max(p.downloaded_bytes as usize, Ordering::Relaxed);
    };
    // yt-dlp would expand these characters in an output template.
    let dir = lab.root.join("100% $HOME ~");
    fs::create_dir(&dir).unwrap();
    let selector = format.selector(Provider::SoundCloud);
    let job = |max_bytes| Transfer {
        url: &url,
        dir: &dir,
        selector: &selector,
        rate_limit: "10M",
        ffmpeg: None,
        budget: Some(Budget {
            max_bytes,
            ..Default::default()
        }),
        progress: Some(&progress),
    };
    let err = transport
        .client
        .download(&caller, job(1000))
        .await
        .unwrap_err();
    assert_eq!(err.code, Code::TransferBudgetExceeded);
    let (path, size) = transport
        .client
        .download(&caller, job(10_000))
        .await
        .unwrap();
    assert_eq!((path, size), (dir.join("source.wav"), 8044));
    assert_eq!(seen.load(Ordering::Relaxed), 8044);
}
