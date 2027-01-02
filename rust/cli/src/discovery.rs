//! What the running installation says about itself. Read-only.
use crate::engine::{Database, Deploy};
use crate::fail;
use crate::process::{Ctx, Get, Input, get};
use crate::project::{Env, effective};
use crate::util::{Context, Error, Result, loose_json, lossy, strip_v};
use regex::Regex;
use reqwest::redirect::Policy;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use url::{Host, Url};

// --- Base URL ------------------------------------------------------------------

/// A usable http(s) address; wildcard addresses become loopback.
pub fn normalize_url(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        fail!("empty URL");
    }
    if raw.contains(char::is_control) {
        fail!("invalid URL: control character");
    }
    let (scheme, rest) = raw.split_once("://").unwrap_or(("http", raw));
    let host = if rest.starts_with(':') {
        "127.0.0.1"
    } else {
        ""
    };
    let mut url = Url::parse(&format!("{scheme}://{host}{rest}")).context("invalid URL")?;
    if !matches!(url.scheme(), "http" | "https") {
        fail!(
            "unsupported URL scheme {:?} (only http and https supported)",
            url.scheme()
        );
    }
    let wildcard = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_unspecified(),
        _ => false,
    };
    if wildcard {
        url.set_host(Some("127.0.0.1")).context("invalid URL")?;
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// The flag, the stored choice, the published frontend port, then .env.
/// `None` when an explicit or stored address is unusable.
pub fn base_url(
    ctx: Ctx,
    explicit: &str,
    stored: &str,
    deploy: Option<&Deploy>,
    env: &Env,
) -> Option<String> {
    for wanted in [explicit, stored] {
        if !wanted.is_empty() {
            return normalize_url(wanted).ok();
        }
    }
    let published = deploy
        .and_then(|d| d.compose(ctx, &["port", "frontend", "8080"]).ok())
        .and_then(|done| normalize_url(&done.text()).ok());
    let configured = || {
        let port: u16 = env.get("YTMDL_HOST_PORT")?.trim().parse().ok()?;
        Some(format!("http://127.0.0.1:{port}"))
    };
    published
        .or_else(configured)
        .or_else(|| Some("http://127.0.0.1:8080".into()))
}

// --- HTTP ------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Health {
    pub status: String,
    /// Empty from server 1.15 on, which does not tell it without a session.
    pub version: String,
    pub database_ok: bool,
}

impl Health {
    pub fn is_ok(&self) -> bool {
        self.status == "ok"
    }
    pub fn mismatches(&self, configured: &str) -> bool {
        !self.version.is_empty()
            && !configured.is_empty()
            && strip_v(&self.version) != strip_v(configured)
    }
}

