//! Connect the persistent dispatcher to the catalogue and library. A weak
//! dispatcher handle in the API prevents a cycle with the executor's Auth.
pub(super) mod extras;
mod resolve;
mod stage;
mod transfer;
use super::media::worker::Sessions;
pub(crate) use super::media::worker::close_sessions;
use super::{Auth, Result, internal, providers, retag, runtime, storage};
use crate::{
    config::Config,
    dispatch::{self, Dispatcher, Executor, Health, ItemRun, Outcome, Plan, ResolveRun, Work},
    placement::{self, Library, Lookup},
};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use ytmdl_server::apperr::{AppError, Code};

struct Pipeline {
    auth: Arc<Auth>,
    library: Library,
    providers: dispatch::Providers,
    staging: stage::StageStore,
    tolerance: i64,
    transfer: transfer::Transfer,
    sessions: Arc<Sessions>,
    health_cache: tokio::sync::Mutex<Option<(std::time::Instant, Health)>>,
    offline: bool,
}
fn skipped(track_id: Option<String>) -> Outcome {
    Outcome::Skipped {
        track_id,
        reason: AppError::new(
            Code::AlreadyExists,
            "Aufnahme bereits vorhanden oder keine Kopie erforderlich.",
        ),
    }
}
impl Pipeline {
    async fn process(&self, run: ItemRun) -> Result<Outcome> {
        let track: placement::Track =
            serde_json::from_value(run.item.track.clone()).map_err(|_| internal())?;
        let settings = run.settings();
        let copies = run.job.options["copies_only"] == true;
        let skip = copies
            || run.job.options["skip_existing"]
                .as_bool()
                .unwrap_or(settings.skip_existing);
        let root = self.auth.library_root.clone().ok_or_else(internal)?;
        let writable = storage::check(root).await;
        let artist_id = if let Some(key) = run.job.options["canonical_artist_id"]
            .as_str()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            Some(key.to_owned())
        } else if run.job.kind == "artist" {
            self.library
                .canonical_artist(&run.job.metadata_provider, &run.job.target_id)
                .await?
        } else {
            None
        };
        if let Err(error) = writable {
            if !self.offline
                || copies
                || self.staging.holds(&run.item.id)
                || !error.code.is_storage_wait()
            {
                return Err(error);
            }
            return self.download(&run, track, artist_id).await;
        }
        if skip {
            match self.library.lookup(&track).await? {
                Lookup::Held { track_id } => return Ok(skipped(Some(track_id))),
                Lookup::Elsewhere(existing) => {
                    if !copies && !settings.complete_releases {
                        return Ok(skipped(Some(existing.track_id)));
                    }
                    let key = existing.track_id.clone();
                    self.staging.check().await?;
                    let work = self.staging.begin(&run.item.id).await?;
                    let src = json!({"source_provider":existing.source.provider,"source_id":existing.source.id,"source_url":existing.source.url});
                    let data = run.item.track.clone();
                    let mut copy_settings = settings.clone();
                    copy_settings.lyrics_enabled = false;
                    let (cover, _) = tokio::select! {
                        _=run.cancelled()=>return Err(AppError::new(Code::JobCancelled,"Auftrag abgebrochen.")),
                        extra=extras::lookup(&self.auth,&track,&copy_settings,"")=>extra
                    };
                    let embedded = cover.clone().filter(|_| settings.embed_cover);
                    let copy = placement::Copy {
                        track,
                        existing,
                        staging: work.dir()?,
                        cover: cover.filter(|_| settings.write_cover_file),
                        artist_id,
                    };
                    let _permit = run.finalizing().await?;
                    let result = self
                        .library
                        .place_copy(copy, move |dir, name| {
                            retag::tag_private(dir, name, &data, &src, embedded.as_deref())
                                .map(|_| ())
                        })
                        .await?;
                    return Ok(match result {
                        Some(stored) => Outcome::Completed {
                            track_id: stored.track_id,
                            file_id: stored.file_id.unwrap_or_default(),
                        },
                        None => skipped(Some(key)),
                    });
                }
                Lookup::Missing if copies => {
                    return Ok(Outcome::Skipped {
                        track_id: None,
                        reason: AppError::new(
                            Code::TrackNotFound,
                            "Keine passende Aufnahme in der Bibliothek.",
                        ),
                    });
                }
                Lookup::Missing => {}
            }
        }
        if let Some(download) = self.staging.resume(&run.item, artist_id.clone()).await? {
            return self.commit_download(&run, download).await;
        }
        self.download(&run, track, artist_id).await
    }
}
impl Executor for Pipeline {
    fn staged_items(&self) -> Work<'_, Vec<String>> {
        Box::pin(self.staging.staged_items())
    }
    fn discard(&self, items: Vec<String>) -> Work<'_, ()> {
        Box::pin(self.staging.discard(items))
    }
    fn capacity(&self) -> Option<usize> {
        self.sessions.capacity()
    }
    fn usable_session(&self) -> bool {
        self.sessions.usable()
    }
    fn providers(&self) -> dispatch::Providers {
        self.providers.clone()
    }
    fn resolve(self: Arc<Self>, run: ResolveRun) -> Work<'static, Result<Plan>> {
        Box::pin(async move { resolve::resolve(&self.auth, run, self.tolerance).await })
    }
    fn execute(self: Arc<Self>, run: ItemRun) -> Work<'static, Result<Outcome>> {
        Box::pin(async move { self.process(run).await })
    }
    fn health(&self) -> Work<'_, Health> {
        Box::pin(async move {
            let mut cached = self.health_cache.lock().await;
            if let Some((at, value)) = *cached
                && at.elapsed() < std::time::Duration::from_secs(5)
            {
                return value;
            }
            let root = self.auth.library_root.clone();
            let staging_space = self.staging.check().await.is_ok();
            let library = tokio::task::spawn_blocking(move || {
                root.is_some_and(|dir| {
                    storage::writable(&dir).is_ok()
                        && storage::available(&dir).is_some_and(|free| free > 0)
                })
            })
            .await
            .unwrap_or(false);
            let health = Health {
                library,
                offline_staging: self.offline && staging_space,
                staging_space,
            };
            *cached = Some((std::time::Instant::now(), health));
            health
        })
    }
}

