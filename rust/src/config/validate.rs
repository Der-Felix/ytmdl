use super::{Config, MINUTE};
use std::net::IpAddr;

/// Two years. A larger HSTS age is a unit mistake that browsers would remember.
const MAX_HSTS_AGE: i64 = 2 * 365 * 24 * 60 * 60;

/// filepath.Clean for Unix paths.
fn clean(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            ".." if rooted => {}
            part => parts.push(part),
        }
    }
    let joined = parts.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

fn network(value: &str) -> bool {
    let Some((ip, bits)) = value.split_once('/') else {
        return value.parse::<IpAddr>().is_ok();
    };
    let Ok(ip) = ip.parse::<IpAddr>() else {
        return false;
    };
    bits.bytes().all(|b| b.is_ascii_digit())
        && bits
            .parse::<u8>()
            .is_ok_and(|v| v <= if ip.is_ipv4() { 32 } else { 128 })
}

impl Config {
    pub(super) fn normalise(&mut self) -> Result<(), String> {
        for value in [
            &mut self.logging.level,
            &mut self.logging.format,
            &mut self.providers.default_metadata,
            &mut self.providers.default_media,
        ] {
            *value = value.trim().to_lowercase();
        }
        self.database.url = self.database.url.trim().into();
        let cookies = self.media_sessions.cookie_dir.trim();
        self.media_sessions.cookie_dir = if cookies.is_empty() {
            String::new()
        } else {
            clean(cookies)
        };
        self.server.web_dir = self.server.web_dir.trim().into();
        for path in [
            &mut self.library.path,
            &mut self.downloads.temp_dir,
            &mut self.server.web_dir,
        ] {
            if path.is_empty() {
                continue;
            }
            if !path.starts_with('/') {
                let base = std::env::current_dir()
                    .ok()
                    .and_then(|dir| dir.into_os_string().into_string().ok())
                    .ok_or("current directory is unavailable")?;
                *path = format!("{base}/{path}");
            }
            *path = clean(path);
        }
        Ok(())
    }

