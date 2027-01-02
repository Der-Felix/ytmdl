//! Inspect only local files in a private attempt directory. Reject video at
//! the final boundary even when the incoming source allowed a combined stream.
use crate::apperr::{AppError, Code};
use serde::Serialize;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};
type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, Serialize, Clone)]
pub struct AudioInfo {
    pub codec: String,
    pub container: String,
    pub bitrate_kbps: f64,
    pub sample_rate: i64,
    pub channels: i64,
    pub duration_ms: i64,
    pub size_bytes: i64,
    pub video_streams: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Plan {
    Keep,
    Remux,
    Extract,
    Transcode,
}
fn invalid() -> AppError {
    AppError::new(Code::InvalidAudio, "Audio konnte nicht verifiziert werden.")
}
fn unsupported() -> AppError {
    AppError::new(
        Code::UnsupportedMediaFormat,
        "Nicht unterstütztes Audioformat.",
    )
}
fn failed() -> AppError {
    AppError::new(Code::DownloadFailed, "Audioverarbeitung fehlgeschlagen.")
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n > 0.)
}
impl AudioInfo {
    pub fn parse(doc: &Value, size: i64) -> Result<Self> {
        let streams = doc["streams"].as_array().ok_or_else(invalid)?;
        let videos = streams
            .iter()
            .filter(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
            .count();
        let s = streams
            .iter()
            .find(|s| s["codec_type"] == "audio")
            .ok_or_else(invalid)?;
        let format = &doc["format"];
        let value = |k: &str| number(&s[k]).or_else(|| number(&format[k])).unwrap_or(0.);
        let info = Self {
            codec: s["codec_name"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase(),
            container: format["format_name"]
                .as_str()
                .unwrap_or_default()
                .split(',')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase(),
            bitrate_kbps: value("bit_rate") / 1000.,
            sample_rate: value("sample_rate") as i64,
            channels: value("channels") as i64,
            duration_ms: (value("duration") * 1000.).round() as i64,
            size_bytes: size,
            video_streams: videos,
        };
        if info.codec.is_empty() || info.duration_ms <= 0 || size <= 0 {
            return Err(invalid());
        }
        Ok(info)
    }
    pub fn verify(&self, expected: i64, tolerance: i64, allow_video: bool) -> Result<()> {
        let max = if tolerance > 0 { tolerance } else { 15000 };
        if (!allow_video && self.video_streams > 0)
            || (expected > 0 && self.duration_ms.abs_diff(expected) > max as u64)
        {
            return Err(AppError::new(
                Code::MediaVerifyFailed,
                "Laufzeit oder Spuren stimmen nicht mit der Aufnahme überein.",
            ));
        }
        Ok(())
    }
    pub fn plan(&self, transcode: bool) -> Result<(Plan, &'static str)> {
        let ext = match self.codec.as_str() {
            "aac" | "alac" => "m4a",
            "mp3" => "mp3",
            "flac" => "flac",
            "opus" => "opus",
            "vorbis" => "ogg",
            _ => "",
        };
        if self.video_streams > 0 {
            return if ext.is_empty() {
                Err(unsupported())
            } else {
                Ok((Plan::Extract, ext))
            };
        }
        if matches!(self.codec.as_str(), "opus" | "vorbis") {
            return Ok((
                if matches!(self.container.as_str(), "ogg" | "oga" | "opus") {
                    Plan::Keep
                } else {
                    Plan::Remux
                },
                ext,
            ));
        }
        if transcode {
            return Ok((Plan::Transcode, "opus"));
        }
        if !ext.is_empty() {
            return Ok((Plan::Keep, ext));
        }
        match self.container.as_str() {
            "wav" => Ok((Plan::Keep, "wav")),
            "mov" | "mp4" | "m4a" | "3gp" => Ok((Plan::Keep, "m4a")),
            "webm" | "matroska" => Ok((Plan::Keep, "webm")),
            "ogg" => Ok((Plan::Keep, "ogg")),
            _ => Err(unsupported()),
        }
    }
}

pub async fn inspect(program: &Path, path: &Path) -> Result<AudioInfo> {
    let meta = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| invalid())?;
    if !meta.is_file() || meta.len() == 0 || !program.is_absolute() || !path.is_absolute() {
        return Err(invalid());
    }
    timeout(Duration::from_secs(30),async{
 let mut child=Command::new(program).env_clear().args(["-v","error","-protocol_whitelist","file","-format_whitelist","mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,flac,mp3,aac,wav,mpegts","-show_entries","stream=codec_type,codec_name,duration,sample_rate,channels,bit_rate:stream_disposition=attached_pic:format=duration,format_name,bit_rate","-of","json","--"]).arg(path).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).kill_on_drop(true).spawn().map_err(|_|AppError::new(Code::ToolUnavailable,"ffprobe fehlt."))?;
 let mut data=Vec::new();
 child.stdout.take().ok_or_else(invalid)?.take(262145).read_to_end(&mut data).await.map_err(|_|invalid())?;
 if data.len()>262144 || !child.wait().await.is_ok_and(|s|s.success()){return Err(invalid())}
 AudioInfo::parse(&serde_json::from_slice(&data).map_err(|_|invalid())?,meta.len() as i64)
 }).await.map_err(|_|invalid())?
}