/// Asks `/api/v1/health`. The answer of an unhealthy server counts as an answer.
pub fn health(ctx: Ctx, base: &str) -> Result<Health> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Check {
        ok: bool,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Data {
        status: String,
        version: String,
        checks: BTreeMap<String, Check>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Body {
        data: Data,
    }
    let origin = |url: &Url| (url.host_str().map(str::to_owned), url.port());
    let redirects = Policy::custom(move |attempt| {
        if attempt.previous().len() >= 3 {
            return attempt.error("too many redirects during health check");
        }
        if origin(attempt.url()) != origin(&attempt.previous()[0]) {
            return attempt.error("cross-origin redirect rejected for health check");
        }
        attempt.follow()
    });
    let response = get(
        ctx,
        Get {
            url: &format!("{}/api/v1/health", base.trim_end_matches('/')),
            // Differs from the "ytmdlctl/<word>" of 1.14 and older, to which a
            // 1.15 server still tells its version.
            user_agent: &format!("ytmdlctl/{} (version-by-exec)", crate::VERSION),
            headers: &[],
            timeout: Duration::from_secs(10),
            redirects,
            limit: 64 * 1024,
        },
    )
    .context("health request failed")?;
    let Body { data } = loose_json(&response.body).context("invalid health response JSON")?;
    Ok(Health {
        database_ok: data.checks.get("database").is_some_and(|check| check.ok),
        status: data.status,
        version: data.version,
    })
}

/// Repeats `attempt` every half second until it succeeds, the time is up or
/// the operator interrupts.
fn retry<T>(ctx: Ctx, limit: Duration, mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let end = Instant::now() + limit;
    loop {
        ctx.check()?;
        match attempt() {
            Err(_) if Instant::now() < end => ctx.sleep(Duration::from_millis(500)),
            result => return result,
        }
    }
}

pub fn wait_healthy(
    ctx: Ctx,
    base: &str,
    limit: Duration,
    accept: fn(&Health) -> bool,
) -> Result<Health> {
    retry(ctx, limit, || {
        let health = health(ctx, base)?;
        if !accept(&health) {
            fail!("backend health is {:?}", health.status);
        }
        Ok(health)
    })
}

/// `working` also requires a success status, not only an answer.
pub fn wait_frontend(ctx: Ctx, base: &str, working: bool, limit: Duration) -> Result {
    retry(ctx, limit, || {
        let response = get(
            ctx,
            Get {
                url: base,
                user_agent: "",
                headers: &[],
                timeout: Duration::from_secs(5),
                redirects: Policy::limited(10),
                limit: 0,
            },
        )?;
        if working && !(200..400).contains(&response.status) {
            fail!("frontend HTTP status {}", response.status);
        }
        Ok(())
    })
}

// --- Backend container --------------------------------------------------------------

static RELEASE_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?(dev|[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.+-]+)?)$").expect("valid pattern")
});

/// Asks the running backend binary, which answers without reading its
/// configuration or the database.
pub fn backend_version(ctx: Ctx, deploy: &Deploy) -> Result<String> {
    let binary = "/app/musicdl";
    let ctx = ctx.timeout(Duration::from_secs(30));
    let version = deploy
        .exec(ctx, "backend", Input::None, &[binary, "-version"])
        .context(format!(
            "running {binary} -version in the backend container failed"
        ))?
        .text();
    if !RELEASE_VERSION.is_match(&version) {
        // The output is not repeated: it is unknown text from a container.
        fail!("{binary} -version in the backend container printed no version");
    }
    Ok(version)
}

/// The version health names, or else the one the container names. An unknown
/// version is an error: no comparison may pass because one side is missing.
pub fn running_version(ctx: Ctx, deploy: &Deploy, health: &Health) -> Result<String> {
    match health.version.trim() {
        "" => backend_version(ctx, deploy).context(
            "the running backend version could not be determined: the health answer names none and asking the backend container failed",
        ),
        version => Ok(version.to_owned()),
    }
}

// --- Storage guard -----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    Verified,
    Missing,
    Mismatch,
    Disabled,
    Unavailable,
}

impl Guard {
    /// A configured guard that is not proven blocks the update.
    pub fn allows_update(self) -> bool {
        matches!(self, Guard::Verified | Guard::Disabled)
    }
}

impl std::fmt::Display for Guard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Guard::Verified => "verified",
            Guard::Missing => "missing",
            Guard::Mismatch => "mismatch",
            Guard::Disabled => "disabled",
            Guard::Unavailable => "unavailable",
        })
    }
}

/// The configured identity under any of its three names; they must agree.
pub fn guard_id(env: &Env) -> Result<String> {
    let mut identity = "";
    for key in [
        "YTMDL_STORAGE_GUARD_ID",
        "MUSICDL_STORAGE_GUARD_ID",
        "YTDM_STORAGE_GUARD_ID",
    ] {
        let value = env.get(key).map_or("", |v| v.trim());
        let value = value.strip_prefix("ytmdl-storage:").unwrap_or(value);
        if value.is_empty() {
            continue;
        }
        if !identity.is_empty() && identity != value {
            fail!("conflicting configured storage guard identities");
        }
        identity = value;
    }
    Ok(identity.trim().to_owned())
}

/// Constant: the expected identity arrives on stdin, never inside the script.
const GUARD_SCRIPT: &str = r#"read -r EXPECTED
FILE="/music/.ytmdl-storage-id"
if [ ! -f "$FILE" ]; then exit 2; fi
ACTUAL=$(cat "$FILE" | tr -d '\r\n')
if [ "$ACTUAL" = "$EXPECTED" ] || [ "$ACTUAL" = "ytmdl-storage:$EXPECTED" ] || [ "ytmdl-storage:$ACTUAL" = "$EXPECTED" ]; then
    exit 0
