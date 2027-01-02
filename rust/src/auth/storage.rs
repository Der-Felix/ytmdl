use super::{Auth, Result, internal, runtime, unauthorized};
use axum::response::Response;
use cap_std::fs::{Dir, OpenOptions};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Write},
    net::IpAddr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Default)]
pub(super) struct Health(tokio::sync::Mutex<Option<(Instant, Value)>>);
#[derive(Default)]
struct Space {
    kind: String,
    total: u64,
    free: u64,
    available: u64,
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn space(dir: &Dir) -> io::Result<Space> {
    let st = rustix::fs::fstatfs(dir)?;
    #[cfg(target_os = "macos")]
    let kind = st
        .f_fstypename
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8 as char)
        .collect();
    #[cfg(target_os = "linux")]
    let kind = match st.f_type as u64 {
        0x6969 => "NFS".to_owned(),
        0xff534d42 | 0xfe534d42 => "CIFS/SMB".to_owned(),
        0xef53 => "ext4".to_owned(),
        0x9123683e => "btrfs".to_owned(),
        0x2fc12fc1 => "zfs".to_owned(),
        0x58465342 => "xfs".to_owned(),
        0x01021994 => "tmpfs".to_owned(),
        0x794c7630 => "overlayfs".to_owned(),
        n => format!("linux(0x{n:x})"),
    };
    let bytes = |x: u64| x.saturating_mul(st.f_bsize as u64);
    #[allow(clippy::unnecessary_cast)]
    Ok(Space {
        kind,
        total: bytes(st.f_blocks as u64),
        free: bytes(st.f_bfree as u64),
        available: bytes(st.f_bavail as u64),
    })
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn space(_: &Dir) -> io::Result<Space> {
    Err(io::ErrorKind::Unsupported.into())
}
fn configured(name: &str) -> String {
    env::var(format!("MUSICDL_{name}"))
        .or_else(|_| env::var(format!("YTDM_{name}")))
        .unwrap_or_default()
}
pub(super) fn available(root: &Dir) -> Option<u64> {
    space(root).ok().map(|s| s.available)
}
fn limit(name: &str) -> Result<u64> {
    let raw = configured(name);
    if raw.is_empty() {
        return Ok(0);
    }
    raw.parse().map_err(|_| internal())
}
pub(super) fn guard(dir: &Dir) -> &'static str {
    let expected = configured("STORAGE_GUARD_ID");
    let expected = expected.trim();
    if expected.is_empty() {
        return "disabled";
    }
    let name = ".ytmdl-storage-id";
    let Ok(stat) = dir.symlink_metadata(name) else {
        return "missing";
    };
    if !stat.is_file() || !(1..=4096).contains(&stat.len()) {
        return "mismatch";
    }
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags, openat};
        use std::io::Read;
        let Ok(fd) = openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            return "mismatch";
        };
        let mut body = String::new();
        let file = std::fs::File::from(fd);
        if file.metadata().is_ok_and(|s| s.is_file())
            && file.take(4097).read_to_string(&mut body).is_ok()
            && body.len() <= 4096
            && (body.trim() == expected
                || (!expected.starts_with("ytmdl-storage:")
                    && body.trim().strip_prefix("ytmdl-storage:") == Some(expected)))
        {
            return "verified";
        }
    }
    "mismatch"
}
pub(super) async fn check(dir: Arc<Dir>) -> Result<()> {
    let min = limit("LIBRARY_MIN_FREE_BYTES")?;
    if min == 0 && configured("STORAGE_GUARD_ID").trim().is_empty() {
        return Ok(());
    }
    tokio::task::spawn_blocking(move || writable(&dir))
        .await
        .map_err(|_| internal())?
}
pub(super) fn writable(dir: &Dir) -> Result<()> {
    let min = limit("LIBRARY_MIN_FREE_BYTES")?;
    if !matches!(guard(dir), "disabled" | "verified") {
        return Err(AppError::new(
            Code::StorageGuardMismatch,
            "Speicherkennung fehlt oder stimmt nicht überein.",
        ));
    }
    if min > 0
        && space(dir)
            .map_err(|_| AppError::new(Code::StorageUnavailable, "Speicher nicht erreichbar."))?
            .available
            < min
    {
        return Err(AppError::new(
            Code::StorageLowSpace,
            "Zu wenig Speicherplatz.",
        ));
    }
    Ok(())
}

