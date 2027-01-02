//! Read-only views: status, the release check and the update dry run.
use crate::discovery::{self, Guard, Health, Service, check_guard, guard_id};
use crate::engine::{Database, Deploy, Engine};
use crate::process::Ctx;
use crate::project::{Config, Lock, State, Status, choose_compose, effective, read_env};
use crate::release::GitHub;
use crate::update::{check_cli, verify_images_resolve};
use crate::util::{Channel, Error, Result, Version};
use crate::{Global, err, out};

// --- Update channel -----------------------------------------------------------

/// The channel in use and where it comes from: the flag for this run, else the
/// setting chosen in the UI, else stable. The setting is never written here.
pub struct Choice {
    pub channel: Channel,
    source: String,
    /// The setting, where one is stored and the flag was used.
    overridden: Option<Channel>,
}

impl Choice {
    /// `stored` is empty when no channel was ever chosen.
    pub fn resolve(flag: &str, stored: Result<String>) -> Result<Choice> {
        let choice = |channel, source: &str| Choice {
            channel,
            source: source.to_owned(),
            overridden: None,
        };
        if !flag.trim().is_empty() {
            let set = stored.ok().filter(|s| !s.is_empty());
            return Ok(Choice {
                overridden: set.and_then(|s| Channel::parse(&s).ok()),
                ..choice(Channel::parse(flag)?, "--channel flag")
            });
        }
        let default = |why: &str| choice(Channel::Stable, &format!("default ({why})"));
        Ok(match stored {
            Err(_) => default("installation setting could not be read"),
            Ok(s) if s.is_empty() => default("no channel chosen"),
            Ok(s) => match Channel::parse(&s) {
                Ok(channel) => choice(channel, "installation setting"),
                Err(_) => default(&format!("stored value {s:?} is not a channel")),
            },
        })
    }

    pub fn of_installation(flag: &str, ctx: Ctx, deploy: Option<&Deploy>) -> Result<Choice> {
        let stored = match deploy {
            Some(d) => Database::configured(&read_env(&d.dir)).update_channel(ctx, d),
            None => Err(Error::Message("no installation to read".into())),
        };
        Choice::resolve(flag, stored)
    }

    pub fn describe(&self) {
        let (channel, source) = (self.channel, &self.source);
        let note = match channel {
            Channel::Stable => "",
            Channel::Development => " (prereleases)",
        };
        out!("Update channel:            {channel}{note} [{source}]\n");
        if let Some(stored) = self.overridden.filter(|stored| *stored != channel) {
            out!(
                "Note:                      --channel {channel} overrides the installation setting \"{stored}\" for this run only; the UI keeps showing \"{stored}\".\n"
            );
        }
    }
}

// --- status -------------------------------------------------------------------

fn service_line(label: &str, service: Option<&Service>, known: bool, health: Option<&str>) {
    let text = match service {
        _ if !known => "unknown".to_owned(),
        None => "not found".to_owned(),
        Some(found) => match health.unwrap_or(&found.health) {
            "" | "none" => found.state.clone(),
            health => format!("{} ({health})", found.state),
        },
    };
    out!("{label:<18} {text}\n");
}

