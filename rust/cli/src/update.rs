//! The managed update and the schema-neutral rollback.
//!
//! Safety law: previous containers return only when the database schema is
//! proven unchanged. Anything else ends in RECOVERY_REQUIRED.
use crate::backup;
use crate::discovery::{self, Guard, check_guard, guard_id, running_version};
use crate::engine::{Database, Deploy};
use crate::manifest::{Manifest, normalize_platform};
use crate::process::Ctx;
use crate::project::{State, Status, pinned_version, read_env, set_version};
use crate::release::GitHub;
use crate::util::{Channel, Context, Error, Result, Version, list, random_hex, strip_v};
use crate::{err, fail, out};
use chrono::Utc;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::BufRead;
use std::time::Duration;

/// Reads one answer; anything but y or yes, and the end of input, declines.
pub fn confirmed(question: &str) -> bool {
    out!("{question} [y/N]: ");
    let mut answer = String::new();
    let read = std::io::stdin().lock().read_line(&mut answer);
    read.is_ok() && matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Ties the CLI to the release it installs. A prerelease may change the update
/// contract itself, so only its own ytmdlctl may install it.
pub fn check_cli(cli: &str, target: &str) -> Result {
    let Ok(target) = Version::parse(target) else {
        fail!("target version {target:?} is not valid semver");
    };
    let Ok(own) = Version::parse(cli) else {
        err!(
            "warning: ytmdlctl {cli:?} is a development build; the release ships ytmdlctl {target} for this target.\n"
        );
        return Ok(());
    };
    if !target.pre.is_empty() && own != target {
        fail!(
            "prerelease {target} must be installed with ytmdlctl {target} from the same release (this is ytmdlctl {own}); download it from the release assets and verify it against SHA256SUMS"
        );
    }
    if own < target {
        err!(
            "warning: ytmdlctl {own} is older than the target {target}; the release ships the matching ytmdlctl {target}.\n"
        );
    }
    Ok(())
}

// --- Target images ----------------------------------------------------------------

/// Checks that Compose, host overrides included, would run exactly the
/// release images. Changes nothing. The configuration can hold secrets, so no
/// part of it is ever returned.
pub fn verify_images_resolve(ctx: Ctx, deploy: &Deploy, manifest: &Manifest) -> Result {
    #[derive(Deserialize)]
    struct Service {
        #[serde(default)]
        image: String,
    }
    #[derive(Deserialize)]
    struct Config {
        #[serde(default)]
        services: BTreeMap<String, Service>,
    }
    let failed = "target image resolution failed";
    let version = &manifest.release_version;
    let Ok(done) = deploy.config(ctx, version) else {
        fail!("{failed}: compose configuration unavailable");
    };
    let Ok(config) = serde_norway::from_slice::<Config>(&done.stdout) else {
        fail!("{failed}: invalid compose configuration");
    };
    for (name, image) in [
        ("backend", &manifest.images.backend),
        ("frontend", &manifest.images.frontend),
    ] {
        match config.services.get(name).map(|s| s.image.as_str()) {
            None | Some("") => fail!("{failed}: {name} service or image missing"),
            Some(found) if found != format!("{}:{version}", image.repository) => fail!(
                "{failed}: {name} image reference mismatch; check host image overrides before updating"
            ),
            Some(_) => {}
        }
    }
    Ok(())
}

/// Pulls the target images and proves that they are the released ones for
/// this platform. Returns their references.
fn stage_images(ctx: Ctx, deploy: &Deploy, manifest: &Manifest) -> Result<[String; 2]> {
    verify_images_resolve(ctx, deploy, manifest)?;
    let engine = deploy.engine;
    let platform = engine
        .platform(ctx)
        .context("failed detecting engine target platform")?;
    let images = [
        ("backend", &manifest.images.backend),
        ("frontend", &manifest.images.frontend),
    ];
    for (_, image) in images {
        image
            .expected_digests(&platform)
            .context("target image staging preflight blocked")?;
    }
    deploy
        .pull(ctx, &manifest.release_version)
        .context("target image pre-pull failed")?;
    let reference = |repository: &str| format!("{repository}:{}", manifest.release_version);
    for (name, image) in images {
        let reference = reference(&image.repository);
        if manifest.manifest_version >= 3 {
            let Some(own) = image.platforms.get(&platform) else {
                fail!("manifest v3 missing {name} platform {platform}");
            };
            engine
                .verify_release_image(ctx, &reference, &image.digest, &own.digest)
                .context(format!("{name} image dual digest verification failed"))?;
        } else {
            engine
                .image(ctx, &reference)
                .and_then(|pulled| {
                    pulled.verify_digest(&reference, &image.expected_digests(&platform)?)
                })
                .context(format!("{name} image digest mismatch"))?;
        }
    }
    for (name, image) in images {
        let pulled = engine
            .image(ctx, &reference(&image.repository))
            .and_then(|i| i.platform())
            .context(format!("failed inspecting {name} image platform"))?;
        if pulled != normalize_platform(&platform)? {
            fail!("{name} image platform mismatch: expected {platform}, got {pulled}");
        }
    }
    Ok(images.map(|(_, image)| reference(&image.repository)))
}

// --- Update -----------------------------------------------------------------------

pub struct Options<'a> {
    pub base_url: &'a str,
    pub channel: Channel,
    /// Empty for the newest release of the channel.
    pub target: &'a str,
    pub backup_dir: &'a str,
    pub assume_yes: bool,
}

