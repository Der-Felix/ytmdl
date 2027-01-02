use serde::Deserialize;
use std::{fs::File, path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command};

#[derive(Deserialize)]
struct Measurement {
    duration: f64,
    fingerprint: Vec<u32>,
}

fn command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

pub(super) async fn measure(file: File, decoder: &Path, calculator: &Path) -> Option<Vec<u32>> {
    tokio::time::timeout(Duration::from_secs(60), async {
        // Decoder input is the already confined file. No request path goes
        // into argv. The calculator only sees the bounded raw PCM pipe.
        let mut decode = command(decoder)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file,pipe",
                "-format_whitelist",
                "mp3,flac,ogg,wav,mov,matroska,webm,aac",
                "-i",
                "/dev/fd/0",
                "-t",
                "90",
                "-map",
                "0:a:0",
                "-vn",
                "-ar",
                "11025",
                "-ac",
                "1",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdin(file)
            .spawn()
            .ok()?;
        let input: Stdio = decode.stdout.take()?.try_into().ok()?;
        let mut calc = command(calculator)
            .args([
                "-format",
                "s16le",
                "-rate",
                "11025",
                "-channels",
                "1",
                "-length",
                "90",
                "-algorithm",
                "2",
                "-raw",
                "-json",
                "-",
            ])
            .stdin(input)
            .spawn()
            .ok()?;
        let mut output = Vec::new();
        calc.stdout
            .take()?
            .take(65537)
            .read_to_end(&mut output)
            .await
            .ok()?;
        if output.len() > 65536 {
            return None;
        }
        let (calc, decode) = tokio::join!(calc.wait(), decode.wait());
        // fpcalc can exit 3 on EOF after reporting a complete result.
        if !matches!(calc.ok()?.code(), Some(0 | 3)) || !decode.ok()?.success() {
            return None;
        }
        let data: Measurement = serde_json::from_slice(&output).ok()?;
        ((0.0..=91.0).contains(&data.duration) && data.fingerprint.len() <= 1200)
            .then_some(data.fingerprint)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[tokio::test]
    async fn decode_silent_wave_to_bounded_pipe() {
        let Ok(ffmpeg) = std::env::var("YTMDL_TEST_FFMPEG") else {
            return;
        };
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().simple().to_string());
        fs::create_dir(&root).unwrap();
        let audio = root.join("silence.wav");
        let calculator = root.join("calculator");
        let mut wav = b"RIFF".to_vec();
        wav.extend(22086u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(11025u32.to_le_bytes());
        wav.extend(22050u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(22050u32.to_le_bytes());
        wav.resize(22094, 0);
        fs::write(&audio, wav).unwrap();
        fs::write(
            &calculator,
            r#"#!/bin/sh
[ "$(wc -c)" -eq 22050 ] || exit 1
echo '{"duration":1,"fingerprint":[]}'
exit 3
"#,
        )
        .unwrap();
        fs::set_permissions(&calculator, fs::Permissions::from_mode(0o700)).unwrap();
        let result = measure(File::open(audio).unwrap(), Path::new(&ffmpeg), &calculator).await;
        fs::remove_dir_all(root).unwrap();
        assert_eq!(result, Some(vec![]));
    }
}
