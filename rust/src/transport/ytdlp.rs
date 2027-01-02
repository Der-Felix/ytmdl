//! Runs yt-dlp without a shell. Every process leads its own group, and dropping
//! the future that waits for it ends the whole group, FFmpeg included.
use super::{
    Budget, Config, Failure, Family, Gate, Permit, Progress, Provider, classify, formats::Info,
    lock,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    process::{Child, ChildStderr, ChildStdout, Command},
    time::timeout,
};
use ytmdl_server::apperr::Code;

const MARKER: &str = "@YTDM-PROGRESS@";
const TEMPLATE: &str = "download:@YTDM-PROGRESS@%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s";
const MAX_OUTPUT: u64 = 32 << 20;
const MAX_ERRORS: u64 = 1 << 20;

/// Who a process runs for.
#[derive(Clone, Copy)]
pub(super) struct Caller<'a> {
    pub provider: Provider,
    pub cookies: Option<&'a Path>,
    pub gate: &'a dyn Gate,
}

/// Token bucket for the process starts of one provider.
struct Pacer {
    interval: Duration,
    tolerance: Duration,
    next: Mutex<tokio::time::Instant>,
}
impl Pacer {
    fn new(per_second: f64, burst: u32) -> Option<Self> {
        let interval = (per_second > 0.0)
            .then(|| Duration::try_from_secs_f64(1.0 / per_second).ok())
            .flatten()?;
        Some(Self {
            interval,
            tolerance: interval.saturating_mul(burst.max(1) - 1),
            next: Mutex::new(tokio::time::Instant::now()),
        })
    }
    async fn wait(&self) {
        let start = {
            let mut next = lock(&self.next);
            let slot = (*next).max(tokio::time::Instant::now());
            *next = slot + self.interval;
            slot.checked_sub(self.tolerance)
        };
        if let Some(start) = start {
            tokio::time::sleep_until(start).await;
        }
    }
}

type Answer = Result<Arc<Vec<Info>>, Failure>;

/// Reuses answers to identical invocations. A failure is kept only if it
/// belongs to the item itself. The transfer always starts a process.
/// shortcut: identical queries running at the same time are not merged, add
/// that if several workers often look up the same track.
#[derive(Default)]
struct Cache(Mutex<HashMap<[u8; 32], (Instant, Answer)>>);
impl Cache {
    const ENTRIES: usize = 2048;
    fn get(&self, key: &[u8; 32]) -> Option<Answer> {
        lock(&self.0)
            .get(key)
            .filter(|(until, _)| *until > Instant::now())
            .map(|(_, answer)| answer.clone())
    }
    fn put(&self, key: [u8; 32], flat: bool, answer: &Answer) {
        let minutes = match answer {
            Ok(infos) if !infos.is_empty() => 10,
            Err(err)
                if !flat
                    && !err.no_usable_format
                    && matches!(
                        err.code,
                        Code::TrackNotFound
                            | Code::MediaAgeRestricted
                            | Code::MediaPremiumRequired
                            | Code::MediaUnavailable
                    ) =>
            {
                15
            }
            _ => return,
        };
        let now = Instant::now();
        let mut all = lock(&self.0);
        if all.len() >= Self::ENTRIES {
            all.retain(|_, (until, _)| *until > now);
        }
        if all.len() >= Self::ENTRIES
            && let Some(oldest) = all.iter().min_by_key(|(_, (t, _))| *t).map(|(k, _)| *k)
        {
            all.remove(&oldest);
        }
        all.insert(
            key,
            (now + Duration::from_secs(minutes * 60), answer.clone()),
        );
    }
}