pub fn update(ctx: Ctx, deploy: &Deploy, options: &Options) -> Result {
    let project = deploy.dir.as_path();
    // Preflight: nothing below changes the installation until it is confirmed.
    if let Ok(value) = std::env::var("YTMDL_VERSION")
        && !value.trim().is_empty()
    {
        fail!(
            "managed update blocked: YTMDL_VERSION is set in host process environment ({:?}); unset the host override before updating",
            value.trim()
        );
    }
    if !deploy.is_ghcr() {
        fail!(
            "managed updates are supported only for compose.ghcr.yaml: current compose file is {:?}",
            deploy.file
        );
    }
    deploy
        .engine
        .check_provider(ctx)
        .context("preflight engine compatibility check failed")?;
    if let Some(state) = State::load(project).context("failed checking update state")? {
        if state.status.is_interrupted() {
            fail!(
                "an interrupted update transaction is present (status {}, operation {}); run 'ytmdlctl rollback' or check 'ytmdlctl status' before starting a new update",
                state.status,
                state.operation_id
            );
        }
        if state.status == Status::RecoveryRequired {
            fail!(
                "system is in RECOVERY_REQUIRED state ({}); manual database recovery is required before updates can proceed",
                state.last_error
            );
        }
    }
    let current = pinned_version(project).context("preflight configuration check failed")?;
    let env = read_env(project);
    let db = Database::configured(&env);
    let schema = db
        .schema(ctx, deploy)
        .context("preflight database schema discovery failed")?;
    let mut health = discovery::health(ctx, options.base_url)
        .context("preflight backend health check failed")?;
    health.version = running_version(ctx, deploy, &health).map_err(|e| {
        format!(
            "preflight version check failed: {e}; update blocked until the running version is known"
        )
    })?;
    if health.mismatches(&current) {
        fail!(
            "version mismatch between running backend ({:?}) and configured .env ({current:?}); update blocked",
            health.version
        );
    }
    let identity = guard_id(&env)?;
    let guard = check_guard(ctx, Some(deploy), &identity);
    if !guard.allows_update() {
        fail!("preflight Storage Guard verification failed: status={guard}");
    }
    let active_jobs = db.queue(ctx, deploy).map_or(0, |(active, _)| active);

    let github = GitHub::new();
    let release = match options.target.trim() {
        "" => github.newest(ctx, options.channel),
        tag => github.tagged(ctx, tag, options.channel),
    }
    .and_then(|release| check_cli(crate::VERSION, &release.version).map(|()| release))
    .context("target release resolution failed")?;
    let target = release.version.clone();
    if Version::parse(&target)? <= Version::parse(&current)? {
        fail!(
            "target version {target:?} is not newer than current version {current:?}; downgrades are not supported. To return to an older release use the verified rollback ('ytmdlctl rollback', directly after an update) or restore a backup ('ytmdlctl recover status', 'ytmdlctl recover restore')"
        );
    }
    let manifest = github
        .manifest(ctx, &release)
        .context("release manifest validation failed")?;
    let blocked = "managed update blocked";
    manifest.check_eligible(&current).context(blocked)?;
    let path = manifest.upgrade_path(schema).context(blocked)?;
    for key in &manifest.required_env {
        if env.get(key).is_none_or(|value| value.trim().is_empty()) {
            fail!("{blocked}: missing required environment variable {key:?} in .env");
        }
    }

    let target_schema = manifest.target_schema;
    out!("\nYTMDL Update Preflight Summary\n==============================\n");
    out!("Current version: {current}\nTarget version:  {target}\n");
    out!(
        "Database schema: {schema} -> {target_schema} ({})\n",
        path.rollback_classification
    );
    let shown = if guard == Guard::Disabled {
        "disabled"
    } else {
        "VERIFIED"
    };
    out!("Storage Guard:   {shown}\nActive jobs:     {active_jobs}\nDatabase backup: enabled\n");
    if path.is_forward() {
        out!("\nWARNING: SCHEMA-FORWARD UPDATE ({schema} -> {target_schema})\n");
        out!(
            "- Backend service will be stopped prior to migration to ensure DB quiescence.\n- Once database schema reaches {target_schema}, automatic application rollback is disabled.\n- If post-migration issues arise, explicit 'ytmdlctl recover' workflows are provided.\n"
        );
    }
    out!("\n");
    if !options.assume_yes && !confirmed("Proceed with update?") {
        out!("Update cancelled.\n");
        return Err(Error::Cancelled);
    }

    // The way back: the previous images must still be here, by ID and digest.
    let previous = |name: &str, repository: &str| -> Result<(String, String, Vec<String>)> {
        let reference = format!("{repository}:{current}");
        let image = deploy.engine.image(ctx, &reference);
        let known = image.and_then(|i| Ok((i.id()?, i.repo_digests(&reference))));
        match known {
            Ok((id, digests)) => Ok((reference, id, digests)),
            Err(e) => fail!(
                "failed inspecting current {name} image ID ({reference}): {e} (previous image must remain locally available)"
            ),
        }
    };
    let (images, first) = (&manifest.images, |d: &[String]| {
        d.first().cloned().unwrap_or_default()
    });
    let backend = previous("backend", &images.backend.repository)?;
    let frontend = previous("frontend", &images.frontend.repository)?;
    let [target_backend, target_frontend] =
        stage_images(ctx, deploy, &manifest).context("target image staging failed")?;

    let now = Utc::now();
    let mut state = State {
        operation_id: format!("op_{}", random_hex(8)?),
        started_at: now,
        updated_at: now,
        current_version: current.clone(),
        target_version: target.clone(),
        compose_file: deploy.file.clone(),
        engine: deploy.engine.name().into(),
        base_url: options.base_url.into(),
        schema_before: schema,
        target_schema,
        rollback_classification: path.rollback_classification.clone(),
        previous_backend_digest: first(&backend.2),
        previous_backend_image: backend.0,
        previous_backend_image_id: backend.1,
        previous_backend_digests: backend.2,
        previous_frontend_digest: first(&frontend.2),
        previous_frontend_image: frontend.0,
        previous_frontend_image_id: frontend.1,
        previous_frontend_digests: frontend.2,
        target_backend_image: target_backend,
        target_backend_digest: images.backend.digest.clone(),
        target_frontend_image: target_frontend,
        target_frontend_digest: images.frontend.digest.clone(),
        ..State::default()
    };
    let transaction = Transaction {
        ctx,
        deploy,
        options,
        db: &db,
        identity: &identity,
    };
    transaction.prepare(&mut state, path.is_forward())?;
    if let Err(e) = transaction.replace(&mut state) {
        return Err(transaction.undo(&mut state, &e));
    }
    state.advance(Status::Success)?;
    state
        .save(project)
        .context("failed persisting SUCCESS state")?;
    out!(
        "\nYTMDL update complete!\nPrevious version: {current}\nCurrent version:  {target}\nDatabase schema:  {target_schema}\nBackup retained:  {}\n",
        state.backup_path
    );
    Ok(())
}