pub fn status(ctx: Ctx, global: &Global, save: bool) -> Result<i32> {
    let project = global.project.as_path();
    let env = read_env(project);
    let stored = Config::load(project);
    let compose = match choose_compose(project, &global.file, &stored.compose_file, false) {
        Ok(compose) => compose,
        Err(e) => {
            err!("error: {e}\n");
            return Ok(1);
        }
    };
    let engine = (!compose.ambiguous)
        .then(|| Engine::choose(ctx, project, &compose.file, &global.engine, &stored.engine));
    let two_engines = matches!(engine, Some(Err(Error::AmbiguousEngine)));
    let deploy = engine
        .and_then(Result::ok)
        .map(|engine| Deploy::new(engine, project, &compose.file));
    let deploy = deploy.as_ref();

    let url = discovery::base_url(ctx, &global.base_url, &stored.base_url, deploy, &env);
    let services = deploy.and_then(|d| discovery::services(ctx, d));
    let mut health = url.as_ref().and_then(|u| discovery::health(ctx, u).ok());
    if let (Some(health), Some(d)) = (&mut health, deploy)
        && health.version.is_empty()
    {
        health.version = discovery::backend_version(ctx, d).unwrap_or_default();
    }
    let db = Database::configured(&env);
    let schema = deploy.and_then(|d| db.schema(ctx, d).ok()).unwrap_or(0);
    let queue = deploy.and_then(|d| db.queue(ctx, d).ok());
    let guard = guard_id(&env).map_or(Guard::Unavailable, |id| check_guard(ctx, deploy, &id));

    out!("YTMDL STATUS\n============\n");
    out!("Project:          {}\n", global.project_as_given);
    if compose.ambiguous {
        out!(
            "Compose:          [ambiguous]\n  [!] Multiple candidate compose files detected: {}\n      (Inspection requires explicit --file or status --save)\n",
            compose.candidates.join(", ")
        );
    } else {
        out!("Compose:          {}\n", compose.file);
    }
    if two_engines {
        out!(
            "Engine:           [ambiguous]\n  [!] Multiple container engines detected (docker, podman)\n      (Inspection requires explicit --engine or status --save)\n"
        );
    } else if let Some(d) = deploy {
        let version = d.engine.compose_version(ctx);
        out!(
            "Engine:           {} ({})\n",
            d.engine.name(),
            version.as_deref().unwrap_or("unknown")
        );
    } else {
        out!("Engine:           unavailable\n");
    }

    let configured = match env.get("YTMDL_VERSION").map(String::as_str) {
        None | Some("") => "unknown",
        Some(version) => version,
    };
    out!("Application:      ");
    match &health {
        None => out!("{configured} (configured, backend unreachable)\n"),
        Some(h) if h.version.is_empty() => {
            out!("{configured} (configured, running version unknown)\n");
        }
        Some(h) if h.mismatches(configured) => out!(
            "{} (VERSION MISMATCH: configured is {configured})\n",
            h.version
        ),
        Some(h) => out!("{}\n", h.version),
    }
    if schema > 0 {
        out!("Database schema:  {schema}\n");
    } else {
        out!("Database schema:  unknown\n");
    }

    let service = |name: &str| services.as_ref().and_then(|s| s.get(name));
    let known = services.is_some();
    let reported = health.as_ref().map(|h| h.status.as_str());
    let reported = reported.filter(|status| !status.is_empty());
    let database = health
        .as_ref()
        .filter(|h| !h.database_ok)
        .map(|_| "unhealthy");
    service_line("Backend:", service("backend"), known, reported);
    service_line("Frontend:", service("frontend"), known, None);
    service_line("Database:", service("db"), known, database);

    out!("Storage:          available\nStorage Guard:    {guard}\n");
    match queue {
        Some((active, pending)) => {
            out!("Queue:            responsive ({active} active, {pending} pending)\n");
        }
        None => out!("Queue:            unknown (database unreachable)\n"),
    }
    if let Some(holder) = Lock::holder(project) {
        let since = holder.since.format("%H:%M:%S UTC");
        out!(
            "Update lock:      held by PID {} since {since}\n",
            holder.pid
        );
    }
    match State::load(project) {
        Ok(None) => out!("Update state:     idle\n"),
        Err(e) => out!("Update state:     unreadable ({e})\n"),
        Ok(Some(state)) => {
            let updated = state.updated_at.format("%Y-%m-%d %H:%M:%S UTC");
            out!("Update state:     {} (updated: {updated})\n", state.status);
            if state.status == Status::RecoveryRequired {
                out!(
                    "  [!] RECOVERY REQUIRED: {}\n      Run 'ytmdlctl recover status' to inspect recovery options.\n",
                    state.last_error
                );
            } else if state.status.is_interrupted() {
                out!(
                    "  [!] Interrupted update transaction detected! Status: {}\n",
                    state.status
                );
            }
        }
    }

    if !save {
        return Ok(0);
    }
    let missing = match (deploy, url) {
        _ if compose.ambiguous => "with ambiguous or missing compose file",
        (None, _) => "with ambiguous or unavailable engine",
        (_, None) => "without a resolvable base URL",
        (Some(d), Some(base_url)) => {
            let config = Config {
                config_version: 1,
                compose_file: compose.file,
                engine: d.engine.name().into(),
                base_url,
            };
            if let Err(e) = config.save(project) {
                err!("error saving config: {e}\n");
                return Ok(1);
            }
            out!("Configuration saved to .ytmdl/config.json\n");
            return Ok(0);
        }
    };
    err!("error: cannot save configuration {missing}\n");
    Ok(1)
}

// --- check --------------------------------------------------------------------