/// A started yt-dlp, `None` once it has ended by itself.
struct Process {
    child: Option<Child>,
    permit: Option<Permit>,
}
impl Process {
    fn pipes(&mut self) -> io::Result<(ChildStdout, ChildStderr)> {
        self.child
            .as_mut()
            .and_then(|child| child.stdout.take().zip(child.stderr.take()))
            .ok_or_else(|| io::ErrorKind::BrokenPipe.into())
    }
    async fn wait(&mut self) -> io::Result<ExitStatus> {
        let child = self.child.as_mut().ok_or(io::ErrorKind::NotFound)?;
        let status = child.wait().await?;
        self.child = None;
        Ok(status)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        kill(&mut child);
        // A helper that was being forked misses the first signal. The leader is
        // not reaped before the second, so its ID still names this group.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let permit = self.permit.take();
            runtime.spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                kill(&mut child);
                let _ = child.wait().await;
                drop(permit);
            });
        }
    }
}
/// End the whole process group of a child that was not waited for yet.
fn kill(child: &mut Child) {
    #[cfg(unix)]
    if let Some(leader) = child.id().and_then(|id| i32::try_from(id).ok()) {
        // SAFETY: plain system call without memory access.
        unsafe { libc::kill(-leader, libc::SIGKILL) };
    }
    #[cfg(not(unix))]
    let _ = child.start_kill();
}

/// Read up to `limit` bytes and drain the rest, or the writer would block.
/// The flag reports a complete read.
async fn capture(pipe: impl AsyncRead + Unpin, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut pipe = pipe.take(limit);
    pipe.read_to_end(&mut out).await?;
    let rest = tokio::io::copy(&mut pipe.into_inner(), &mut tokio::io::sink()).await?;
    Ok((out, rest == 0))
}

/// Server settings and database credentials are none of the tool's business.
fn private(name: &str) -> bool {
    name == "DATABASE_URL"
        || ["MUSICDL_", "YTDM_", "YTMDL_", "PG"]
            .iter()
            .any(|p| name.starts_with(p))
}

pub(super) struct Client {
    binary: PathBuf,
    base: Vec<String>,
    timeout: Duration,
    retries: String,
    pacers: HashMap<Provider, Pacer>,
    cache: Cache,
}

impl Client {
    pub fn new(config: &Config) -> Self {
        let mut base: Vec<String> = ["--ignore-config", "--no-colors", "--socket-timeout", "30"]
            .map(Into::into)
            .into();
        let clients = config.player_clients.trim();
        if !clients.is_empty() {
            base.push("--extractor-args".into());
            base.push(format!("youtube:player_client={clients}"));
        }
        let retries = if config.retries == 0 {
            3
        } else {
            config.retries
        };
        Self {
            binary: config.ytdlp.clone(),
            base,
            timeout: config.query_timeout,
            retries: retries.to_string(),
            pacers: config
                .providers
                .iter()
                .filter_map(|p| Some((p.provider, Pacer::new(p.requests_per_second, p.burst)?)))
                .collect(),
            cache: Cache::default(),
        }
    }