else
    exit 3
fi"#;

/// Only the container's own mount counts; a path on the host proves nothing.
pub fn check_guard(ctx: Ctx, deploy: Option<&Deploy>, identity: &str) -> Guard {
    if identity.is_empty() {
        return Guard::Disabled;
    }
    let Some(deploy) = deploy else {
        return Guard::Unavailable;
    };
    let input = format!("{identity}\n");
    let probe = ["sh", "-c", GUARD_SCRIPT];
    match deploy.exec(ctx, "backend", Input::Text(&input), &probe) {
        Ok(_) => Guard::Verified,
        Err(e) if e.code == 2 => Guard::Missing,
        Err(e) if e.code == 3 => Guard::Mismatch,
        Err(_) => Guard::Unavailable,
    }
}

// --- Database -----------------------------------------------------------------------

impl Database {
    /// As configured in .env.
    pub fn configured(env: &Env) -> Database {
        Self::named(|key| env.get(key).cloned().unwrap_or_default())
    }

    /// As configured in the process environment or .env.
    pub fn effective(env: &Env) -> Database {
        Self::named(|key| effective(key, env))
    }

    fn named(read: impl Fn(&str) -> String) -> Database {
        let or_default = |key| match read(key) {
            value if value.is_empty() => "ytmdl".to_owned(),
            value => value,
        };
        Database {
            user: or_default("POSTGRES_USER"),
            name: or_default("POSTGRES_DB"),
        }
    }

    pub fn validate(&self) -> Result {
        if !is_identifier(&self.user) {
            fail!("invalid database user {:?}", self.user);
        }
        if !is_identifier(&self.name) {
            fail!("invalid database name {:?}", self.name);
        }
        Ok(())
    }

    fn read(&self, ctx: Ctx, deploy: &Deploy, sql: &str, failure: &str) -> Result<String> {
        self.validate()?;
        let done = deploy
            .query(ctx, &self.user, &self.name, sql)
            .context(failure)?;
        Ok(done.text())
    }

    pub fn schema(&self, ctx: Ctx, deploy: &Deploy) -> Result<i64> {
        let raw = self.read(ctx, deploy, SCHEMA_SQL, "failed executing schema query")?;
        raw.parse().map_err(|_| {
            Error::Message(format!(
                "invalid schema version {raw:?} returned by database"
            ))
        })
    }

    /// The channel chosen in the UI; empty when none was ever chosen.
    pub fn update_channel(&self, ctx: Ctx, deploy: &Deploy) -> Result<String> {
        let sql =
            "SELECT COALESCE((SELECT value FROM settings WHERE key = 'updates.channel'), '');";
        self.read(ctx, deploy, sql, "failed reading the update channel")
    }

    pub fn accounts(&self, ctx: Ctx, deploy: &Deploy) -> Result<i64> {
        let sql = "SELECT count(*) FROM users;";
        let raw = self.read(ctx, deploy, sql, "failed counting accounts")?;
        raw.parse().map_err(|_| {
            Error::Message(format!(
                "invalid account count {raw:?} returned by database"
            ))
        })
    }

    /// Running and unfinished jobs.
    pub fn queue(&self, ctx: Ctx, deploy: &Deploy) -> Result<(i64, i64)> {
        let active = "SELECT count(*) FROM jobs WHERE status IN ('downloading', 'tagging', 'finalizing', 'matching', 'resolving_artist', 'resolving_releases', 'resolving_tracks', 'deduplicating');";
        let pending =
            "SELECT count(*) FROM jobs WHERE status NOT IN ('completed', 'failed', 'cancelled');";
        let count = |sql, what| -> Result<i64> {
            self.read(ctx, deploy, sql, &format!("failed querying {what} jobs"))?
                .parse()
                .context(format!("invalid {what} jobs count from database"))
        };
        Ok((count(active, "active")?, count(pending, "pending")?))
    }