    pub(super) fn validate(&mut self, errors: &mut Vec<String>) {
        let mut check = |valid: bool, message: &str| {
            if !valid {
                errors.push(message.into());
            }
        };

        let c = &self.server;
        check(!c.address.is_empty(), "server.address must not be empty");
        check(
            !c.shutdown_timeout.is_zero(),
            "server.shutdown_timeout must be greater than zero",
        );
        check(
            (0..=MAX_HSTS_AGE).contains(&c.hsts_max_age),
            "server.hsts_max_age must be between 0 and 63072000 seconds",
        );
        check(
            c.max_request_bytes >= 1024,
            "server.max_request_bytes must be at least 1024",
        );
        check(
            c.trusted_proxies.iter().all(|v| network(v)),
            "server.trusted_proxies contains an invalid IP address or CIDR",
        );

        let c = &self.database;
        if c.url.is_empty() {
            check(
                false,
                "database.url must not be empty; set MUSICDL_DATABASE_URL",
            );
        } else {
            match url::Url::parse(&c.url) {
                Ok(url) => {
                    check(
                        matches!(url.scheme(), "postgres" | "postgresql"),
                        "database.url must use the postgres:// scheme",
                    );
                    check(
                        url.host_str().is_some_and(|host| !host.is_empty()),
                        "database.url must name a host",
                    );
                }
                Err(_) => check(false, "database.url is not a valid URL"),
            }
            check(
                (1..=64).contains(&c.max_conns),
                "database.max_conns must be between 1 and 64",
            );
            check(
                (0..=c.max_conns).contains(&c.min_conns),
                "database.min_conns must be between 0 and database.max_conns",
            );
            check(
                ![c.connect_timeout, c.startup_timeout, c.startup_backoff]
                    .iter()
                    .any(|v| v.is_zero()),
                "database connect_timeout, startup_timeout and startup_backoff must be greater than zero",
            );
        }

        check(
            !self.library.path.is_empty(),
            "library.path must not be empty",
        );
        let c = &self.downloads;
        check(
            (1..=16).contains(&c.concurrent),
            "downloads.concurrent must be between 1 and 16",
        );
        check(
            (0..=1000).contains(&c.max_waiting_jobs_per_user),
            "downloads.max_waiting_jobs_per_user must be between 0 (no limit) and 1000",
        );
        check(
            (0..=10).contains(&c.max_retries),
            "downloads.max_retries must be between 0 and 10",
        );
        let c = &self.matching;
        check(
            (0.0..=100.0).contains(&c.min_score),
            "matching.min_score must be between 0 and 100",
        );
        check(
            (1..=50).contains(&c.candidate_limit),
            "matching.candidate_limit must be between 1 and 50",
        );
        check(
            c.duration_tolerance_ms >= 0,
            "matching.duration_tolerance_ms must not be negative",
        );
        check(
            matches!(
                self.logging.level.as_str(),
                "debug" | "info" | "warn" | "error"
            ),
            "logging.level must be debug, info, warn or error",
        );
        check(
            matches!(self.logging.format.as_str(), "json" | "text"),
            "logging.format must be json or text",
        );

        let c = &self.subscriptions;
        check(
            c.sync_interval >= MINUTE,
            "subscriptions.sync_interval must be at least 1m",
        );
        check(
            c.check_interval >= MINUTE,
            "subscriptions.check_interval must be at least 1m",
        );
        check(
            c.check_interval <= c.sync_interval,
            "subscriptions.check_interval must not exceed subscriptions.sync_interval",
        );
        check(
            c.retry_interval >= MINUTE,
            "subscriptions.retry_interval must be at least 1m",
        );
        check(
            !c.sync_timeout.is_zero(),
            "subscriptions.sync_timeout must be greater than zero",
        );
        check(
            (1..=200).contains(&c.batch_size),
            "subscriptions.batch_size must be between 1 and 200",
        );

        let c = &self.providers.deezer;
        if c.enabled {
            check(
                c.requests_per_second > 0.0 && c.requests_per_second <= 10.0,
                "providers.deezer.requests_per_second must be above 0 and at most 10",
            );
            check(
                (1..=50).contains(&c.burst),
                "providers.deezer.burst must be between 1 and 50",
            );
            check(
                (0..=10).contains(&c.max_retries),
                "providers.deezer.max_retries must be between 0 and 10",
            );
            check(
                !c.retry_backoff.is_zero(),
                "providers.deezer.retry_backoff must be greater than zero",
            );
            check(
                c.max_retry_backoff >= c.retry_backoff && c.max_retry_backoff <= MINUTE,
                "providers.deezer.max_retry_backoff must be between retry_backoff and 1m",
            );
        }
        check(
            self.providers.youtube.requests_per_second >= 0.0,
            "providers.youtube.requests_per_second must not be negative",
        );
        check(
            self.providers.ytmusic.requests_per_second >= 0.0,
            "providers.ytmusic.requests_per_second must not be negative",
        );

        let c = &self.media_sessions;
        check(
            (1..=10).contains(&c.max_leases_per_session),
            "media_sessions.max_leases_per_session must be between 1 and 10",
        );
        check(
            c.session_requests_per_second > 0.0 && c.session_requests_per_second <= 10.0,
            "media_sessions.session_requests_per_second must be above 0 and at most 10",
        );
        check(
            (1..=20).contains(&c.session_burst),
            "media_sessions.session_burst must be between 1 and 20",
        );
        check(
            c.global_requests_per_second > 0.0 && c.global_requests_per_second <= 20.0,
            "media_sessions.global_requests_per_second must be above 0 and at most 20",
        );
        check(
            (1..=50).contains(&c.global_burst),
            "media_sessions.global_burst must be between 1 and 50",
        );

        let word = |v: &str, extra: &[u8]| {
            !v.is_empty()
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b) || extra.contains(&b))
        };
        let clients = self.tools.player_clients.trim();
        check(
            clients.is_empty() || word(clients, b",+"),
            "tools.player_clients contains invalid characters",
        );
        let c = &mut self.update;
        if c.enabled {
            if c.repository.is_empty() {
                c.repository = "Der-Felix/ytmdl".into();
            }
            check(
                c.repository
                    .split_once('/')
                    .is_some_and(|(owner, name)| word(owner, b".") && word(name, b".")),
                "update.repository must be in the format owner/repo",
            );
            c.check_interval = c.check_interval.max(5 * MINUTE);
        }

        // Missing credentials make the provider unavailable, not the server.
        let c = &mut self.providers.spotify;
        c.enabled &= !c.client_id.0.is_empty() && !c.client_secret.0.is_empty();
    }
}