struct Transaction<'a> {
    ctx: Ctx,
    deploy: &'a Deploy,
    options: &'a Options<'a>,
    db: &'a Database,
    identity: &'a str,
}

impl Transaction<'_> {
    /// Backup, then a durable record of the change before the first change.
    fn prepare(&self, state: &mut State, forward: bool) -> Result {
        let Self { ctx, deploy, .. } = *self;
        let project = deploy.dir.as_path();
        let persist = |state: &mut State, to: Status| {
            state.advance(to)?;
            state
                .save(project)
                .context(format!("failed persisting {to} state"))
        };
        let (current, target) = (state.current_version.clone(), state.target_version.clone());
        let backup = || {
            backup::create(
                ctx,
                deploy,
                &backup::Options {
                    dir: self.options.backup_dir,
                    current: &current,
                    target: &target,
                    db: self.db,
                    locked: true,
                },
            )
        };
        if !forward {
            state.backup_path = backup().context("pre-update database backup failed")?.path;
            persist(state, Status::Prepared)?;
            return persist(state, Status::Mutating);
        }
        // A migration must not race the old backend, and neither may its backup.
        persist(state, Status::Quiescing)?;
        let quiesce = |state: &mut State| {
            out!("Stopping backend service to achieve database writer quiescence...\n");
            deploy
                .stop_backend(ctx)
                .context("failed stopping backend service")?;
            self.db
                .wait_quiescent(ctx, deploy)
                .context("pre-migration database quiescence check failed")?;
            state.backup_path = backup()
                .context("pre-migration database backup failed")?
                .path;
            persist(state, Status::Prepared)?;
            persist(state, Status::Migrating)
        };
        quiesce(state).map_err(|e| self.undo(state, &e))
    }

    fn replace(&self, state: &mut State) -> Result {
        let Self { ctx, deploy, .. } = *self;
        let (project, base) = (deploy.dir.as_path(), self.options.base_url);
        let target = state.target_version.clone();
        set_version(project, &target).context("failed updating .env")?;
        deploy
            .up(ctx, Some(&target), &["backend"])
            .context("failed recreating backend")?;
        state.advance(Status::Verifying)?;
        let _ = state.save(project);

        let limit = Duration::from_secs(60);
        let health = discovery::wait_healthy(ctx, base, limit, discovery::Health::is_ok)
            .context("backend health verification failed")?;
        let reported =
            running_version(ctx, deploy, &health).context("backend version verification failed")?;
        if strip_v(&reported) != target {
            fail!(
                "backend reported version mismatch: expected {target:?}, got {:?}",
                strip_v(&reported)
            );
        }
        self.verify_running("backend", &state.target_backend_digest)?;
        let schema = self
            .db
            .schema(ctx, deploy)
            .context("failed verifying database schema")?;
        if schema != state.target_schema {
            fail!(
                "CRITICAL_SCHEMA_DRIFT: expected schema {}, but database schema changed to {schema}",
                state.target_schema
            );
        }
        self.require_guard("Storage Guard verification failed")?;

        deploy
            .up(ctx, Some(&target), &["frontend"])
            .context("failed recreating frontend")?;
        discovery::wait_frontend(ctx, base, true, Duration::from_secs(30))
            .context("frontend HTTP reachability check failed")?;
        self.verify_running("frontend", &state.target_frontend_digest)?;
        self.require_guard("final Storage Guard check failed")?;
        self.db
            .queue(ctx, deploy)
            .context("final queue readability check failed")?;
        Ok(())
    }

    fn require_guard(&self, failure: &str) -> Result {
        let guard = check_guard(self.ctx, Some(self.deploy), self.identity);
        if !guard.allows_update() {
            fail!("{failure}: status={guard}");
        }
        Ok(())
    }

    fn verify_running(&self, service: &str, digest: &str) -> Result {
        let (ctx, engine) = (self.ctx, self.deploy.engine);
        let container = self
            .deploy
            .container(ctx, service)
            .context(format!("failed obtaining {service} container ID"))?;
        let (reference, _) = engine
            .container_image(ctx, &container)
            .context(format!("failed inspecting {service} container image"))?;
        engine
            .image(ctx, &reference)
            .and_then(|image| image.verify_digest(&reference, &[digest.to_owned()]))
            .context(format!(
                "running {service} image digest verification failed"
            ))
    }

    /// Rolls back, or demands recovery when the schema is not proven unchanged.
    /// Runs to its end even after an interrupt.
    fn undo(&self, state: &mut State, trigger: &Error) -> Error {
        let (deploy, project) = (self.deploy, self.deploy.dir.as_path());
        let background = Ctx::BACKGROUND;
        // Migrations commit one by one while the target backend starts. Only
        // after it is stopped does the schema read prove anything.
        let stopped = deploy.stop_backend(background.timeout(Duration::from_secs(120)));
        let read = self
            .db
            .schema(background.timeout(Duration::from_secs(15)), deploy);
        let actual = *read.as_ref().unwrap_or(&0);
        let doubt = match (read, stopped) {
            (Err(e), _) => Some(e.to_string()),
            (_, Err(e)) => Some(format!(
                "target backend could not be stopped before the schema check: {e}"
            )),
            _ => None,
        };
        let (before, backup) = (state.schema_before, state.backup_path.clone());
        let kept = if backup.is_empty() {
            "No backup was taken yet".to_owned()
        } else {
            format!("Database backup is preserved at {backup}")
        };
        if doubt.is_some() || actual != before {
            let doubt = doubt.map(|d| format!(", err: {d}")).unwrap_or_default();
            state.require_recovery(
                project,
                format!(
                    "update failed ({trigger}); database schema cannot be rolled back automatically (actual: {actual}, schema_before: {before}{doubt})"
                ),
            );
            return Error::Message(format!(
                "system requires manual recovery: update failed ({trigger}) and database schema is {actual} (expected {before}). Automatic rollback refused to protect database integrity. Run 'ytmdlctl recover status' for options. {kept}"
            ));
        }
        let version = state.current_version.clone();
        err!(
            "Update failed: {trigger}\nTriggering automatic schema-neutral rollback to {version} (database schema unchanged at {actual})...\n"
        );
        Error::Message(
            match restore_previous(deploy, self.options.base_url, state) {
                Ok(()) => format!(
                    "update failed and was rolled back to previous version: update failed ({trigger}); deployment restored to {version}"
                ),
                Err(e) => {
                    state.require_recovery(project, format!("automatic rollback failed: {e}"));
                    format!(
                        "system requires manual recovery: update failed ({trigger}) and automatic rollback failed ({e}). Run 'ytmdlctl recover status' for options. {kept}"
                    )
                }
            },
        )
    }
}

