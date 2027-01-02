use super::{Config, ItemRun, Outcome, Pipeline, Result, internal, placement, retag, stage};
use crate::{
    dispatch::Origin,
    transport::{self, Endpoint, Provider, Transport},
};
use serde_json::json;
use std::{env, path::PathBuf};
use ytmdl_server::{
    apperr::{AppError, Code},
    audio::Tools,
};

pub(super) struct Transfer {
    client: Transport,
    tools: Tools,
    budget: u64,
    transcode: bool,
}
fn executable(name: &str) -> Result<PathBuf> {
    crate::standalone::executable(name).ok_or_else(internal)
}
impl Transfer {
    pub fn new(cfg: &Config) -> Result<(Self, Vec<String>)> {
        let p = &cfg.providers;
        let d = &cfg.downloads;
        let t = &cfg.tools;
        let mut providers = Vec::new();
        let mut add = |provider, enabled, requests_per_second, burst: i64| {
            if enabled {
                providers.push(Endpoint {
                    provider,
                    requests_per_second,
                    burst: burst.max(0) as u32,
                })
            }
        };
        add(
            Provider::YtMusic,
            p.ytmusic.enabled,
            p.ytmusic.requests_per_second,
            p.ytmusic.burst,
        );
        add(
            Provider::YouTube,
            p.youtube.enabled,
            p.youtube.requests_per_second,
            p.youtube.burst,
        );
        add(
            Provider::SoundCloud,
            p.soundcloud.enabled,
            p.soundcloud.requests_per_second,
            p.soundcloud.burst,
        );
        let default_provider = p.default_media.parse::<Provider>()?;
        let mut names: Vec<String> = providers
            .iter()
            .map(|e| e.provider.name().to_owned())
            .collect();
        names.sort_by_key(|name| name != default_provider.name());
        let tools = Tools {
            ffprobe: executable(&t.ffprobe_path)?,
            ffmpeg: executable(&t.ffmpeg_path)?,
            converter: env::current_exe().map_err(|_| internal())?,
        };
        let mut budget = transport::Budget::default();
        if d.combined_fallback_max_bytes > 0 {
            budget.max_bytes = d.combined_fallback_max_bytes as u64
        }
        if !d.combined_fallback_timeout.is_zero() {
            budget.timeout = d.combined_fallback_timeout
        }
        let client = Transport::new(transport::Config {
            ytdlp: executable(&t.ytdlp_path)?,
            ffmpeg: Some(tools.ffmpeg.clone()),
            player_clients: t.player_clients.clone(),
            query_timeout: t.timeout,
            providers,
            default_provider,
            search_limit: cfg.matching.candidate_limit as usize,
            duration_tolerance_ms: cfg.matching.duration_tolerance_ms,
            retries: d.max_retries as u32,
            combined: d.combined_audio_fallback.then_some(budget),
        })?;
        Ok((
            Self {
                client,
                tools,
                budget: budget.max_bytes,
                transcode: d.allow_transcode,
            },
            names,
        ))
    }
}
impl Pipeline {
    async fn acquire(
        &self,
        run: &ItemRun,
        track: &placement::Track,
        work: &stage::Attempt,
    ) -> Result<(String, placement::Audio, placement::Source)> {
        let settings = run.settings();
        let mut access = self.sessions.enter().await?;
        let progress = |p: transport::Progress| run.progress(p.percent);
        let preferred = run.job.media_provider.trim();
        let request = transport::Request {
            target: &track.recording,
            provider: if preferred.is_empty() {
                None
            } else {
                Some(preferred.parse()?)
            },
            manual: matches!(run.job.origin(), Origin::Manual),
            cookies: access.cookie(),
            min_score: settings.match_min_score,
            rate_limit: &settings.rate_limit,
            gate: &access,
            progress: Some(&progress),
        };
        let source = match self.transfer.client.resolve(&request).await {
            Ok(s) => s,
            Err(e) => return Err(access.failure(e)),
        };
        let provider = source.provider.name();
        run.downloading(provider, &source.id, &source.url, source.score)
            .await?;
        let media = match self
            .transfer
            .client
            .fetch(&request, &source, work.path())
            .await
        {
            Ok(m) => m,
            Err(e) => return Err(access.failure(e)),
        };
        crate::METRICS.add(
            &["download", source.provider.family().name(), "bytes"],
            media.size_bytes,
        );
        let prepared = self
            .transfer
            .tools
            .prepare(
                &media.path,
                track.recording.duration_ms,
                self.tolerance,
                source.format.combined,
                self.transfer.transcode,
                self.transfer.budget,
            )
            .await?;
        access.success(source.provider.family());
        run.verified(provider).await?;
        let name = prepared
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(internal)?
            .to_owned();
        let info = prepared.info;
        let audio = placement::Audio {
            codec: info.codec,
            container: info.container,
            bitrate_kbps: info.bitrate_kbps,
            sample_rate: info.sample_rate.try_into().map_err(|_| internal())?,
            channels: info.channels.try_into().map_err(|_| internal())?,
            duration_ms: info.duration_ms,
        };
        Ok((
            name,
            audio,
            placement::Source {
                provider: provider.into(),
                id: source.id,
                url: source.url,
            },
        ))
    }
    pub(super) async fn download(
        &self,
        run: &ItemRun,
        track: placement::Track,
        artist_id: Option<String>,
    ) -> Result<Outcome> {
        if !run.item.staged_sha256.is_empty() {
            run.staged("", 0, "").await?;
        }
        self.staging.check().await?;
        let work = self.staging.begin(&run.item.id).await?;
        run.matching().await?;
        let (name, audio, source) = tokio::select! {
            biased;
            _=run.cancelled()=>return Err(AppError::new(Code::JobCancelled,"Auftrag abgebrochen.")),
            result=self.acquire(run,&track,&work)=>result?,
        };
        let settings = run.settings();
        let video_id = match source.provider.as_str() {
            "youtube" | "ytmusic" => source.id.as_str(),
            _ => "",
        };
        let (cover, lyrics) = tokio::select! {
            _=run.cancelled()=>return Err(AppError::new(Code::JobCancelled,"Auftrag abgebrochen.")),
            extra=super::extras::lookup(&self.auth,&track,&settings,video_id)=>extra
        };
        let embedded = cover.clone().filter(|_| settings.embed_cover);
        let dir = work.dir()?;
        let doc = run.item.track.clone();
        let src = json!({"source_provider":source.provider,"source_id":source.id,"source_url":source.url});
        let staged = tokio::task::spawn_blocking(move || -> Result<_> {
            let (sha256, size) = retag::tag_private(&dir, &name, &doc, &src, embedded.as_deref())?;
            Ok(placement::Staged {
                dir,
                name,
                sha256,
                size,
                audio,
            })
        })
        .await
        .map_err(|_| internal())??;
        let download = placement::Download {
            track,
            source,
            staged,
            cover: cover.filter(|_| settings.write_cover_file),
            lyrics: lyrics.filter(|_| settings.lyrics_write_sidecar),
            artist_id,
        };
        if let Ok(path) = self.staging.keep(&run.item.id, &download).await {
            run.staged(
                &path,
                download.staged.size.try_into().map_err(|_| internal())?,
                &download.staged.sha256,
            )
            .await?;
        } else {
            eprintln!("Verified media could not be retained for restart.");
        }
        self.commit_download(run, download).await
    }
    pub(super) async fn commit_download(
        &self,
        run: &ItemRun,
        download: placement::Download,
    ) -> Result<Outcome> {
        super::storage::check(self.auth.library_root.clone().ok_or_else(internal)?).await?;
        let _permit = run.finalizing().await?;
        let stored = self.library.place_download(download).await?;
        Ok(Outcome::Completed {
            track_id: stored.track_id,
            file_id: stored.file_id.ok_or_else(internal)?,
        })
    }
}
