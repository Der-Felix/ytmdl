//! Credential probe: one yt-dlp metadata query. Its output stays in this module.
use super::{
    pool::Pool,
    session::{Status, Time},
};
use crate::auth::{Result, internal};
use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    time::timeout,
};
use ytmdl_server::apperr::{AppError, Code};

const TARGET: &str = "ytsearch1:Rick Astley Never Gonna Give You Up";
const LIMIT: Duration = Duration::from_secs(120);

pub(super) struct Prober {
    pub program: Option<PathBuf>,
    pub clients: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Probe {
    pub status: Status,
    #[serde(serialize_with = "super::stamp")]
    pub tested_at: Time,
    pub metadata_ok: bool,
    pub usable_audio_formats: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub failure_category: &'static str,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "super::stamp_some"
    )]
    pub cooldown_until: Option<Time>,
}

#[derive(Deserialize)]
struct Info {
    id: Option<String>,
    formats: Option<Vec<Format>>,
}
#[derive(Deserialize)]
struct Format {
    acodec: Option<String>,
    vcodec: Option<String>,
}
impl Format {
    /// yt-dlp names a codec, says "none", or leaves it out when it does not know.
    fn has_audio(&self) -> bool {
        let codec = |value: &Option<String>| match value.as_deref().unwrap_or_default().trim() {
            "" => None,
            name => Some(!name.eq_ignore_ascii_case("none")),
        };
        match codec(&self.acodec) {
            Some(known) => known,
            None => codec(&self.vcodec) == Some(false),
        }
    }
}

