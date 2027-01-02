//! Ways out of an update that stopped after the schema changed.
use crate::discovery::{self, Health, SCHEMA_SQL, literal};
use crate::engine::{Database, Deploy};
use crate::process::{Ctx, Input, Output};
use crate::project::{State, Status, read_env, set_version};
use crate::update::confirmed;
use crate::util::{Context, Error, Result, file_size, random_hex};
use crate::{backup, err, fail, out};
use chrono::Utc;
use std::fs::File;
use std::path::Path;
use std::time::Duration;

/// Prints the state and the next step. Strictly read-only.
pub fn status(ctx: Ctx, project: &Path, deploy: Option<&Deploy>) -> Result {
    let state = State::load(project)
        .context("failed loading update state")?
        .filter(|s| s.status != Status::Idle);
    let recorded = state.is_some();
    let state = state.unwrap_or_default();

    let deploy = deploy.filter(|_| recorded);
    let schema = deploy
        .and_then(|d| Database::configured(&read_env(project)).schema(ctx, d).ok())
        .unwrap_or(0);
    let running = deploy.is_some_and(|d| d.is_running(ctx, "backend").unwrap_or(false));
    let backup_size = (!state.backup_path.is_empty())
        .then(|| project.join(&state.backup_path).metadata().ok())
        .flatten()
        .map(|m| m.len());
    let images = [
        &state.previous_backend_image,
        &state.previous_frontend_image,
    ];
    let images_here = deploy.is_some_and(|d| {
        images
            .iter()
            .all(|i| !i.is_empty() && d.engine.image(ctx, i).is_ok_and(|i| i.id().is_ok()))
    });

    out!("YTMDL RECOVERY STATUS\n=====================\n");
    out!("State status:            {}\n", state.status);
    let text = |label: &str, value: &str| {
        if !value.is_empty() {
            out!("{label:<24} {value}\n");
        }
    };
    let number = |label: &str, value: i64| {
        if value > 0 {
            out!("{label:<24} {value}\n");
        }
    };
    text("Operation ID:", &state.operation_id);
    text("Current version:", &state.current_version);
    text("Target version:", &state.target_version);
    number("Schema before:", state.schema_before);
    number("Target schema:", state.target_schema);
    if schema > 0 {
        number("Actual database schema:", schema);
    } else {
        text("Actual database schema:", "unknown");
    }
    if !state.backup_path.is_empty() {
        let found = backup_size.map_or("MISSING".into(), |size| {
            format!("EXISTS ({})", file_size(size))
        });
        out!("Pre-upgrade backup:      {} [{found}]\n", state.backup_path);
    }
    text(
        "Recovery safety backup:",
        &state.recovery_safety_backup_path,
    );
    text("Quarantined database:", &state.quarantine_db_name);
    text(
        "Backend container:",
        if running { "running" } else { "stopped" },
    );
    text(
        "Previous images:",
        if images_here {
            "available"
        } else {
            "not found"
        },
    );
    text("Last recorded error:", &state.last_error);

    let before = state.schema_before;
    let advice = match state.status {
        _ if !recorded => "Deployment is idle. No recovery required.".into(),
        Status::Success | Status::RolledBack | Status::Recovered => {
            "Deployment is stable. No recovery required.".into()
        }
        _ if schema == state.target_schema && state.target_schema > before => format!(
            "Database schema was successfully migrated to {schema}. Run 'ytmdlctl recover resume' to complete target deployment."
        ),
        _ if schema == before => format!(
            "Database schema is unchanged ({schema}). Run 'ytmdlctl rollback' to restore previous application."
        ),
        _ if backup_size.is_some() => format!(
            "Database schema ({schema}) requires manual resolution or explicit database restore. Run 'ytmdlctl recover restore' to restore Schema {before} from backup."
        ),
        _ => "Database requires manual administrative recovery. Pre-migration backup is missing or unverified.".into(),
    };
    out!("\nSuggested Action:\n  {advice}\n");
    Ok(())
}