    fn command(&self, caller: &Caller<'_>) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.args(&self.base)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(private) {
                cmd.env_remove(name);
            }
        }
        // Another platform never sees the YouTube session.
        if caller.provider.family() == Family::YouTube
            && let Some(path) = caller.cookies
        {
            cmd.arg("--cookies").arg(path);
        }
        cmd
    }
    fn start(&self, mut cmd: Command, permit: Permit) -> Result<Process, Failure> {
        let child = cmd.spawn().map_err(|err| {
            Failure::new(
                Code::ToolUnavailable,
                if err.kind() == io::ErrorKind::NotFound {
                    "yt-dlp was not found. Install it or set the yt-dlp path in the configuration."
                } else {
                    "yt-dlp could not be started."
                },
            )
        })?;
        Ok(Process {
            child: Some(child),
            permit: Some(permit),
        })
    }

    /// Read metadata only.
    pub async fn query(&self, caller: &Caller<'_>, extra: &[String], target: &str) -> Answer {
        let flat = extra.iter().any(|a| a == "--flat-playlist");
        let mut cmd = self.command(caller);
        cmd.arg("--dump-json").args(extra).arg("--").arg(target);
        let mut hash = Sha256::new();
        for arg in cmd.as_std().get_args() {
            hash.update(arg.as_encoded_bytes());
            hash.update([0]);
        }
        let key = hash.finalize().into();
        if let Some(answer) = self.cache.get(&key) {
            return answer;
        }
        if let Some(pacer) = self.pacers.get(&caller.provider) {
            pacer.wait().await;
        }
        let permit = caller.gate.enter(caller.provider.family()).await;
        // The limit starts here. Waiting for a busy session is not the
        // provider's delay.
        let answer = match permit {
            Ok(permit) => timeout(self.timeout, self.read(cmd, permit, flat))
                .await
                .unwrap_or_else(|_| {
                    Err(Failure::new(
                        Code::ProviderUnavailable,
                        "The yt-dlp query timed out.",
                    ))
                }),
            Err(err) => Err(err.into()),
        }
        .map_err(|err| err.of(caller.provider));
        self.cache.put(key, flat, &answer);
        answer
    }
    async fn read(&self, cmd: Command, permit: Permit, flat: bool) -> Answer {
        let unreadable = || {
            Failure::new(
                Code::ProviderUnavailable,
                "The yt-dlp output could not be read.",
            )
        };
        let mut process = self.start(cmd, permit)?;
        let (stdout, stderr) = process.pipes().map_err(|_| unreadable())?;
        let (out, err) = tokio::try_join!(capture(stdout, MAX_OUTPUT), capture(stderr, MAX_ERRORS))
            .map_err(|_| unreadable())?;
        if !process.wait().await.map_err(|_| unreadable())?.success() {
            return Err(classify::query(&String::from_utf8_lossy(&err.0)).into());
        }
        if !out.1 {
            return Err(unreadable());
        }
        out.0
            .split(|b| *b == b'\n')
            .map(<[u8]>::trim_ascii)
            .filter(|line| line.starts_with(b"{"))
            .map(|line| {
                serde_json::from_slice::<Value>(line)
                    .map(|v| Info::read(&v, flat))
                    .map_err(|_| unreadable())
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Arc::new)
    }

    /// Transfer one stream into `job.dir`. Returns the file and its size.
    pub async fn download(
        &self,
        caller: &Caller<'_>,
        job: Transfer<'_>,
    ) -> Result<(PathBuf, u64), Failure> {
        let mut cmd = self.command(caller);
        if let Some(path) = job.ffmpeg {
            cmd.arg("--ffmpeg-location").arg(path);
        }
        // The attempt is the working directory and not part of the output
        // template, because yt-dlp expands %, $ and ~ in there.
        cmd.current_dir(job.dir).args([
            "--no-playlist",
            "--no-simulate",
            "--no-mtime",
            "--newline",
            "--progress",
            "--progress-template",
            TEMPLATE,
            "--retries",
            &self.retries,
            "--fragment-retries",
            &self.retries,
            "-f",
            job.selector,
            "-o",
            "source.%(ext)s",
        ]);
        if !job.rate_limit.trim().is_empty() {
            cmd.args(["--limit-rate", job.rate_limit.trim()]);
        }
        if let Some(budget) = job.budget {
            cmd.args(["--max-filesize", &budget.max_bytes.to_string()]);
        }
        cmd.arg("--").arg(job.url);

        let result = match (caller.gate.enter(caller.provider.family()).await, job.budget) {
            (Err(err), _) => Err(err.into()),
            (Ok(permit), None) => self.transfer(cmd, permit, &job).await,
            // The time budget starts once the session is free.
            (Ok(permit), Some(budget)) => {
                timeout(budget.timeout, self.transfer(cmd, permit, &job))
                    .await
                    .unwrap_or_else(|_| {
                        Err(Failure::new(
                            Code::TransferBudgetExceeded,
                            "The combined stream did not finish within the transfer time budget and was stopped.",
                        ))
                    })
            }
        };
        result.map_err(|err| err.of(caller.provider))
    }
    async fn transfer(
        &self,
        cmd: Command,
        permit: Permit,
        job: &Transfer<'_>,
    ) -> Result<(PathBuf, u64), Failure> {
        let broken = || {
            Failure::new(
                Code::DownloadFailed,
                "The yt-dlp output could not be captured.",
            )
        };
        let over_budget = || {
            Failure::new(
                Code::TransferBudgetExceeded,
                "The stream exceeds the transfer budget and was stopped.",
            )
        };
        let mut process = self.start(cmd, permit)?;
        let (stdout, stderr) = process.pipes().map_err(|_| broken())?;
        let progress = async {
            let mut refused = false;
            let mut reader = BufReader::new(stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                let read = (&mut reader)
                    .take(64 << 10)
                    .read_until(b'\n', &mut line)
                    .await
                    .map_err(|_| broken())?;
                if read == 0 {
                    return Ok::<_, Failure>(refused);
                }
                let text = String::from_utf8_lossy(&line);
                let Some(report) = text.strip_prefix(MARKER) else {
                    // yt-dlp refuses an announced size and still exits with 0.
                    refused |= text.to_lowercase().contains("larger than max-filesize");
                    continue;
                };
                let Some(report) = Progress::parse(report) else {
                    continue;
                };
                if job
                    .budget
                    .is_some_and(|b| report.downloaded_bytes > b.max_bytes)
                {
                    return Err(over_budget());
                }
                if let Some(progress) = job.progress {
                    progress(report);
                }
            }
        };
        let errors = async { capture(stderr, MAX_ERRORS).await.map_err(|_| broken()) };
        let (refused, errors) = tokio::try_join!(progress, errors)?;
        if !process.wait().await.map_err(|_| broken())?.success() {
            return Err(classify::download(&String::from_utf8_lossy(&errors.0)).into());
        }
        if refused {
            return Err(over_budget());
        }
        let (path, size) = output(job.dir).await?;
        // A segmented stream announces no size. Only the file settles it.
        if job.budget.is_some_and(|b| size > b.max_bytes) {
            return Err(over_budget());
        }
        Ok((path, size))
    }
}