    /// Waits up to ten seconds until no application transaction is running.
    pub fn wait_quiescent(&self, ctx: Ctx, deploy: &Deploy) -> Result {
        let sql = format!(
            "SELECT count(*) FROM pg_stat_activity WHERE datname = {} AND pid <> pg_backend_pid() AND state = 'active' AND application_name NOT IN ('ytmdlctl', 'pg_dump', 'psql');",
            literal(&self.name)
        );
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let failure = "failed executing database quiescence query";
            let raw = self.read(ctx, deploy, &sql, failure)?;
            let count: i64 = raw
                .parse()
                .context(format!("invalid active writer count {raw:?} from database"))?;
            if count == 0 {
                return Ok(());
            }
            if Instant::now() > end {
                fail!(
                    "database {:?} has {count} active writer transaction(s) still in progress",
                    self.name
                );
            }
            ctx.sleep(Duration::from_millis(200));
            ctx.check()?;
        }
    }
}

pub const SCHEMA_SQL: &str = "SELECT COALESCE(MAX(version), 0) FROM schema_migrations;";

/// Names that are safe unquoted, so quoting them needs no escaping.
fn is_identifier(name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    name.len() <= 63
        && name.chars().all(word)
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && !name.is_empty()
}

pub fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

// --- Setup token -----------------------------------------------------------------------

static SETUP_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""?setup_token"?\s*[:=]\s*"?([0-9a-f]{40})\b"#).expect("valid pattern")
});

/// Every start without an account logs a new token; only the last one is valid.
pub fn latest_setup_token(log: &str) -> Option<&str> {
    let found = SETUP_TOKEN.captures_iter(log).last()?;
    Some(found.get(1)?.as_str())
}

// --- Services -----------------------------------------------------------------------------

pub struct Service {
    pub state: String,
    pub health: String,
}
pub type Services = BTreeMap<String, Service>;

pub fn services(ctx: Ctx, deploy: &Deploy) -> Option<Services> {
    if let Ok(done) = deploy.compose(ctx, &["ps", "--format", "json"]) {
        let found = services_from_json(&done.stdout);
        if !found.is_empty() {
            return Some(found);
        }
    }
    let table = deploy.compose(ctx, &["ps"]).ok()?;
    Some(services_from_table(&lossy(&table.stdout)))
}

/// One JSON array, or one JSON object per line.
fn services_from_json(data: &[u8]) -> Services {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Row {
        service: String,
        name: String,
        state: String,
        status: String,
        health: String,
    }
    let rows: Vec<Row> = loose_json(data).unwrap_or_else(|_| {
        data.split(|b| *b == b'\n')
            .filter_map(|line| loose_json(line).ok())
            .collect()
    });
    let clean = |text: &str| text.trim().to_lowercase();
    rows.into_iter()
        .filter_map(|row| {
            let name = [&row.service, &row.name]
                .into_iter()
                .map(|n| n.trim())
                .find(|n| !n.is_empty())?;
            let status = clean(&row.status);
            let state = match clean(&row.state) {
                state if !state.is_empty() => state,
                _ if status.contains("up") => "running".into(),
                _ => "unknown".into(),
            };
            let health = match clean(&row.health) {
                health if !health.is_empty() => health,
                _ => health_in(&status).into(),
            };
            Some((name.to_owned(), Service { state, health }))
        })
        .collect()
}

fn health_in(status: &str) -> &'static str {
    [
        ("(healthy)", "healthy"),
        ("(unhealthy)", "unhealthy"),
        ("(health: starting)", "starting"),
    ]
    .iter()
    .find(|(mark, _)| status.contains(mark))
    .map_or("none", |(_, health)| health)
}