pub(crate) async fn start(auth: Arc<Auth>, config: &Config) -> Result<Arc<Dispatcher>> {
    let Some(runtime::Backend::Local(local)) = &auth.scheduler else {
        return Err(internal());
    };
    let root = auth.library_root.clone().ok_or_else(internal)?;
    let staging = std::env::var_os("YTMDL_STAGING_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| config.downloads.staging_dir.clone().into());
    if !staging.is_absolute() || !staging.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(internal());
    }
    let tolerance = config.matching.duration_tolerance_ms;
    let metadata = if std::env::var("YTMDL_RUST_PROVIDERS").as_deref() == Ok("1") {
        providers::worker::names(&auth)?
    } else {
        local.metadata.clone()
    };
    if metadata.is_empty() {
        return Err(internal());
    }
    let (transfer, media) = transfer::Transfer::new(config)?;
    let cooldowns = Arc::new(dispatch::Cooldowns::default());
    let sessions = Arc::new(Sessions::new(&auth, cooldowns.clone()).await?);
    let executor = Arc::new(Pipeline {
        transfer,
        sessions: sessions.clone(),
        health_cache: Default::default(),
        offline: config.downloads.allow_offline_staging,
        auth: auth.clone(),
        library: Library::new(auth.db.clone(), root, tolerance as i32, storage::writable),
        staging: stage::StageStore::open(
            &staging,
            config.downloads.staging_min_free_bytes,
            config.downloads.staging_max_bytes,
        )?,
        tolerance,
        providers: dispatch::Providers { metadata, media },
    });
    let settings = dispatch::Settings {
        max_workers: config.downloads.concurrent as usize,
        max_waiting_jobs_per_user: config.downloads.max_waiting_jobs_per_user,
        skip_existing: config.downloads.skip_existing,
        embed_cover: config.library.embed_cover,
        write_cover_file: config.library.write_cover_file,
        lyrics_enabled: config.library.lyrics_enabled,
        lyrics_write_sidecar: config.library.lyrics_write_sidecar,
        lyrics_genius_enabled: config.providers.genius.enabled,
        match_min_score: config.matching.min_score,
        ..Default::default()
    };
    let worker = Dispatcher::start(dispatch::Options {
        db: auth.db.clone(),
        executor,
        cooldowns,
        settings,
        track_timeout: config.downloads.track_timeout,
    })
    .await?;
    local
        .dispatcher
        .set(Arc::downgrade(&worker))
        .map_err(|_| internal())?;
    sessions.watch(&worker, auth.events.stopped());
    let mut events = worker.events();
    let hub = auth.events.clone();
    let mut stop = hub.stopped();
    tokio::spawn(async move {
        loop {
            tokio::select! {
            _=stop.changed()=>break,
            event=events.recv()=>match event{
            Ok(event)=>hub.broadcast(&event.job,event.name,event.data),
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>continue,
            Err(_)=>break,
            }
            }
        }
    });
    Ok(worker)
}