pub fn check(ctx: Ctx, global: &Global, channel: &str, target: &str) -> Result<i32> {
    let project = global.project.as_path();
    let deploy = global.deploy(ctx, false).ok();
    let choice = match Choice::of_installation(channel, ctx, deploy.as_ref()) {
        Ok(choice) => choice,
        Err(e) => {
            err!("ytmdlctl check: {e}\n");
            return Ok(2);
        }
    };
    let asked = match global.base_url.as_str() {
        "" => None,
        url => discovery::normalize_url(url)
            .and_then(|url| discovery::health(ctx, &url))
            .ok(),
    };
    let current = asked
        .map(|health| health.version)
        .filter(|version| !version.is_empty())
        .or_else(|| read_env(project).remove("YTMDL_VERSION"))
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "0.15.0".into());
    let installed = Version::parse(&current).unwrap_or_else(|_| {
        err!("warning: current version {current:?} is not valid semver\n");
        Version::default()
    });

    let github = GitHub::new();
    let explicit = !target.trim().is_empty();
    let release = if explicit {
        github.tagged(ctx, target, choice.channel)
    } else {
        github.newest(ctx, choice.channel)
    };
    out!("YTMDL UPDATE CHECK\n==================\n");
    choice.describe();
    out!("Current version:           {current}\n");
    let release = match release {
        Ok(release) => release,
        // A failed lookup is never reported as "up to date".
        Err(e) => {
            err!(
                "error checking releases on the {} channel: {e}\n",
                choice.channel
            );
            return Ok(1);
        }
    };
    let offered = Version::parse(&release.version)?;
    let manifest = release
        .has_manifest()
        .then(|| github.manifest(ctx, &release));

    let label = match choice.channel {
        _ if explicit => "Requested release:",
        Channel::Development => "Latest prerelease:",
        Channel::Stable => "Latest public release:",
    };
    let prerelease = !offered.pre.is_empty();
    let note = if prerelease { " (prerelease)" } else { "" };
    out!("{label:<26} {}{note}\n", release.version);
    let state = if installed < offered {
        "update available"
    } else if installed > offered {
        "installed version is newer than this channel offers; nothing is downgraded (return only via 'ytmdlctl rollback' or 'ytmdlctl recover restore')"
    } else {
        "up to date"
    };
    out!("State:                     {state}\n");
    out!("Managed update metadata:   ");
    match &manifest {
        None => out!("unavailable (no release-manifest.json)\n"),
        Some(Err(e)) => out!("invalid ({e})\n"),
        Some(Ok(m)) => {
            out!("available (manifest v{} verified)\n", m.manifest_version);
            if !m.source_commit.is_empty() {
                out!("Source commit:             {}\n", m.source_commit);
            }
        }
    }
    if !release.html_url.is_empty() {
        out!("Release URL:               {}\n", release.html_url);
    }
    if choice.channel == Channel::Development
        && !explicit
        && let Ok(stable) = github.latest(ctx).and_then(|r| Version::parse(&r.version))
        && stable > offered
        && stable > installed
    {
        out!("Newer stable release:      {stable} (switch to the stable channel to install it)\n");
    }
    if installed < offered {
        let version = &release.version;
        let command = format!(
            "ytmdlctl update --channel {} --target {version}",
            choice.channel
        );
        out!("\nTo update, run on this host:\n  {command} --dry-run\n  {command}\n");
        if prerelease {
            out!("  (use ytmdlctl {version} from the same release, verified against SHA256SUMS)\n");
        }
    }
    Ok(0)
}

// --- update --dry-run ------------------------------------------------------------