/// The fallback for engines without JSON output. Columns can hold spaces, so
/// the service is looked up by name and only the status text is interpreted.
fn services_from_table(table: &str) -> Services {
    let mut lines = table.lines().filter(|l| !l.trim().is_empty());
    let header: Vec<_> = lines.next().unwrap_or("").split_whitespace().collect();
    let column = |name: &str| header.iter().position(|h| h.eq_ignore_ascii_case(name));
    let (service, status) = (column("SERVICE"), column("STATUS"));
    let mut found = Services::new();
    for line in lines {
        let fields: Vec<_> = line.split_whitespace().collect();
        match service.and_then(|i| fields.get(i)) {
            Some(name) => {
                let text = status
                    .and_then(|i| fields.get(i..))
                    .unwrap_or_default()
                    .join(" ")
                    .to_lowercase();
                let state = if text.contains("up") {
                    "running"
                } else {
                    "stopped"
                };
                found.insert(
                    (*name).to_owned(),
                    Service {
                        state: state.into(),
                        health: health_in(&text).into(),
                    },
                );
            }
            None => {
                for name in ["backend", "frontend", "db"] {
                    if line.contains(name) {
                        let text = line.to_lowercase();
                        found.insert(
                            name.into(),
                            Service {
                                state: "running".into(),
                                health: health_in(&text).into(),
                            },
                        );
                    }
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_normalized() {
        for (raw, url) in [
            ("0.0.0.0:8080", "http://127.0.0.1:8080"),
            ("[::]:8080", "http://127.0.0.1:8080"),
            (":9000", "http://127.0.0.1:9000"),
            (" https://music.test/app/ ", "https://music.test/app"),
            ("http://localhost:8080", "http://localhost:8080"),
        ] {
            assert_eq!(normalize_url(raw).unwrap(), url);
        }
        for bad in ["", "ftp://x", "0.0.0.0:1\n[::]:1", "http://"] {
            assert!(normalize_url(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn guard_names_must_agree() {
        let env = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<Env>()
        };
        assert_eq!(guard_id(&env(&[])).unwrap(), "");
        let same = [
            ("YTMDL_STORAGE_GUARD_ID", "ytmdl-storage:a"),
            ("MUSICDL_STORAGE_GUARD_ID", "a"),
        ];
        assert_eq!(guard_id(&env(&same)).unwrap(), "a");
        let other = [
            ("YTMDL_STORAGE_GUARD_ID", "a"),
            ("YTDM_STORAGE_GUARD_ID", "b"),
        ];
        assert!(guard_id(&env(&other)).is_err());
        assert_eq!(check_guard(Ctx::BACKGROUND, None, "a"), Guard::Unavailable);
    }

    #[test]
    fn only_the_last_complete_token_counts() {
        let (old, new) = ("a".repeat(40), "b".repeat(40));
        let log = format!("x setup_token={old}\n{{\"setup_token\":\"{new}\"}}\nsetup_token=short");
        assert_eq!(latest_setup_token(&log), Some(new.as_str()));
        assert_eq!(latest_setup_token("setup_token=1234"), None);
    }

    #[test]
    fn services_are_read_from_every_format() {
        let array = br#"[{"Service":"backend","State":"running","Health":""},{"Name":"db","Status":"Up 2s (healthy)"}]"#;
        let found = services_from_json(array);
        assert_eq!(found["backend"].health, "none");
        assert_eq!(
            (found["db"].state.as_str(), found["db"].health.as_str()),
            ("running", "healthy")
        );
        let lines =
            b"{\"Service\":\"backend\",\"State\":\"exited\"}\nnoise\n{\"Service\":\"db\"}\n";
        assert_eq!(services_from_json(lines)["backend"].state, "exited");
        assert_eq!(services_from_json(lines)["db"].state, "unknown");
        let table =
            "NAME SERVICE STATUS\nx-1 backend Up 3 minutes (unhealthy)\nx-2 db Exited (1)\n";
        let found = services_from_table(table);
        assert_eq!(found["backend"].health, "unhealthy");
        assert_eq!(found["db"].state, "stopped");
    }

    #[test]
    fn identifiers_are_plain_names() {
        assert!(is_identifier("ytmdl_1") && is_identifier("_x"));
        for bad in ["", "1a", "a-b", "a b", "a\"", "ä", &"a".repeat(64)] {
            assert!(!is_identifier(bad), "{bad}");
        }
        assert_eq!(literal("o'x"), "'o''x'");
    }
}