pub(super) fn probe(root: &Dir) -> io::Result<()> {
    let path = ".ytmdl-health";
    match root.create_dir(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if !root.symlink_metadata(path)?.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let dir = root.open_dir(path)?;
    let name = format!(".ytmdl-probe-{}", uuid::Uuid::new_v4().simple());
    let mut file = dir.open_with(&name, OpenOptions::new().create_new(true).write(true))?;
    let result = file
        .write_all(b"ytmdl-probe-ok\n")
        .and_then(|_| file.sync_all());
    drop(file);
    let cleanup = dir.remove_file(name);
    result.and(cleanup)
}
fn library(dir: &Dir) -> Result<Value> {
    let guard = guard(dir);
    let min = limit("LIBRARY_MIN_FREE_BYTES")?;
    let mut disk = Space::default();
    let (status, detail) = match guard {
        "missing" => ("guard_missing", "Speicherkennung fehlt."),
        "mismatch" => ("guard_mismatch", "Speicherkennung ungültig."),
        _ => match space(dir) {
            Err(_) => ("unavailable", "Speicher nicht erreichbar."),
            Ok(info) => {
                disk = info;
                match probe(dir) {
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                        ) =>
                    {
                        ("read_only", "Speicher ist schreibgeschützt.")
                    }
                    _ if disk.available < min => ("low_space", "Zu wenig Speicherplatz."),
                    Err(_) => ("degraded", "Schreibprüfung fehlgeschlagen."),
                    Ok(()) => ("healthy", ""),
                }
            }
        },
    };
    let name = disk.kind.to_ascii_lowercase();
    let mut out = json!({"path":env::var("YTMDL_LIBRARY_ROOT").unwrap_or_default(),"guard_configured":guard!="disabled","guard_status":guard,"status":status,
 "fs_type":disk.kind,"total_bytes":disk.total,"free_bytes":disk.free,"used_bytes":disk.total.saturating_sub(disk.free),
 "free_percent":disk.free as f64/disk.total.max(1) as f64*100.,"min_free_bytes":min,
 "is_network_fs":(["nfs","smb","cifs"].iter().any(|s|name.contains(s))),"last_checked_at":chrono::Utc::now()});
    if !detail.is_empty() {
        out["status_detail"] = json!(detail)
    }
    Ok(out)
}

fn usage(dir: &Dir, depth: usize, eligible: bool) -> (u64, usize) {
    let mut size = 0u64;
    let mut partials = 0;
    let Ok(entries) = dir.entries() else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Ok(meta) = dir.symlink_metadata(&name) else {
            continue;
        };
        let name = name.to_string_lossy();
        if meta.is_dir() {
            if depth < 64
                && let Ok(child) = entry.open_dir()
            {
                let (bytes, parts) = usage(
                    &child,
                    depth + 1,
                    depth == 0 || (eligible && name.starts_with(".ytdm-attempt-")),
                );
                size = size.saturating_add(bytes);
                partials += parts.min(1);
            }
        } else {
            size = size.saturating_add(meta.len());
            if eligible && (name.ends_with(".part") || name.ends_with(".ytdl")) {
                partials += 1
            }
        }
    }
    (size, partials)
}
fn staging() -> Result<Value> {
    let path = configured("STAGING_DIR");
    if !Path::new(&path).is_absolute() {
        return Err(internal());
    }
    let dir = Dir::open_ambient_dir(&path, cap_std::ambient_authority()).map_err(|_| {
        AppError::new(
            Code::StorageUnavailable,
            "Zwischenspeicher nicht erreichbar.",
        )
    })?;
    let disk = space(&dir).unwrap_or_default();
    let (size, parts) = usage(&dir, 0, false);
    Ok(
        json!({"path":path,"total_bytes":disk.total,"free_bytes":disk.free,"used_bytes":disk.total.saturating_sub(disk.free),
 "min_free_bytes":limit("STAGING_MIN_FREE_BYTES")?,"max_bytes":limit("STAGING_MAX_BYTES")?,
 "current_staged_bytes":size,"active_items":0,"active_partials":parts}),
    )
}
#[derive(Deserialize)]
struct Queue {
    paused: bool,
}
pub(super) async fn handle(
    auth: &Auth,
    ip: IpAddr,
    raw: Option<&str>,
    force: bool,
    id: &RequestId,
) -> Result<Response> {
    let queue: Queue = runtime::snapshot(
        auth.scheduler.as_ref().ok_or_else(internal)?,
        ip,
        raw.ok_or_else(unauthorized)?,
        "/api/v1/jobs/runtime/snapshot",
        None,
    )
    .await?;
    let mut cache = auth.health.0.lock().await;
    let root = auth.library_root.clone().ok_or_else(internal)?;
    if force
        || cache
            .as_ref()
            .is_none_or(|(time, _)| time.elapsed() >= Duration::from_secs(30))
    {
        let result = tokio::task::spawn_blocking(move || library(&root))
            .await
            .map_err(|_| internal())??;
        *cache = Some((Instant::now(), result))
    }
    let library = &cache.as_ref().ok_or_else(internal)?.1;
    let staging = tokio::task::spawn_blocking(staging)
        .await
        .map_err(|_| internal())??;
    Ok(id.ok(json!({"library":library,"staging":staging,"queue":{"paused":queue.paused,"waiting_storage_items":0,"waiting_space_items":0,"retry_wait_items":0}})))
}
