use std::{path::PathBuf, process::Command};
use ytmdl_server::{
    apperr::Code,
    audio::{Plan, Tools},
};
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[tokio::test]
async fn staged_audio() {
    let Some(ffmpeg) = std::env::var_os("YTMDL_TEST_FFMPEG") else {
        return;
    };
    let ffmpeg = PathBuf::from(ffmpeg);
    let tools = Tools {
        ffprobe: ffmpeg.with_file_name("ffprobe"),
        ffmpeg,
        converter: env!("CARGO_BIN_EXE_ytmdl-server").into(),
    };
    for (format, combined, encode, expected) in [
        ("webm", true, true, Plan::Extract),
        ("webm", false, false, Plan::Remux),
        ("flac", false, false, Plan::Keep),
        ("flac", false, true, Plan::Transcode),
    ] {
        let fixture = Fixture(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
        std::fs::create_dir(&fixture.0).unwrap();
        let source = fixture.0.join(format!("source.{format}"));
        let mut cmd = Command::new(&tools.ffmpeg);
        cmd.args(["-nostdin", "-v", "error", "-f", "lavfi", "-i", "anullsrc"]);
        if combined {
            cmd.args(["-f", "lavfi", "-i", "color=black:s=16x16", "-c:v", "libvpx"]);
        }
        if format == "webm" {
            cmd.args(["-c:a", "libopus"]);
        }
        assert!(
            cmd.args(["-t", "0.5"])
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );
        if combined {
            assert_eq!(
                tools
                    .prepare(&source, 500, 40, true, true, 1)
                    .await
                    .err()
                    .unwrap()
                    .code,
                Code::TransferBudgetExceeded
            );
            assert!(
                tools
                    .prepare(&source, 500, 40, false, true, 0)
                    .await
                    .is_err()
            );
        }
        assert!(
            tools
                .prepare(&source, 5000, 40, combined, encode, 0)
                .await
                .is_err()
        );
        let result = tools
            .prepare(&source, 500, 40, combined, encode, 0)
            .await
            .unwrap();
        assert_eq!(result.plan, expected);
        assert_eq!(result.info.video_streams, 0);
        assert_eq!(
            result.info.codec,
            if expected == Plan::Keep {
                "flac"
            } else {
                "opus"
            }
        );
        assert!(result.path.is_file());
    }
}
