//! Only operate inside the worker's private staging directory. On Unix,
//! exec preserves the PID so cancellation kills FFmpeg itself.
use std::{ffi::OsString, path::Path, process::Command};

fn bitrate(value: f64) -> u32 {
    if value <= 0.0 {
        128
    } else {
        value.min(192.0) as u32
    }
}

pub fn run(args: &[OsString]) -> Result<(), &'static str> {
    let [binary, source, target, plan, rate] = args else {
        return Err("invalid conversion request");
    };
    let binary = Path::new(binary);
    let source = Path::new(source);
    let target = Path::new(target);
    if !binary.is_absolute()
        || source.file_name() != Some(source.as_os_str())
        || !source.to_str().is_some_and(|s| s.starts_with("source."))
        || !source.symlink_metadata().is_ok_and(|m| m.is_file())
        || !matches!(
            target.to_str(),
            Some("audio.opus" | "audio.ogg" | "audio.flac" | "audio.mp3" | "audio.m4a")
        )
        || target.try_exists().unwrap_or(true)
    {
        return Err("invalid conversion paths");
    }
    let mut cmd = Command::new(binary);
    cmd.env_clear()
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-n",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,flac,mp3,aac,wav,mpegts",
            "-i",
        ])
        .arg(source)
        .args(["-vn", "-map", "0:a:0", "-c:a"]);
    match plan.to_str() {
        Some("copy") => {
            cmd.arg("copy");
        }
        Some("transcode") if target == Path::new("audio.opus") => {
            let value = rate
                .to_str()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .ok_or("invalid bitrate")?;
            cmd.args([
                "libopus",
                "-b:a",
                &format!("{}k", bitrate(value)),
                "-vbr",
                "on",
                "-application",
                "audio",
            ]);
        }
        _ => return Err("invalid conversion mode"),
    }
    cmd.args(["-map_metadata", "-1"]).arg(target);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = cmd.exec();
        Err("cannot start FFmpeg")
    }
    #[cfg(not(unix))]
    if cmd.status().is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err("conversion failed")
    }
}
#[test]
fn bitrate_limits() {
    for (input, expected) in [(-1., 128), (0., 128), (96.8, 96), (192., 192), (320., 192)] {
        assert_eq!(bitrate(input), expected);
    }
}