/// Ends the process and every helper it started.
struct Group(Option<u32>);
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.and_then(|pid| i32::try_from(pid).ok()) {
            // SAFETY: plain syscall. Until the group is disarmed, the leader or a
            // helper holding its pipes is alive, so the id is still ours.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

async fn read(mut source: impl AsyncRead + Unpin, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    (&mut source).take(limit + 1).read_to_end(&mut data).await?;
    if data.len() as u64 <= limit {
        return Ok(Some(data));
    }
    // Keep the pipe empty, or the process never exits.
    tokio::io::copy(&mut source, &mut tokio::io::sink()).await?;
    Ok(None)
}

impl Prober {
    async fn query(&self, program: &Path, cookie: &Path) -> Result<Vec<Info>> {
        let mut cmd = Command::new(program);
        // The child must not see database addresses or tokens of this process.
        cmd.env_clear()
            .envs(std::env::vars_os().filter(|(key, _)| {
                key.to_str().is_some_and(|key| {
                    matches!(key, "PATH" | "HOME" | "TMPDIR" | "LANG" | "SSL_CERT_FILE")
                        || key.to_ascii_lowercase().ends_with("_proxy")
                })
            }))
            .args(["--ignore-config", "--no-colors", "--socket-timeout", "30"])
            .arg("--cookies")
            .arg(cookie);
        if let Some(clients) = &self.clients {
            cmd.arg("--extractor-args")
                .arg(format!("youtube:player_client={clients}"));
        }
        // Without --ignore-no-formats-error, accepted credentials without a
        // usable stream would look like a failed query.
        let mut child = cmd
            .args([
                "--dump-json",
                "--no-playlist",
                "--no-warnings",
                "--ignore-no-formats-error",
                "--",
                TARGET,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| AppError::new(Code::ToolUnavailable, "yt-dlp could not be started."))?;
        let mut group = Group(child.id());
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let (Some(stdout), Some(stderr)) = (stdout, stderr) else {
            return Err(internal());
        };
        let (out, err, status) =
            tokio::join!(read(stdout, 32 << 20), read(stderr, 1 << 20), child.wait());
        group.0 = None;
        if !status.map_err(|_| internal())?.success() {
            let text = err.ok().flatten().unwrap_or_default();
            return Err(classify(&String::from_utf8_lossy(&text)));
        }
        let broken = || {
            AppError::new(
                Code::ProviderUnavailable,
                "The yt-dlp output could not be decoded.",
            )
        };
        let out = out.ok().flatten().ok_or_else(broken)?;
        out.split(|b| *b == b'\n')
            .map(<[u8]>::trim_ascii)
            .filter(|line| line.starts_with(b"{"))
            .map(|line| serde_json::from_slice(line).map_err(|_| broken()))
            .collect()
    }

    /// The report and, unless the credentials passed, the error behind it.
    pub(super) async fn probe(
        &self,
        pool: &Pool,
        id: &str,
        cookie: &Path,
    ) -> Result<(Probe, Option<AppError>)> {
        let program = self.program.as_deref().ok_or_else(|| {
            AppError::new(Code::ToolUnavailable, "Session prober is not configured.")
        })?;
        let result = async {
            // Waiting behind a download is not a provider failure.
            let _run = timeout(LIMIT, pool.execution(id)).await.map_err(|_| {
                AppError::new(Code::SessionInUse, "The media session stayed busy.")
            })??;
            timeout(LIMIT, self.query(program, cookie))
                .await
                .map_err(|_| {
                    AppError::new(Code::ProviderUnavailable, "The yt-dlp query timed out.")
                })?
        }
        .await;
        let mut probe = Probe {
            status: Status::Unknown,
            tested_at: pool.now(),
            metadata_ok: false,
            usable_audio_formats: false,
            failure_category: "",
            cooldown_until: None,
        };
        let infos = match result {
            Ok(infos) => infos,
            Err(e) => {
                let (status, hold) = match e.code {
                    Code::SessionRateLimited | Code::ProviderRateLimited => {
                        (Status::RateLimited, Some(TimeDelta::minutes(1)))
                    }
                    Code::SessionBotChallenge => (Status::BotChallenge, Some(TimeDelta::hours(24))),
                    Code::SessionAuthFailed => (Status::AuthFailed, None),
                    _ => (Status::Unknown, None),
                };
                probe.status = status;
                probe.cooldown_until = hold.map(|hold| probe.tested_at + hold);
                probe.failure_category = e.code.as_str();
                return Ok((probe, Some(e)));
            }
        };
        let info = infos
            .first()
            .filter(|i| i.id.as_ref().is_some_and(|id| !id.is_empty()));
        let error = match info {
            None => {
                probe.failure_category = "EMPTY_METADATA";
                Some((
                    Code::ProviderUnavailable,
                    "no metadata returned by provider",
                ))
            }
            Some(info) => {
                probe.metadata_ok = true;
                if info.formats.iter().flatten().any(Format::has_audio) {
                    probe.status = Status::Healthy;
                    probe.usable_audio_formats = true;
                    None
                } else {
                    probe.failure_category = "NO_USABLE_AUDIO_FORMATS";
                    Some((Code::MediaVerifyFailed, "no usable audio formats found"))
                }
            }
        };
        Ok((probe, error.map(|(code, text)| AppError::new(code, text))))
    }
}

fn any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

/// Maps yt-dlp's errors like the Go client. The process runs with --no-warnings,
/// so the warning rules are not needed here. Messages never quote the output.
fn classify(stderr: &str) -> AppError {
    const BOT: &[&str] = &["not a bot", "bot verification", "bot challenge"];
    const NETWORK: &[&str] = &[
        "timed out",
        "connection reset",
        "temporary failure in name resolution",
        "network is unreachable",
        "connection refused",
    ];
    const LOGIN: &[&str] = &[
        "sign in",
        "sign-in",
        "log in",
        "login",
        "cookie",
        "authenticat",
        "account",
        "not a bot",
        "captcha",
    ];
    // The id behind the extractor name is arbitrary text, not part of the statement.
    static LEAD: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^error:\s*(\[[^\]]*\]\s*[^\s:]*:\s*)?").expect("constant pattern")
    });
    let all = stderr.to_lowercase();
    let errors = all
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("error:"))
        .map(|line| LEAD.replace(line, ""))
        .collect::<Vec<_>>()
        .join("\n");
    let age = !any(&all, NETWORK)
        && !any(&all, &["captcha"])
        && (any(
            &errors,
            &["confirm your age", "age-restricted", "age restriction"],
        ) || errors.contains("verify your age")
            && errors.contains("old enough")
            && !any(&errors, LOGIN));
    let (code, message) = if any(
        &all,
        &[
            "session has been rate-limited",
            "session rate-limited",
            "session rate limited",
        ],
    ) {
        (
            Code::SessionRateLimited,
            "The media session hit a rate limit.",
        )
    } else if any(
        &all,
        &[
            "http error 429",
            "too many requests",
            "rate-limit",
            "rate limit",
            "rate_limit",
            "try again later",
        ],
    ) {
        (
            Code::ProviderRateLimited,
            "The media provider rate limited the request.",
        )
    } else if any(&all, BOT) {
        (
            Code::SessionBotChallenge,
            "The media session encountered a bot challenge.",
        )
    } else if age {
        (
            Code::MediaAgeRestricted,
            "The media item is age-restricted.",
        )
    } else if any(
        &errors,
        &[
            "available to music premium members",
            "available to youtube premium members",
            "only available to premium",
        ],
    ) {
        (
            Code::MediaPremiumRequired,
            "The media item requires a paid subscription.",
        )
    } else if any(
        &all,
        &[
            "sign in to confirm",
            "login required",
            "cookies are expired",
            "cookie has expired",
            "invalid cookies",
        ],
    ) {
        (
            Code::SessionAuthFailed,
            "The media session requires authentication.",
        )
    } else if any(&all, NETWORK) {
        (
            Code::ProviderUnavailable,
            "Network error contacting media provider.",
        )
    } else if any(
        &errors,
        &[
            "challenge solving failed",
            "signature solving failed",
            "nsig extraction failed",
            "signature extraction failed",
        ],
    ) {
        (
            Code::ToolExtractionBroken,
            "yt-dlp could not get any audio format.",
        )
    } else if any(
        &all,
        &[
            "requested format is not available",
            "no suitable format",
            "drm protected",
        ],
    ) {
        (Code::TrackNotFound, "No usable audio format for candidate.")
    } else if any(
        &all,
        &[
            "this video is unavailable",
            "video unavailable",
            "is not available",
            "private video",
            "removed by the uploader",
            "this video has been removed",
            "account associated with this video has been terminated",
        ],
    ) {
        (Code::MediaUnavailable, "The media item is unavailable.")
    } else if all.contains("unsupported url") {
        (Code::InvalidRequest, "The URL is not supported.")
    } else {
        (Code::ProviderUnavailable, "yt-dlp failed.")
    };
    AppError::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn errors_keep_their_scope() {
        for (text, code) in [
            ("ERROR: session rate-limited", Code::SessionRateLimited),
            ("ERROR: HTTP Error 429: x", Code::ProviderRateLimited),
            (
                "ERROR: [youtube] x: Sign in to confirm you’re not a bot",
                Code::SessionBotChallenge,
            ),
            (
                "ERROR: [youtube] x: Sign in to confirm your age",
                Code::MediaAgeRestricted,
            ),
            (
                "ERROR: [youtube] age-restricted: Login required",
                Code::SessionAuthFailed,
            ),
            (
                "ERROR: age-restricted\nread timed out",
                Code::ProviderUnavailable,
            ),
            (
                "ERROR: This is only available to Premium users",
                Code::MediaPremiumRequired,
            ),
            (
                "ERROR: n challenge solving failed",
                Code::ToolExtractionBroken,
            ),
            (
                "ERROR: Requested format is not available",
                Code::TrackNotFound,
            ),
            ("ERROR: Private video", Code::MediaUnavailable),
            ("ERROR: Unsupported URL: secret", Code::InvalidRequest),
            ("secret", Code::ProviderUnavailable),
            ("", Code::ProviderUnavailable),
        ] {
            let err = classify(text);
            assert_eq!(err.code, code, "{text}");
            assert!(!err.to_string().contains("secret"));
        }
    }
    #[test]
    fn unnamed_audio_codec_counts() {
        for (json, audio) in [
            (r#"{"vcodec":"none"}"#, true),
            (r#"{"acodec":"opus","vcodec":"avc1"}"#, true),
            (r#"{"acodec":null,"vcodec":"none"}"#, true),
            (r#"{"acodec":"none","vcodec":"none"}"#, false),
            (r#"{"vcodec":"avc1"}"#, false),
            (r#"{"format_id":"x"}"#, false),
        ] {
            let format: Format = serde_json::from_str(json).unwrap();
            assert_eq!(format.has_audio(), audio, "{json}");
        }
    }
}