pub(super) struct Transfer<'a> {
    pub url: &'a str,
    pub dir: &'a Path,
    pub selector: &'a str,
    pub rate_limit: &'a str,
    pub ffmpeg: Option<&'a Path>,
    pub budget: Option<Budget>,
    pub progress: Option<&'a (dyn Fn(Progress) + Send + Sync)>,
}

impl Progress {
    /// yt-dlp prints NA for values it does not know.
    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<f64> = line
            .trim()
            .split('|')
            .map(|f| f.trim().parse().unwrap_or_default())
            .collect();
        let [done, total, estimate, speed, eta] = fields[..] else {
            return None;
        };
        let total = if total > 0.0 { total } else { estimate };
        Some(Self {
            downloaded_bytes: done as u64,
            total_bytes: total as u64,
            percent: if total > 0.0 {
                (done / total * 100.0).min(100.0)
            } else {
                0.0
            },
            speed_bytes_per_s: speed,
            eta_seconds: eta as u64,
        })
    }
}

/// An attempt never adopts files of an earlier one, and yt-dlp would resume a
/// partial file of another stream.
pub(super) async fn prepare(dir: &Path) -> Result<(), Failure> {
    let refused = |_| {
        Failure::new(
            Code::Internal,
            "The attempt directory is missing or already used.",
        )
    };
    let meta = tokio::fs::symlink_metadata(dir).await.map_err(refused)?;
    if !dir.is_absolute() || !meta.is_dir() || !sources(dir).await.map_err(refused)?.is_empty() {
        return Err(refused(io::ErrorKind::AlreadyExists.into()));
    }
    Ok(())
}
async fn sources(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries = tokio::fs::read_dir(dir).await?;
    let mut found = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        if entry.file_name().as_encoded_bytes().starts_with(b"source.") {
            found.push(entry.path());
        }
    }
    Ok(found)
}
async fn output(dir: &Path) -> Result<(PathBuf, u64), Failure> {
    let missing = || {
        Failure::new(
            Code::DownloadFailed,
            "yt-dlp produced no usable output file.",
        )
    };
    let mut files = sources(dir).await.map_err(|_| missing())?;
    files.retain(|path| {
        path.file_name()
            .and_then(|name| name.to_str()?.strip_prefix("source."))
            .is_some_and(|ext| {
                !matches!(ext, "" | "part" | "ytdl")
                    && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            })
    });
    let [path] = &files[..] else {
        return Err(missing());
    };
    let meta = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| missing())?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(missing());
    }
    Ok((path.clone(), meta.len()))
}