/// Finishes the update when the database already has the target schema.
pub fn resume(ctx: Ctx, deploy: &Deploy, base_url: &str) -> Result {
    let project = deploy.dir.as_path();
    let recoverable = [
        Status::RecoveryRequired,
        Status::Verifying,
        Status::Migrating,
    ];
    let Some(mut state) = State::load(project)
        .context("failed loading state")?
        .filter(|s| recoverable.contains(&s.status))
    else {
        fail!("deployment is not in a state requiring recovery");
    };
    let schema = Database::configured(&read_env(project))
        .schema(ctx, deploy)
        .context("failed querying database schema")?;
    if schema != state.target_schema {
        fail!(
            "cannot resume: database schema is not at target version: actual schema is {schema}, expected target schema {}",
            state.target_schema
        );
    }
    let target = state.target_version.clone();
    out!("Resuming deployment for target version {target} (schema {schema})...\n");
    // Interrupted states become recoverable first; the step to "in progress" is the same.
    state.status = Status::RecoveryRequired;
    state.advance(Status::RecoveryInProgress)?;
    let _ = state.save(project);
    if let Err(e) = bring_up_target(ctx, deploy, base_url, &state) {
        state.require_recovery(project, &e);
        return Err(e);
    }
    state.advance(Status::Success)?;
    let _ = state.save(project);
    out!("\nResume successful! Target deployment active on version {target} (schema {schema})\n");
    out!("Successfully resumed deployment of version {target} (schema {schema})\n");
    Ok(())
}

fn bring_up_target(ctx: Ctx, deploy: &Deploy, base_url: &str, state: &State) -> Result {
    let target = &state.target_version;
    // A failed update may have put the previous version back into .env, and the
    // next plain `compose up` would then start it on the new schema.
    set_version(&deploy.dir, target).context("failed updating .env")?;
    out!("Starting target backend container...\n");
    deploy
        .up(ctx, Some(target), &["backend"])
        .context("failed starting target backend")?;
    discovery::wait_healthy(ctx, base_url, Duration::from_secs(60), Health::is_ok)
        .context("target backend health unverified")?;
    if !state.target_backend_digest.is_empty() {
        let digest = std::slice::from_ref(&state.target_backend_digest);
        deploy
            .container(ctx, "backend")
            .and_then(|container| deploy.engine.container_image(ctx, &container))
            .and_then(|(image, _)| {
                deploy
                    .engine
                    .image(ctx, &image)?
                    .verify_digest(&image, digest)
            })
            .context("running backend image digest mismatch")?;
    }
    out!("Starting target frontend container...\n");
    deploy
        .up(ctx, Some(target), &["frontend"])
        .context("failed starting target frontend")?;
    discovery::wait_frontend(ctx, base_url, true, Duration::from_secs(30))
        .context("frontend reachability failed")
}

/// Puts the pre-migration backup in place of the current database, which is
/// kept under a quarantine name, and returns to the previous version.
pub fn restore(
    ctx: Ctx,
    deploy: &Deploy,
    base_url: &str,
    backup_dir: &str,
    assume_yes: bool,
) -> Result {
    let project = deploy.dir.as_path();
    let Some(mut state) = State::load(project).context("failed loading state")? else {
        fail!("no update state found");
    };
    let missing = "pre-migration database backup file not found";
    if state.backup_path.is_empty() {
        fail!("{missing}");
    }
    let backup = project.join(&state.backup_path);
    if !backup.is_file() {
        fail!("{missing}: {}", backup.display());
    }
    let db = Database::configured(&read_env(project));
    db.validate()?;
    state.advance(Status::RecoveryInProgress)?;
    if !assume_yes {
        out!("\nWARNING: DESTRUCTIVE ACTION - DATABASE RESTORE\n");
        out!("=============================================\n");
        out!(
            "Target database {:?} will be restored from:\n  {}\n",
            db.name,
            state.backup_path
        );
        out!(
            "Target schema will be restored to Schema {}.\nApplication version will be restored to {}.\n",
            state.schema_before,
            state.current_version
        );
        out!("A recovery safety backup of the current database will be created first.\n\n");
        if !confirmed("Are you sure you want to proceed?") {
            return Err(Error::Cancelled);
        }
        out!("\n");
    }
    let _ = state.save(project);
    if let Err(e) = restore_steps(ctx, deploy, base_url, backup_dir, &db, &backup, &mut state) {
        state.require_recovery(project, &e);
        return Err(e);
    }
    state.advance(Status::Recovered)?;
    let _ = state.save(project);
    let (version, schema) = (&state.current_version, state.schema_before);
    out!("\nDATABASE RECOVERY COMPLETE!\nRestored application version: {version}\n");
    out!("Database schema:              {schema}\n");
    out!("Pre-upgrade backup used:      {}\n", state.backup_path);
    if !state.recovery_safety_backup_path.is_empty() {
        out!(
            "Recovery safety backup:       {}\n",
            state.recovery_safety_backup_path
        );
    }
    out!(
        "Failed database quarantined:  {}\n",
        state.quarantine_db_name
    );
    out!("Database recovery complete! Version restored: {version} (schema {schema})\n");
    Ok(())
}

