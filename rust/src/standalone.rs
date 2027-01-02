//! Explicit full-server profile. Re-exec once with resolved legacy settings so
//! existing paired-mode readers see one coherent snapshot without set_var on
//! the Tokio runtime. The command line never contains secrets.
use crate::config::Config;
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) fn executable(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.components().count() > 1 {
        return std::path::absolute(p).ok().filter(|p| p.is_file());
    }
    env::split_paths(&env::var_os("PATH")?)
        .filter(|d| d.is_absolute())
        .map(|dir| dir.join(p))
        .find(|p| p.is_file())
}

fn directory(name: &str) -> Result<PathBuf, &'static str> {
    if name.trim().is_empty() {
        return Err("empty server directory");
    }
    let path = std::path::absolute(name).map_err(|_| "invalid directory")?;
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("create the library and staging directories before starting the server");
    }
    path.canonicalize().map_err(|_| "inaccessible directory")
}
// Resolve existing ancestors even if the private directory is created on first use.
fn private_path(path: &Path) -> Result<PathBuf, &'static str> {
    const INVALID: &str = "invalid private server path";
    let path = std::path::absolute(path).map_err(|_| INVALID)?;
    for parent in path.ancestors() {
        match parent.symlink_metadata() {
            Ok(_) => {
                let suffix = path.strip_prefix(parent).map_err(|_| INVALID)?;
                if suffix
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
                {
                    return Err(INVALID);
                }
                let base = parent.canonicalize().map_err(|_| INVALID)?;
                return Ok(if suffix.as_os_str().is_empty() {
                    base
                } else {
                    base.join(suffix)
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(INVALID),
        }
    }
    Err(INVALID)
}
pub fn serve(args: &[OsString]) -> Result<(), &'static str> {
    let file = match args {
        [] => env::var_os("YTMDL_RUST_CONFIG").map(PathBuf::from),
        [flag, file] if flag == "--config" || flag == "-config" => Some(PathBuf::from(file)),
        _ => return Err("usage: ytmdl-server serve [--config FILE]"),
    };
    let cfg = Config::load(file.as_deref()).map_err(|e| {
        eprintln!("{e}");
        "invalid server configuration"
    })?;
    let mut cmd = Command::new(env::current_exe().map_err(|_| "missing server executable")?);
    if let Some(file) = &file {
        cmd.env("YTMDL_RUST_CONFIG", file);
    }
    for feature in [
        "STANDALONE",
        "JOB_CONTROLS",
        "PROVIDERS",
        "WORKER",
        "MEDIA",
        "AUDITS",
        "COMPLETION",
        "COVER",
        "IDENTITIES",
        "LIBRARY_DELETE",
        "LYRICS_INDEX",
        "NAMING",
        "REMOVE_LYRICS",
        "REORGANIZE",
        "REPAIR_APPLY",
        "REPAIR_PREVIEW",
        "RETAG",
        "STORAGE",
        "SUBSCRIPTION_SYNC",
        "SUBSCRIPTION_SCHEDULER",
        "SYNC_MAINTENANCE",
        "TRASH_DUPLICATES",
        "TRASH_MAINTENANCE",
        "TRASH_PURGE",
        "TRASH_RESTORE",
    ] {
        cmd.env(format!("YTMDL_RUST_{feature}"), "1");
    }
    let lib = directory(&cfg.library.path)?;
    let staging = directory(&cfg.downloads.staging_dir)?;
    if staging.starts_with(&lib) || lib.starts_with(&staging) {
        return Err("use separate library and staging directories");
    }
    let cookies = env::var_os("YTMDL_RUST_MEDIA_COOKIES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(&cfg.media_sessions.cookie_dir).with_file_name("rust-cookies")
        });
    let cookies = private_path(&cookies)?;
    let mut roots = vec![lib.as_path(), staging.as_path(), cookies.as_path()];
    let web = if cfg.server.web_dir.is_empty() {
        env::var_os("YTMDL_RUST_WEB_ROOT").map(PathBuf::from)
    } else {
        Some(PathBuf::from(&cfg.server.web_dir))
    };
    let web = web
        .map(|path| path.canonicalize().map_err(|_| "invalid web root"))
        .transpose()?;
    if let Some(web) = &web {
        roots.push(web);
        cmd.env("YTMDL_RUST_WEB_ROOT", web);
    }
    for (index, root) in roots.iter().enumerate() {
        if roots[..index]
            .iter()
            .any(|other| root.starts_with(other) || other.starts_with(root))
        {
            return Err("use separate library, staging, session and web directories");
        }
    }
    let config = file.as_deref().unwrap_or(Path::new("config.yaml"));
    let token = env::var_os("YTMDL_SETUP_TOKEN_FILE").map(PathBuf::from);
    for path in [Some(config), token.as_deref()].into_iter().flatten() {
        let path = private_path(path)?;
        if roots.iter().any(|root| path.starts_with(root)) {
            return Err(
                "keep configuration and setup credentials outside data and web directories",
            );
        }
    }
    cmd.env("YTMDL_LIBRARY_ROOT", lib)
        .env("YTMDL_STAGING_ROOT", staging)
        .env("YTMDL_RUST_MEDIA_COOKIES", cookies);
    let yt = executable(&cfg.tools.ytdlp_path).ok_or("yt-dlp not found")?;
    let ff = executable(&cfg.tools.ffmpeg_path).ok_or("ffmpeg not found")?;
    let probe = executable(&cfg.tools.ffprobe_path).ok_or("ffprobe not found")?;
    cmd.env("MUSICDL_YTDLP", &yt)
        .env("YTMDL_RUST_MEDIA_YTDLP", yt)
        .env("MUSICDL_FFMPEG", &ff)
        .env("YTMDL_RUST_FFMPEG", &ff)
        .env("YTMDL_RUST_LOUDNESS", ff)
        .env("MUSICDL_FFPROBE", &probe)
        .env("YTMDL_RUST_FFPROBE", probe)
        .env("MUSICDL_YTDLP_PLAYER_CLIENTS", &cfg.tools.player_clients);
    if env::var_os("YTMDL_RUST_FPCALC").is_none()
        && let Some(tool) = executable("fpcalc")
    {
        cmd.env("YTMDL_RUST_FPCALC", tool);
    }
    let p = &cfg.providers;
    if p.deezer.enabled {
        cmd.env("YTMDL_RUST_DEEZER", &p.deezer.api_base_url)
            .env("YTMDL_RUST_GENRES", "1");
    } else {
        cmd.env_remove("YTMDL_RUST_DEEZER")
            .env_remove("YTMDL_RUST_GENRES");
    }
    let s = &cfg.subscriptions;
    for (name, value) in [
        ("YTDM_DEEZER_ENABLED", p.deezer.enabled),
        ("YTDM_SPOTIFY_ENABLED", p.spotify.enabled),
        ("YTDM_YTMUSIC_ENABLED", p.ytmusic.enabled),
        ("YTDM_YOUTUBE_ENABLED", p.youtube.enabled),
        ("YTDM_SOUNDCLOUD_ENABLED", p.soundcloud.enabled),
        ("MUSICDL_LIBRARY_AUTO_RENAME", cfg.library.auto_rename),
        (
            "MUSICDL_LIBRARY_IDENTITY_MIGRATION",
            cfg.library.identity_migration,
        ),
        ("MUSICDL_UPDATE_CHECKS_ENABLED", cfg.update.enabled),
        ("MUSICDL_SUBSCRIPTIONS_ENABLED", s.enabled),
    ] {
        cmd.env(name, value.to_string());
    }
    cmd.env("YTDM_DEFAULT_MEDIA_PROVIDER", &p.default_media)
        .env("YTDM_DEFAULT_METADATA_PROVIDER", &p.default_metadata)
        .env("YTDM_YTMUSIC_BASE_URL", &p.ytmusic.base_url)
        .env("YTDM_SPOTIFY_MARKET", &p.spotify.market)
        .env("YTDM_SPOTIFY_API_BASE_URL", &p.spotify.api_base_url)
        .env("YTDM_SPOTIFY_AUTH_URL", &p.spotify.auth_url)
        .env(
            "MUSICDL_LIBRARY_MIN_FREE_BYTES",
            cfg.library.min_free_bytes.to_string(),
        )
        .env("MUSICDL_STORAGE_GUARD_ID", &cfg.library.storage_guard_id)
        .env(
            "YTMDL_RUST_SUBSCRIPTION_INTERVAL_SECONDS",
            s.check_interval.as_secs().max(1).to_string(),
        )
        .env("MUSICDL_SUBSCRIPTION_BATCH_SIZE", s.batch_size.to_string())
        .env("MUSICDL_UPDATE_REPOSITORY", &cfg.update.repository);
    for (name, value) in [
        ("SYNC_INTERVAL", s.sync_interval),
        ("RETRY_INTERVAL", s.retry_interval),
        ("SYNC_TIMEOUT", s.sync_timeout),
    ] {
        cmd.env(
            format!("MUSICDL_SUBSCRIPTION_{name}"),
            format!("{}s", value.as_secs().max(1)),
        );
    }
    if env::var_os("YTMDL_RUST_UPDATES").is_none() {
        cmd.env("YTMDL_RUST_UPDATES", "https://api.github.com/");
    }
    if cfg.library.lyrics_enabled && env::var_os("YTMDL_RUST_LRCLIB").is_none() {
        cmd.env("YTMDL_RUST_LRCLIB", "https://lrclib.net/");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = cmd.exec();
        Err("could not launch standalone server")
    }
    #[cfg(not(unix))]
    {
        if cmd.status().is_ok_and(|s| s.success()) {
            Ok(())
        } else {
            Err("standalone process failed")
        }
    }
}