pub struct Tools {
    pub ffprobe: PathBuf,
    pub ffmpeg: PathBuf,
    pub converter: PathBuf,
}
pub struct Prepared {
    pub path: PathBuf,
    pub info: AudioInfo,
    pub plan: Plan,
    pub original: AudioInfo,
}
impl Tools {
    pub async fn prepare(
        &self,
        source: &Path,
        expected: i64,
        tolerance: i64,
        combined: bool,
        transcode: bool,
        budget: u64,
    ) -> Result<Prepared> {
        let dir = source.parent().ok_or_else(invalid)?;
        let name = source
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|v| v.starts_with("source."))
            .ok_or_else(invalid)?;
        let original = inspect(&self.ffprobe, source).await?;
        if combined && budget > 0 && original.size_bytes as u64 > budget {
            return Err(AppError::new(
                Code::TransferBudgetExceeded,
                "Größenlimit überschritten.",
            ));
        }
        original.verify(expected, tolerance, combined)?;
        let (plan, ext) = original.plan(transcode)?;
        let output = format!("audio.{ext}");
        let path = dir.join(&output);
        if plan == Plan::Keep {
            tokio::fs::hard_link(source, &path)
                .await
                .map_err(|_| failed())?;
            tokio::fs::remove_file(source).await.map_err(|_| failed())?;
        } else {
            if !self.converter.is_absolute() || !self.ffmpeg.is_absolute() {
                return Err(failed());
            }
            let mut cmd = Command::new(&self.converter);
            cmd.env_clear()
                .current_dir(dir)
                .arg("convert-staged")
                .arg(&self.ffmpeg)
                .arg(name)
                .arg(&output)
                .arg(if plan == Plan::Transcode {
                    "transcode"
                } else {
                    "copy"
                })
                .arg(original.bitrate_kbps.to_string())
                .kill_on_drop(true)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if !matches!(timeout(Duration::from_secs(600),cmd.status()).await,Ok(Ok(s)) if s.success())
            {
                return Err(failed());
            }
        }
        let info = inspect(&self.ffprobe, &path).await?;
        info.verify(expected, tolerance, false)?;
        let codec = if plan == Plan::Transcode {
            "opus"
        } else {
            original.codec.as_str()
        };
        if info.codec != codec {
            return Err(invalid());
        }
        Ok(Prepared {
            path,
            info,
            plan,
            original,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn measured_tracks_and_fallback() {
        let mut info=AudioInfo::parse(&json!({"streams":[{"codec_type":"video","disposition":{"attached_pic":1}},{"codec_type":"audio","codec_name":"opus","duration":"N/A"}],"format":{"format_name":"matroska,webm","duration":"15.3","bit_rate":"96000"}}),99).unwrap();
        assert_eq!(info.video_streams, 0);
        assert_eq!(info.duration_ms, 15300);
        assert_eq!(info.plan(true).unwrap(), (Plan::Remux, "opus"));
        assert!(info.verify(19301, 4000, false).is_err());
        assert!(info.verify(19300, 4000, false).is_ok());
        info.video_streams = 1;
        assert_eq!(info.plan(true).unwrap(), (Plan::Extract, "opus"));
        assert!(info.verify(15300, 0, false).is_err());
        info.codec = "unknown".into();
        assert!(info.plan(true).is_err());
        assert!(
            AudioInfo::parse(
                &json!({"streams":[{"codec_type":"audio","codec_name":"opus","duration":"NaN"}]}),
                1
            )
            .is_err()
        );
    }
}