fn restore_steps(
    ctx: Ctx,
    deploy: &Deploy,
    base_url: &str,
    backup_dir: &str,
    db: &Database,
    backup: &Path,
    state: &mut State,
) -> Result {
    let project = deploy.dir.as_path();
    out!("Stopping backend service to ensure database quiescence...\n");
    deploy
        .stop_backend(ctx)
        .context("failed stopping backend service")?;
    db.wait_quiescent(ctx, deploy)
        .context("database quiescence failed")?;

    out!("Creating recovery safety backup of current database state...\n");
    let safety = backup::create(
        ctx,
        deploy,
        &backup::Options {
            dir: backup_dir,
            current: &state.target_version,
            target: backup::SAFETY,
            db,
            locked: true,
        },
    );
    match safety {
        Ok(made) => {
            out!(
                "Recovery safety backup created: {} ({}, PASS)\n",
                made.path,
                file_size(made.size)
            );
            state.recovery_safety_backup_path = made.path;
            let _ = state.save(project);
        }
        // The current database itself is kept in quarantine below.
        Err(e) => err!("warning: could not create current-state safety backup: {e}\n"),
    }

    let temp = format!("ytmdl_rec_tmp_{}", random_hex(4)?);
    let quarantine = format!("ytmdl_quar_{}", Utc::now().format("%Y%m%d_%H%M%S"));
    let swapped = load_and_swap(
        ctx,
        deploy,
        db,
        backup,
        state.schema_before,
        &temp,
        &quarantine,
    );
    if swapped.is_err() {
        let drop = format!("DROP DATABASE IF EXISTS \"{temp}\" WITH (FORCE);");
        let _ = deploy.admin(Ctx::BACKGROUND, &db.user, &drop);
    }
    swapped?;
    state.quarantine_db_name = quarantine;
    let _ = state.save(project);

    let (version, before) = (state.current_version.clone(), state.schema_before);
    let schema = db
        .schema(ctx, deploy)
        .context("active database schema verification failed")?;
    if schema != before {
        fail!("active database schema verification failed (got {schema}, want {before})");
    }
    out!("Reverting .env to version {version}...\n");
    set_version(project, &version).context("failed reverting .env")?;
    out!("Restoring previous application containers ({version})...\n");
    deploy
        .up(ctx, Some(&version), &["backend", "frontend"])
        .context("failed starting previous containers")?;
    discovery::wait_healthy(ctx, base_url, Duration::from_secs(60), Health::is_ok)
        .context("restored backend health unverified")?;
    Ok(())
}

/// Restores into a new database, proves its schema, and only then renames.
/// All names are generated here or validated identifiers.
fn load_and_swap(
    ctx: Ctx,
    deploy: &Deploy,
    db: &Database,
    backup: &Path,
    schema_before: i64,
    temp: &str,
    quarantine: &str,
) -> Result {
    let Database { user, name } = db;
    out!("Creating temporary restoration database \"{temp}\"...\n");
    let create = format!("CREATE DATABASE \"{temp}\" OWNER \"{user}\";");
    deploy
        .admin(ctx, user, &create)
        .context("failed creating temporary database")?;
    out!("Restoring pre-migration backup into \"{temp}\"...\n");
    let dump = File::open(backup).context("failed opening backup file")?;
    let command = ["pg_restore", "-U", user, "-d", temp];
    deploy
        .stream(ctx, "db", Input::File(dump), Output::Discard, &command)
        .context("pg_restore failed")?;
    out!("Validating restored temporary database...\n");
    let found = deploy
        .query(ctx, user, temp, SCHEMA_SQL)
        .context("failed checking schema in temp DB")?
        .text();
    if found != schema_before.to_string() {
        fail!("restored database schema is {found}, expected {schema_before}");
    }
    out!(
        "Performing controlled database swap (\"{name}\" -> \"{quarantine}\", \"{temp}\" -> \"{name}\")...\n"
    );
    let swap = format!(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = {} AND pid <> pg_backend_pid();
ALTER DATABASE \"{name}\" RENAME TO \"{quarantine}\";
ALTER DATABASE \"{temp}\" RENAME TO \"{name}\";",
        literal(name)
    );
    deploy
        .admin(ctx, user, &swap)
        .context("database swap failed")?;
    Ok(())
}