pub fn dry_run(ctx: Ctx, global: &Global, channel: &str, target: &str) -> Result<i32> {
    let project = global.project.as_path();
    let env = read_env(project);
    let stored = Config::load(project);
    let mut blocked: Vec<String> = vec![];

    if let Some(holder) = Lock::holder(project) {
        blocked.push(format!("update lock currently held by PID {}", holder.pid));
    }
    match State::load(project) {
        Ok(Some(state)) if state.status.is_interrupted() => blocked.push(format!(
            "interrupted update transaction detected (status: {}); recovery required",
            state.status
        )),
        // The update itself refuses these two as well.
        Ok(Some(state)) if state.status == Status::RecoveryRequired => blocked.push(format!(
            "system is in RECOVERY_REQUIRED state ({}); run 'ytmdlctl recover status'",
            state.last_error
        )),
        Err(e) => blocked.push(format!("failed checking update state: {e}")),
        Ok(_) => {}
    }

    let file = choose_compose(project, &global.file, &stored.compose_file, true)
        .map(|compose| compose.file)
        .map_err(|e| blocked.push(format!("compose resolution failed: {e}")))
        .unwrap_or_default();
    let engine = Engine::choose(ctx, project, &file, &global.engine, &stored.engine);
    match &engine {
        Err(e) => blocked.push(format!("engine resolution failed: {e}")),
        Ok(engine) => {
            if let Err(e) = engine.check_provider(ctx) {
                blocked.push(e.to_string());
            }
        }
    }
    let engine = engine.ok();
    let deploy = engine
        .filter(|_| !file.is_empty())
        .map(|engine| Deploy::new(engine, project, &file));
    let deploy = deploy.as_ref();

    let services = deploy.and_then(|d| discovery::services(ctx, d));
    let url = discovery::base_url(ctx, &global.base_url, &stored.base_url, deploy, &env);
    let health = match url.map(|url| discovery::health(ctx, &url)) {
        None => {
            blocked.push("could not resolve base URL for health check".into());
            None
        }
        Some(Err(e)) => {
            blocked.push(format!("backend HTTP health check failed: {e}"));
            None
        }
        Some(Ok(mut health)) => {
            if health.version.is_empty() {
                let unknown = "the running backend version could not be determined";
                match deploy.map(|d| discovery::backend_version(ctx, d)) {
                    Some(Ok(version)) => health.version = version,
                    Some(Err(e)) => blocked.push(format!("{unknown}: {e}")),
                    None => blocked.push(format!(
                        "{unknown}: the health answer names none and no container engine is available to ask the backend"
                    )),
                }
            }
            if !health.is_ok() {
                blocked.push(format!("backend health is {}", health.status));
            }
            if !health.database_ok {
                blocked.push("backend reports database unhealthy".into());
            }
            Some(health)
        }
    };

    let db = Database::configured(&env);
    let schema = deploy.and_then(|d| db.schema(ctx, d).ok()).unwrap_or(0);
    let active_jobs = deploy
        .and_then(|d| db.queue(ctx, d).ok())
        .map_or(0, |(active, _)| active);
    let guard = guard_id(&env).map_or(Guard::Unavailable, |id| check_guard(ctx, deploy, &id));
    if !guard.allows_update() {
        blocked.push(format!("storage guard verification failed: {guard}"));
    }

    let configured = env.get("YTMDL_VERSION").map_or("", String::as_str);
    if let Some(h) = health.as_ref().filter(|h| h.mismatches(configured)) {
        blocked.push(format!(
            "version mismatch: running backend is {}, but configured YTMDL_VERSION is {configured}",
            h.version
        ));
    }
    let current = [
        health.as_ref().map_or("", |h| h.version.as_str()),
        configured,
    ]
    .into_iter()
    .find(|version| !version.is_empty())
    .unwrap_or("0.15.0");
    let installed = Version::parse(current).ok();
    if installed.is_none() {
        blocked.push(format!(
            "running backend version {current:?} is not a valid semver release; managed update requires a release version"
        ));
    }

    let choice = match Choice::of_installation(channel, ctx, deploy) {
        Ok(choice) => choice,
        Err(e) => {
            err!("ytmdlctl update: {e}\n");
            return Ok(2);
        }
    };
    let github = GitHub::new();
    let release = match target.trim() {
        "" => github.newest(ctx, choice.channel),
        tag => github.tagged(ctx, tag, choice.channel),
    };
    let manifest = match &release {
        Err(e) => {
            blocked.push(format!(
                "failed resolving the target release on the {} channel: {e}",
                choice.channel
            ));
            None
        }
        Ok(release) => match check_cli(crate::VERSION, &release.version) {
            Err(e) => {
                blocked.push(e.to_string());
                None
            }
            Ok(()) => github
                .manifest(ctx, release)
                .map_err(|e| {
                    blocked.push(format!(
                        "failed downloading/validating release-manifest.json: {e}"
                    ));
                })
                .ok(),
        },
    };
    let path = manifest.as_ref().map(|m| m.upgrade_path(schema));
    if let Some(m) = &manifest {
        if let Err(e) = m.check_eligible(current) {
            blocked.push(format!("upgrade ineligible: {e}"));
        }
        let version = &m.release_version;
        if let (Some(installed), Ok(target)) = (&installed, Version::parse(version))
            && target <= *installed
        {
            blocked.push(format!(
                "target version {version} must be strictly greater than current version {current} (downgrade not allowed; return only via 'ytmdlctl rollback' or 'ytmdlctl recover restore')"
            ));
        }
        if let Some(Err(e)) = &path
            && schema > 0
        {
            blocked.push(format!("schema compatibility error: {e}"));
        }
        for key in &m.required_env {
            if effective(key, &env).is_empty() {
                blocked.push(format!("missing required configuration: {key}"));
            }
        }
        if let Some(d) = deploy.filter(|d| d.is_ghcr())
            && let Err(e) = verify_images_resolve(ctx, d, m)
        {
            blocked.push(e.to_string());
        }
    }

    out!("YTMDL UPDATE DRY RUN\n\nDeployment\n----------\n");
    choice.describe();
    let or_unresolved = |text: &str| match text {
        "" => "[unresolved]".to_owned(),
        text => text.to_owned(),
    };
    out!("Compose: {}\n", or_unresolved(&file));
    out!(
        "Engine:  {}\n\n",
        or_unresolved(engine.map_or("", Engine::name))
    );
    let or_unknown = |schema: i64| match schema {
        ..=0 => "unknown".to_owned(),
        schema => schema.to_string(),
    };
    let healthy = |ok: bool| if ok { "healthy" } else { "unhealthy" };
    let frontend_runs = services
        .as_ref()
        .and_then(|s| s.get("frontend"))
        .is_some_and(|s| s.state == "running");
    out!("Current\n-------\nVersion:       {current}\n");
    out!("Schema:        {}\n", or_unknown(schema));
    out!(
        "Backend:       {}\n",
        healthy(health.as_ref().is_some_and(Health::is_ok))
    );
    out!(
        "Frontend:      {}\n",
        if frontend_runs { "healthy" } else { "unknown" }
    );
    out!(
        "Database:      {}\n",
        healthy(health.as_ref().is_some_and(|h| h.database_ok))
    );
    out!("Storage Guard: {guard}\nActive jobs:   {active_jobs}\n\n");

    let version = match (&manifest, &release) {
        (Some(m), _) => &m.release_version,
        (None, Ok(release)) => &release.version,
        _ => "unknown",
    };
    let prerelease = Version::parse(version).is_ok_and(|v| !v.pre.is_empty());
    let note = if prerelease { " (prerelease)" } else { "" };
    out!("Target\n------\nVersion:           {version}{note}\n");
    out!(
        "Schema:            {}\n",
        or_unknown(manifest.as_ref().map_or(0, |m| m.target_schema))
    );
    match &manifest {
        None => out!("Managed metadata:  missing or invalid\n\n"),
        Some(m) => {
            if !m.source_commit.is_empty() {
                out!("Source commit:     {}\n", m.source_commit);
            }
            let rollback = match &path {
                Some(Ok(path)) => path.rollback_classification.as_str(),
                _ if m.rollback_classification.is_empty() => "unknown",
                _ => m.rollback_classification.as_str(),
            };
            out!(
                "Managed metadata:  verified\nRollback:          {}\n\n",
                rollback.replace('_', " ")
            );
        }
    }
    out!(
        "Planned later actions\n---------------------\nDatabase backup\nPull + verify target images\nUpdate configured version\nRecreate application containers\nVerify health\n\nRESULT:\n"
    );
    if !blocked.is_empty() {
        out!("BLOCKED\n");
        for reason in blocked {
            out!("  - [BLOCKED] {reason}\n");
        }
        return Ok(1);
    }
    if active_jobs > 0 {
        out!("WARNING\n  - [WARNING] {active_jobs} active download jobs in progress\n");
    } else {
        out!("READY\n");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_wins_over_the_setting_and_that_over_stable() {
        let resolve = |flag: &str, stored: &str| {
            let choice = Choice::resolve(flag, Ok(stored.into())).unwrap();
            (choice.channel, choice.source, choice.overridden)
        };
        let dev = Channel::Development;
        assert_eq!(
            resolve("stable", "development"),
            (Channel::Stable, "--channel flag".into(), Some(dev))
        );
        assert_eq!(
            resolve("", "development"),
            (dev, "installation setting".into(), None)
        );
        for stored in ["", "nightly"] {
            assert_eq!(resolve("", stored).0, Channel::Stable);
        }
        let unreadable = Choice::resolve("", Err(Error::Cancelled)).unwrap();
        assert_eq!(unreadable.channel, Channel::Stable);
        assert!(Choice::resolve("nightly", Ok(String::new())).is_err());
    }
}