// --- Rollback -----------------------------------------------------------------------

pub fn rollback(ctx: Ctx, deploy: &Deploy, base_url: &str, assume_yes: bool) -> Result {
    let project = deploy.dir.as_path();
    let recorded = State::load(project)
        .context("failed loading update state")?
        .filter(|s| s.status != Status::Idle && !s.current_version.is_empty());
    let Some(mut state) = recorded else {
        fail!("no active or reversible transaction found in update-state.json");
    };
    if state.status == Status::RecoveryRequired {
        fail!(
            "automatic rollback blocked: system is in RECOVERY_REQUIRED state ({}). Run 'ytmdlctl recover status' for options",
            state.last_error
        );
    }
    let (version, before) = (state.current_version.clone(), state.schema_before);
    if state.status == Status::Prepared && pinned_version(project).is_ok_and(|v| v == version) {
        let _ = state.advance(Status::RolledBack);
        let _ = state.save(project);
        out!(
            "Transaction was in PREPARED state with zero deployment mutations. State marked rolled back.\n"
        );
        return Ok(());
    }
    let schema = Database::configured(&read_env(project)).schema(ctx, deploy);
    let problem = match schema {
        Ok(actual) if actual == before => None,
        Ok(actual) => Some(format!("database schema is {actual}")),
        Err(e) => Some(format!("database schema is unknown ({e})")),
    };
    if let Some(problem) = problem {
        fail!(
            "cannot rollback: {problem}, but transaction requires schema {before}; manual recovery required. Run 'ytmdlctl recover status' for options"
        );
    }
    for (name, reference) in [
        ("backend", &state.previous_backend_image),
        ("frontend", &state.previous_frontend_image),
    ] {
        deploy
            .engine
            .image(ctx, reference)
            .and_then(|image| image.id())
            .context(format!(
                "previous {name} image ({reference}) is not available locally"
            ))?;
    }
    if !assume_yes && !confirmed(&format!("Rollback to version {version} (schema {before})?")) {
        return Err(Error::Cancelled);
    }
    if let Err(e) = restore_previous(deploy, base_url, &mut state) {
        state.require_recovery(project, format!("rollback failed: {e}"));
        return Err(e);
    }
    out!("\nRollback complete! Restored to version {version} (schema {before})\n");
    Ok(())
}

