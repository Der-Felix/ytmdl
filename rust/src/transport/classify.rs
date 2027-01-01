//! Maps what yt-dlp prints on standard error to an error code. Messages are
//! fixed texts, so stored errors never carry addresses, paths or tool output.
use regex::Regex;
use std::sync::LazyLock;
use ytmdl_server::apperr::Code;

pub(super) struct Verdict {
    pub code: Code,
    pub message: &'static str,
    /// No format matched. Reads the same for one video without audio and for a
    /// tool that fails on every video.
    pub no_format: bool,
}

const BOT: &[&str] = &["not a bot", "bot verification", "bot challenge"];
const NETWORK: &[&str] = &[
    "timed out",
    "connection reset",
    "temporary failure in name resolution",
    "network is unreachable",
    "connection refused",
];
const CHALLENGE: &[&str] = &[
    "challenge solving failed",
    "signature solving failed",
    "nsig extraction failed",
    "signature extraction failed",
];
/// Wording that can mean the session itself is not accepted.
const SESSION_HINTS: &[&str] = &[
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
const TEMPORARY_HINTS: &[&str] = &[
    "try again",
    "temporar",
    "later",
    "rate-limit",
    "rate limit",
    "service unavailable",
];

fn any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| text.contains(p))
}

/// Statements of the ERROR lines without the extractor and the item ID.
fn errors(stderr: &str) -> String {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^ERROR:\s*(\[[^\]]*\]\s*[^\s:]*:\s*)?").expect("static pattern")
    });
    stderr
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("ERROR:"))
        .map(|l| PREFIX.replace(l, ""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Drop warnings together with their unprefixed continuation lines.
fn without_warnings(stderr: &str) -> String {
    const WARNINGS: [&str; 2] = ["WARNING:", "Deprecated Feature:"];
    if !any(stderr, &WARNINGS) {
        return stderr.to_owned();
    }
    let mut warning = false;
    let mut kept = Vec::new();
    for line in stderr.lines() {
        let text = line.trim();
        if WARNINGS.iter().any(|p| text.starts_with(p)) {
            warning = true;
            continue;
        }
        if text.starts_with("ERROR:") || text.starts_with('[') {
            warning = false;
        } else if warning || text.is_empty() {
            continue;
        }
        kept.push(line);
    }
    kept.join("\n")
}

fn no_format(text: &str) -> bool {
    any(
        text,
        &["requested format is not available", "no suitable format"],
    )
}

/// The platform refuses this one item because of its age gate. Signs of an
/// outage or a challenge next to it win.
fn age_restricted(all: &str, errors: &str) -> bool {
    !any(all, NETWORK)
        && !any(all, BOT)
        && !all.contains("captcha")
        && (any(
            errors,
            &["confirm your age", "age-restricted", "age restriction"],
        ) || errors.contains("verify your age")
            && errors.contains("old enough")
            && !any(errors, SESSION_HINTS))
}

/// yt-dlp itself says it could not get at the formats, so every item fails.
/// A challenge warning alone may be followed by a working fallback.
fn extraction_broken(stderr: &str) -> bool {
    let errors = errors(stderr).to_lowercase();
    let all = stderr.to_lowercase();
    any(&errors, CHALLENGE)
        || no_format(&errors) && (any(&all, CHALLENGE) || all.contains("only images are available"))
}

pub(super) fn query(stderr: &str) -> Verdict {
    let text = without_warnings(stderr).to_lowercase();
    let errors = errors(&without_warnings(stderr)).to_lowercase();
    let has = |phrases: &[&str]| any(&text, phrases);
    let (code, message) = if has(&[
        "session has been rate-limited",
        "session rate-limited",
        "session rate limited",
    ]) {
        (
            Code::SessionRateLimited,
            "The media session was rate limited.",
        )
    } else if has(&[
        "http error 429",
        "too many requests",
        "rate-limit",
        "rate limit",
        "rate_limit",
        "try again later",
    ]) {
        (
            Code::ProviderRateLimited,
            "The media provider rate limited the request.",
        )
    } else if has(BOT) {
        (
            Code::SessionBotChallenge,
            "The media session encountered a bot challenge.",
        )
    } else if age_restricted(&text, &errors) {
        (
            Code::MediaAgeRestricted,
            "The media item is age-restricted and not accessible to this session context; it is skipped.",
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
            "The media item requires a paid subscription and is not accessible to this session context; it is skipped.",
        )
    } else if has(&[
        "sign in to confirm",
        "login required",
        "cookies are expired",
        "cookie has expired",
        "invalid cookies",
    ]) {
        (
            Code::SessionAuthFailed,
            "The media session requires authentication.",
        )
    } else if has(NETWORK) {
        (
            Code::ProviderUnavailable,
            "Network error contacting media provider.",
        )
    } else if extraction_broken(stderr) {
        (
            Code::ToolExtractionBroken,
            "yt-dlp could not get any audio format.",
        )
    } else if no_format(&text) {
        // The requeue filter finds these items by the start of this message.
        return Verdict {
            code: Code::TrackNotFound,
            message: "No usable audio format for candidate: requested format is not available.",
            no_format: true,
        };
    } else if has(&["drm protected"]) {
        (Code::TrackNotFound, "The media item is DRM protected.")
    } else if errors.contains("this video is unavailable")
        && !any(&errors, SESSION_HINTS)
        && !any(&errors, TEMPORARY_HINTS)
        || has(&[
            "video unavailable",
            "is not available",
            "private video",
            "removed by the uploader",
            "this video has been removed",
            "account associated with this video has been terminated",
        ])
    {
        (
            Code::MediaUnavailable,
            "The media item is unavailable; it is skipped.",
        )
    } else if has(&["unsupported url"]) {
        (Code::InvalidRequest, "The URL is not supported.")
    } else {
        (Code::ProviderUnavailable, "yt-dlp failed.")
    };
    Verdict {
        code,
        message,
        no_format: code == Code::ToolExtractionBroken,
    }
}

/// Like `query`, but an unexplained failure concerns only this transfer.
pub(super) fn download(stderr: &str) -> Verdict {
    let verdict = query(stderr);
    if verdict.code == Code::ProviderUnavailable
        && !any(&without_warnings(stderr).to_lowercase(), NETWORK)
    {
        return Verdict {
            code: Code::DownloadFailed,
            ..verdict
        };
    }
    verdict
}
