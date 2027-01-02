//! Validated PostgreSQL dumps, streamed to disk and published in one rename.
use crate::engine::{Database, Deploy};
use crate::fail;
use crate::process::{Ctx, Input, Output};
use crate::project::{Lock, State, Status};
use crate::util::{Context, Result, absolute, relative, sync_dir};
use chrono::{DateTime, Utc};
use std::fs::{DirBuilder, File};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const SAFETY: &str = "recovery_safety";

pub struct Options<'a> {
    /// Relative paths start at the project; empty means `backups`.
    pub dir: &'a str,
    pub current: &'a str,
    /// The version or operation that follows; empty for a manual backup.
    pub target: &'a str,
    pub db: &'a Database,
    /// The caller already holds the update lock.
    pub locked: bool,
}

pub struct Backup {
    /// Relative to the project directory.
    pub path: String,
    pub size: u64,
}

pub fn create(ctx: Ctx, deploy: &Deploy, options: &Options) -> Result<Backup> {
    let project = absolute(&deploy.dir);
    let _lock = if options.locked {
        None
    } else {
        Some(Lock::acquire(&project).context("cannot perform backup")?)
    };
    if options.target != SAFETY
        && let Ok(Some(state)) = State::load(&project)
        && (state.status == Status::RecoveryRequired
            || (!options.locked && state.status.is_interrupted()))
    {
        fail!(
            "cannot perform backup: interrupted update transaction detected (status: {}); recovery required",
            state.status
        );
    }

    let dir = absolute(&project.join(match options.dir {
        "" => "backups",
        dir => dir,
    }));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .context(format!("failed creating backup directory {dir:?}"))?;
    let (done, temp) = free_names(
        &dir,
        &base_name(options.current, options.target, Utc::now()),
    )?;
    let written = dump(ctx, deploy, options.db, &temp).and_then(|size| {
        std::fs::rename(&temp, &done).context("failed finalizing backup file")?;
        Ok(size)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    let size = written?;
    sync_dir(Some(&dir));
    Ok(Backup {
        path: relative(&project, &done).display().to_string(),
        size,
    })
}

fn dump(ctx: Ctx, deploy: &Deploy, db: &Database, temp: &Path) -> Result<u64> {
    let file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp)
        .context("failed creating temporary backup file")?;
    let for_dump = file
        .try_clone()
        .context("failed creating temporary backup file")?;
    deploy
        .dump(ctx, db, for_dump)
        .context("database backup execution failed")?;
    file.sync_all()
        .context("failed syncing backup file to disk")?;
    let size = file
        .metadata()
        .context("failed stating backup temp file")?
        .len();
    if size == 0 {
        fail!("backup dump is empty (0 bytes)");
    }
    let dump = File::open(temp).context("failed opening backup file for validation")?;
    let list = ["pg_restore", "--list"];
    deploy
        .stream(ctx, "db", Input::File(dump), Output::Discard, &list)
        .context("backup validation process failed")?;
    Ok(size)
}

fn base_name(current: &str, target: &str, now: DateTime<Utc>) -> String {
    let (current, time) = (safe_version(current), now.format("%Y%m%d_%H%M%S"));
    match target {
        "" => format!("ytmdl_{current}_manual_{time}"),
        SAFETY => format!("ytmdl_{current}_{SAFETY}_{time}"),
        target => format!("ytmdl_{current}_pre_{}_{time}", safe_version(target)),
    }
}

fn safe_version(version: &str) -> String {
    let allowed = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    match version.chars().filter(allowed).collect::<String>() {
        v if v.is_empty() => "vunknown".into(),
        v if v.starts_with('v') => v,
        v => format!("v{v}"),
    }
}

fn free_names(dir: &Path, base: &str) -> Result<(PathBuf, PathBuf)> {
    for i in 0..1000 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!("_{i}")
        };
        let done = dir.join(format!("{base}{suffix}.dump"));
        let temp = dir.join(format!("{base}{suffix}.dump.tmp"));
        if done.symlink_metadata().is_err() && temp.symlink_metadata().is_err() {
            return Ok((done, temp));
        }
    }
    fail!("failed finding non-colliding backup filename after 1000 attempts")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_the_backup_precedes() {
        let now = DateTime::parse_from_rfc3339("2027-01-01T02:03:04Z")
            .unwrap()
            .to_utc();
        for (current, target, name) in [
            ("1.0.0", "", "ytmdl_v1.0.0_manual_20270101_020304"),
            ("v1.0.0", "1.1.0", "ytmdl_v1.0.0_pre_v1.1.0_20270101_020304"),
            (
                "1.1.0",
                SAFETY,
                "ytmdl_v1.1.0_recovery_safety_20270101_020304",
            ),
            ("../x y", "", "ytmdl_v..xy_manual_20270101_020304"),
            ("/", "", "ytmdl_vunknown_manual_20270101_020304"),
        ] {
            assert_eq!(base_name(current, target, now), name);
        }
    }
}