/// Brings the previous version back. Bounded in time, and never stopped by an
/// interrupt: half a rollback is worse than a late one.
fn restore_previous(deploy: &Deploy, base_url: &str, state: &mut State) -> Result {
    let ctx = Ctx::BACKGROUND.timeout(Duration::from_secs(300));
    let project = deploy.dir.as_path();
    let version = state.current_version.clone();
    let _ = state.advance(Status::RollbackInProgress);
    let _ = state.save(project);
    set_version(project, &version).context(format!("failed reverting .env to {version}"))?;
    deploy
        .up(ctx, Some(&version), &["backend", "frontend"])
        .context("failed recreating previous containers")?;
    let limit = Duration::from_secs(60);
    let health = discovery::wait_healthy(ctx, base_url, limit, discovery::Health::is_ok)
        .context("restored backend health check failed")?;
    let reported =
        running_version(ctx, deploy, &health).context("restored backend version check failed")?;
    if strip_v(&reported) != strip_v(&version) {
        fail!(
            "restored backend reported version {:?}, expected {:?}",
            strip_v(&reported),
            strip_v(&version)
        );
    }
    discovery::wait_frontend(ctx, base_url, false, Duration::from_secs(30))
        .context("restored frontend reachability check failed")?;
    for (service, id, digests) in [
        (
            "backend",
            &state.previous_backend_image_id,
            &state.previous_backend_digests,
        ),
        (
            "frontend",
            &state.previous_frontend_image_id,
            &state.previous_frontend_digests,
        ),
    ] {
        verify_restored(ctx, deploy, service, id, digests)
            .context(format!("restored {service} image verification failed"))?;
    }
    let _ = state.advance(Status::RolledBack);
    let _ = state.save(project);
    Ok(())
}

/// The running image is the recorded one, by local ID or by any recorded digest.
fn verify_restored(
    ctx: Ctx,
    deploy: &Deploy,
    service: &str,
    id: &str,
    digests: &[String],
) -> Result {
    let container = deploy
        .container(ctx, service)
        .context(format!("failed obtaining {service} container ID"))?;
    let (reference, running) = deploy
        .engine
        .container_image(ctx, &container)
        .context(format!("failed inspecting {service} container image"))?;
    if id.is_empty() && digests.is_empty() {
        return Ok(());
    }
    if !id.is_empty() && running.eq_ignore_ascii_case(id) {
        return Ok(());
    }
    let same = !digests.is_empty()
        && deploy.engine.image(ctx, &reference).is_ok_and(|image| {
            let found = image.repo_digests(&reference);
            digests
                .iter()
                .any(|d| found.iter().any(|f| f.eq_ignore_ascii_case(d)))
        });
    if !same {
        fail!(
            "running image (ID {running:?}) does not match expected previous image ID {id:?} or digests {}",
            list(digests)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prerelease_needs_its_own_cli() {
        assert!(check_cli("1.2.0-rc.1", "1.2.0-rc.1").is_ok());
        assert!(check_cli("1.2.0", "1.2.0-rc.1").is_err());
        assert!(check_cli("1.1.0", "1.2.0").is_ok());
        assert!(check_cli("dev", "1.2.0-rc.1").is_ok());
        assert!(check_cli("1.2.0", "latest").is_err());
    }
}
