//! Merging artists that exist twice: the proven ones, or a chosen pair.
use crate::discovery::{self, literal};
use crate::engine::{Database, Deploy};
use crate::process::{Ctx, Input};
use crate::project::{Config, Env, Lock, State, effective, read_env};
use crate::update::confirmed;
use crate::util::{Context, Error, Result, file_size, lossy, random_hex, redact};
use crate::{Global, backup, err, fail, out};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub struct Options<'a> {
    pub global: &'a Global,
    pub apply: bool,
    pub assume_yes: bool,
    pub verbose: bool,
    pub backup_dir: &'a str,
    /// Reads from this database instead of the container; only for a preview.
    pub db_url: &'a str,
}

// --- Choosing what belongs together --------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
struct Artist {
    id: String,
    name: String,
    provider: String,
    source_id: String,
    image_url: String,
    created_at: DateTime<Utc>,
    release_count: i64,
    track_count: i64,
    has_sub: bool,
}

impl Artist {
    fn items(&self) -> i64 {
        self.release_count + self.track_count
    }
    /// The ID was derived from the name, not given by a provider.
    fn is_synthetic(&self) -> bool {
        let id = self.source_id.trim();
        id.is_empty() || id.starts_with("artist:")
    }
    fn image(&self) -> &str {
        self.image_url.trim()
    }
    /// The smallest rank stays: subscribed, real ID, artwork, most items, oldest.
    fn rank(&self) -> impl Ord + use<'_> {
        (
            !self.has_sub,
            self.is_synthetic(),
            self.image().is_empty(),
            Reverse(self.items()),
            self.created_at,
            &self.id,
        )
    }
}

struct Proven {
    name: String,
    winner: Artist,
    duplicates: Vec<Artist>,
}

struct Ambiguous {
    name: String,
    reason: String,
    artists: Vec<Artist>,
}

/// The first artwork there is, the winner's before those of the duplicates.
fn best_image<'a>(winner: &'a Artist, duplicates: &'a [Artist]) -> &'a str {
    std::iter::once(winner)
        .chain(duplicates)
        .map(Artist::image)
        .find(|image| !image.is_empty())
        .unwrap_or_default()
}

/// Equal names alone prove nothing: only rows of one provider with at most one
/// real ID are the same artist, and only synthetic rows are ever removed.
fn analyze(artists: Vec<Artist>) -> (Vec<Proven>, Vec<Ambiguous>) {
    let mut clusters: BTreeMap<String, Vec<Artist>> = BTreeMap::new();
    for artist in artists {
        let name = artist.name.trim().to_lowercase();
        clusters.entry(name).or_default().push(artist);
    }
    let (mut proven, mut ambiguous) = (vec![], vec![]);
    for (name, artists) in clusters {
        if artists.len() < 2 {
            continue;
        }
        let providers: BTreeSet<_> = artists.iter().map(|a| a.provider.as_str()).collect();
        let real: BTreeSet<_> = artists
            .iter()
            .filter(|a| !a.is_synthetic())
            .map(|a| a.source_id.as_str())
            .collect();
        let reason = if providers.len() > 1 {
            let providers: Vec<_> = providers.into_iter().collect();
            format!(
                "Multiple providers ({}) share name; cross-provider merging requires explicit operator confirmation or subscription provenance",
                providers.join(", ")
            )
        } else if real.len() > 1 {
            format!(
                "Multiple distinct real {} IDs ({} distinct IDs) share name; distinct catalog entities must not be merged",
                artists[0].provider,
                real.len()
            )
        } else {
            let best = (0..artists.len())
                .min_by(|a, b| artists[*a].rank().cmp(&artists[*b].rank()))
                .unwrap_or(0);
            let mut duplicates = artists;
            let winner = duplicates.remove(best);
            duplicates.retain(Artist::is_synthetic);
            if !duplicates.is_empty() {
                proven.push(Proven {
                    name,
                    winner,
                    duplicates,
                });
            }
            continue;
        };
        ambiguous.push(Ambiguous {
            name,
            reason,
            artists,
        });
    }
    (proven, ambiguous)
}

/// Different real IDs of one provider are different artists, whoever asks.
fn refuse_distinct(canonical: &Artist, duplicates: &[Artist]) -> Result {
    let differ = |a: &Artist, b: &Artist| {
        !a.is_synthetic()
            && !b.is_synthetic()
            && a.provider == b.provider
            && a.source_id != b.source_id
    };
    let show = |a: &Artist| format!("{} ({}:{})", a.id, a.provider, a.source_id);
    for duplicate in duplicates {
        if differ(canonical, duplicate) {
            fail!(
                "safety rejection: cannot merge duplicate {} into canonical {}; distinct real IDs on the same provider represent separate catalog entities",
                show(duplicate),
                show(canonical)
            );
        }
    }
    for (i, a) in duplicates.iter().enumerate() {
        if let Some(b) = duplicates[..i].iter().find(|b| differ(a, b)) {
            fail!(
                "safety rejection: duplicate {} and {} have distinct real IDs on provider {}",
                show(a),
                show(b),
                a.provider
            );
        }
    }
    Ok(())
}

// --- Database ------------------------------------------------------------------------

enum Library<'a> {
    Container(&'a Deploy, &'a Database),
    Direct(&'a str),
}

const SAME_NAME: &str =
    "LOWER(a.name) IN (SELECT LOWER(name) FROM artists GROUP BY LOWER(name) HAVING COUNT(*) > 1)";

impl Library<'_> {
    fn artists(&self, ctx: Ctx, condition: &str) -> Result<Vec<Artist>> {
        let sql = format!(
            "SELECT COALESCE(json_agg(t), '[]'::json)::text FROM (
    SELECT a.id, a.name, a.provider, a.source_id,
        COALESCE(a.image_url, '') AS image_url, a.created_at,
        (SELECT COUNT(*) FROM releases r WHERE r.artist_id = a.id) AS release_count,
        (SELECT COUNT(*) FROM tracks t WHERE t.artist_id = a.id) AS track_count,
        EXISTS(
            SELECT 1 FROM artist_subscriptions s
            WHERE s.provider = a.provider AND s.artist_source_id = a.source_id
        ) AS has_sub
    FROM artists a
    WHERE {condition}
    ORDER BY LOWER(a.name), a.provider, a.created_at, a.id
) t;"
        );
        let json = match self {
            Library::Container(deploy, db) => {
                db.validate()?;
                deploy
                    .query(ctx, &db.user, &db.name, &sql)
                    .context("artist query failed")?
                    .text()
            }
            Library::Direct(url) => ctx
                .timeout(Duration::from_secs(60))
                .block_on(read_directly(url, sql))?
                .map_err(|e| {
                    Error::Message(redact(&format!("direct database query failed: {e}")))
                })?,
        };
        serde_json::from_str(&json).context("failed parsing artist JSON")
    }

    fn by_id(&self, ctx: Ctx, ids: &[String]) -> Result<Vec<Artist>> {
        let ids: Vec<_> = ids.iter().map(|id| literal(id)).collect();
        self.artists(ctx, &format!("a.id::text IN ({})", ids.join(", ")))
    }
}

async fn read_directly(url: &str, sql: String) -> sqlx::Result<String> {
    use sqlx::Connection;
    let mut db = sqlx::PgConnection::connect(url).await?;
    // Every value inside is a quoted literal.
    let json = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .fetch_one(&mut db)
        .await?;
    db.close().await?;
    Ok(json)
}

/// Moves everything of the duplicates to the winner in one transaction.
/// Returns how many releases and tracks moved.
fn merge_rows(
    ctx: Ctx,
    deploy: &Deploy,
    db: &Database,
    winner: &str,
    duplicates: &[Artist],
    image: &str,
) -> Result<(i64, i64)> {
    db.validate()?;
    // The values stand inside a dollar-quoted block. A random delimiter keeps
    // any of them from closing it.
    let tag = format!("$m{}$", random_hex(16)?);
    let (winner, image) = (literal(winner), literal(image));
    let duplicates: Vec<_> = duplicates.iter().map(|d| literal(&d.id)).collect();
    let duplicates = duplicates.join(", ");
    let script = format!(
        "BEGIN;
SET LOCAL client_min_messages = notice;
DO {tag}
DECLARE
    v_rel_count int;
    v_trk_count int;
BEGIN
    PERFORM id FROM artists WHERE id = {winner} FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'canonical artist no longer exists';
    END IF;
    PERFORM id FROM artists WHERE id IN ({duplicates}) FOR UPDATE;

    SELECT COUNT(*) INTO v_rel_count FROM releases WHERE artist_id IN ({duplicates});
    SELECT COUNT(*) INTO v_trk_count FROM tracks WHERE artist_id IN ({duplicates});

    IF EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'artist_sources') THEN
        DELETE FROM artist_sources
        WHERE artist_id IN ({duplicates})
          AND (provider, source_id) IN (
              SELECT provider, source_id FROM artist_sources WHERE artist_id = {winner}
          );
        UPDATE artist_sources SET artist_id = {winner}, is_primary = false, updated_at = NOW()
        WHERE artist_id IN ({duplicates});
    END IF;

    UPDATE releases SET artist_id = {winner}, updated_at = NOW() WHERE artist_id IN ({duplicates});
    UPDATE tracks SET artist_id = {winner}, updated_at = NOW() WHERE artist_id IN ({duplicates});

    IF EXISTS (SELECT 1 FROM information_schema.tables WHERE table_name = 'library_audit_findings') THEN
        UPDATE library_audit_findings SET artist_id = {winner} WHERE artist_id IN ({duplicates});
    END IF;

    IF {image} <> '' THEN
        UPDATE artists SET image_url = {image}, updated_at = NOW()
        WHERE id = {winner} AND (image_url IS NULL OR image_url = '');
    END IF;

    DELETE FROM artists WHERE id IN ({duplicates});

    RAISE NOTICE 'MERGE_OK:%:%', v_rel_count, v_trk_count;
END {tag};
COMMIT;"
    );
    let command = [
        "psql",
        "-U",
        &db.user,
        "-d",
        &db.name,
        "-v",
        "ON_ERROR_STOP=1",
        "-c",
        &script,
    ];
    let done = deploy
        .exec(ctx, "db", Input::None, &command)
        .context("failed executing merge transaction")?;
    moved_counts(&(lossy(&done.stdout) + &lossy(&done.stderr)))
        .ok_or_else(|| Error::Message("merge transaction reported no result".into()))
}

fn moved_counts(output: &str) -> Option<(i64, i64)> {
    let (_, counts) = output.split_once("MERGE_OK:")?;
    let (releases, tracks) = counts.lines().next()?.split_once(':')?;
    Some((releases.trim().parse().ok()?, tracks.trim().parse().ok()?))
}

fn check_integrity(ctx: Ctx, deploy: &Deploy, db: &Database) -> Result {
    let sql = "SELECT
    (SELECT COUNT(*) FROM releases r LEFT JOIN artists a ON r.artist_id = a.id WHERE a.id IS NULL) AS dangling_releases,
    (SELECT COUNT(*) FROM tracks t LEFT JOIN artists a ON t.artist_id = a.id WHERE a.id IS NULL) AS dangling_tracks;";
    let found = deploy
        .query(ctx, &db.user, &db.name, sql)
        .context("integrity check query failed")?
        .text();
    match found.split_once('|') {
        Some(("0", "0")) => Ok(()),
        Some((releases, tracks)) => fail!(
            "referential integrity violation detected: {releases} dangling releases, {tracks} dangling tracks"
        ),
        None => fail!("integrity check returned no counts"),
    }
}

// --- Maintenance window -----------------------------------------------------------------

struct Installation {
    env: Env,
    db: Database,
    /// `None` when reading from `--db-url`.
    deploy: Option<Deploy>,
    _lock: Option<Lock>,
}

fn open(ctx: Ctx, options: &Options, verb: &str) -> Result<Installation> {
    let project = options.global.project.as_path();
    let lock = if options.apply {
        Some(Lock::acquire(project).context("failed acquiring update lock")?)
    } else {
        if let Some(holder) = Lock::holder(project) {
            err!(
                "warning: update lock currently held by PID {}\n",
                holder.pid
            );
        }
        None
    };
    match State::load(project) {
        Ok(Some(state)) if state.status.is_interrupted() => fail!(
            "cannot {verb}: interrupted update transaction detected ({}); recovery required",
            state.status
        ),
        Err(e) if options.apply => fail!("cannot {verb}: {e}"),
        _ => {}
    }
    let env = read_env(project);
    let db = Database::effective(&env);
    let deploy = if options.db_url.is_empty() {
        let deploy = options
            .global
            .deploy(ctx, options.apply)
            .map_err(|(what, e)| format!("{what} resolution failed: {e}"))?;
        if options.apply
            && let Ok((active @ 1.., _)) = db.queue(ctx, &deploy)
        {
            fail!(
                "cannot {verb}: {active} active jobs currently running in background queue; please wait for queue to finish or pause queue"
            );
        }
        Some(deploy)
    } else if options.apply {
        fail!(
            "mutating maintenance via --db-url is not permitted; mutating operations require the managed container lifecycle (quiescent backend + validated backup)"
        );
    } else {
        None
    };
    Ok(Installation {
        env,
        db,
        deploy,
        _lock: lock,
    })
}

/// The backend is stopped while this lives, and started again at the latest
/// when it is dropped, whatever happened in between.
struct Window<'a> {
    deploy: &'a Deploy,
    installation: &'a Installation,
    version: Option<String>,
    stopped: bool,
    backup: backup::Backup,
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        if self.stopped {
            restore_backend(self.deploy, self.version.as_deref());
        }
    }
}

fn restore_backend(deploy: &Deploy, version: Option<&str>) {
    out!("Restoring backend service...\n");
    if let Err(e) = deploy.up(Ctx::BACKGROUND, version, &["backend"]) {
        err!("warning: the backend is still stopped: {e}\n");
    }
}

fn open_window<'a>(
    ctx: Ctx,
    installation: &'a Installation,
    deploy: &'a Deploy,
    options: &Options,
    (operation, purpose): (&str, &str),
) -> Result<Window<'a>> {
    let version = Some(effective("YTMDL_VERSION", &installation.env)).filter(|v| !v.is_empty());
    out!("Stopping backend service to ensure database quiescence...\n");
    let prepared = deploy
        .stop_backend(ctx)
        .context("failed stopping backend service")
        .and_then(|_| {
            out!("Creating pre-{operation} database backup...\n");
            backup::create(
                ctx,
                deploy,
                &backup::Options {
                    dir: options.backup_dir,
                    current: version.as_deref().unwrap_or_default(),
                    target: purpose,
                    db: &installation.db,
                    locked: true,
                },
            )
            .map_err(|e| {
                let operation = operation.to_uppercase();
                Error::Message(format!(
                    "PRE-{operation} BACKUP FAILED: {e} (0 database writes performed)"
                ))
            })
        });
    let backup = match prepared {
        Ok(backup) => backup,
        Err(e) => {
            restore_backend(deploy, version.as_deref());
            return Err(e);
        }
    };
    let size = file_size(backup.size);
    out!("Backup created: {} ({size}, PASS)\n\n", backup.path);
    Ok(Window {
        deploy,
        installation,
        version,
        stopped: true,
        backup,
    })
}

impl Window<'_> {
    /// Starts the backend and waits a moment for it. The change is already
    /// done, so a problem here is only reported.
    fn close(&mut self, ctx: Ctx, global: &Global) {
        out!("Restarting backend service...\n");
        let services = ["backend"];
        if let Err(e) = self.deploy.up(ctx, self.version.as_deref(), &services) {
            err!("warning: failed restarting backend service: {e}\n");
            return;
        }
        self.stopped = false;
        out!("Backend service restarted successfully.\n");
        let stored = Config::load(&global.project).base_url;
        let env = &self.installation.env;
        let deploy = Some(self.deploy);
        let Some(url) = discovery::base_url(ctx, &global.base_url, &stored, deploy, env) else {
            return;
        };
        let accept = |h: &discovery::Health| h.is_ok() || h.database_ok;
        match discovery::wait_healthy(ctx, &url, Duration::from_secs(15), accept) {
            Ok(health) => out!(
                "Backend health verification: PASS (status: {})\n\n",
                health.status
            ),
            Err(e) => err!("warning: backend health check unverified: {e}\n\n"),
        }
    }
}

const PREVIEW: &str = "DRY RUN (read-only preview, 0 writes)";
const APPLIED: &str = "MUTATING (applied to database)";

fn declined(options: &Options, warning: &str, subject: &str) -> bool {
    if options.assume_yes {
        return false;
    }
    out!("WARNING: {warning}\n");
    out!("A validated database backup will be created before any modifications are applied.\n\n");
    if confirmed("Are you sure you want to proceed?") {
        out!("\n");
        return false;
    }
    out!("{subject} cancelled by user (0 modifications made).\n");
    true
}

// --- reconcile-artists -------------------------------------------------------------------

pub fn reconcile(ctx: Ctx, options: &Options) -> Result<i32> {
    let installation = open(ctx, options, "reconcile")?;
    let db = &installation.db;
    let library = match &installation.deploy {
        Some(deploy) => Library::Container(deploy, db),
        None => Library::Direct(options.db_url),
    };
    let failed = "reconciliation failed";
    let warning = "This will merge proved duplicate artist entities in the YTMDL library.";
    if options.apply && declined(options, warning, "Reconciliation") {
        return Ok(0);
    }
    let mut window = match &installation.deploy {
        Some(deploy) if options.apply => Some(open_window(
            ctx,
            &installation,
            deploy,
            options,
            ("reconciliation", "reconcile"),
        )?),
        _ => None,
    };

    let found = library.artists(ctx, SAME_NAME).context(failed)?;
    let scanned = found.len();
    let (proven, ambiguous) = analyze(found);
    let rows = |groups: &[Proven]| groups.iter().map(|g| g.duplicates.len()).sum::<usize>();
    let (mut releases, mut tracks) = (0, 0);
    if let Some(window) = &mut window {
        for Proven {
            name,
            winner,
            duplicates,
        } in &proven
        {
            let image = best_image(winner, duplicates);
            let moved = merge_rows(ctx, window.deploy, db, &winner.id, duplicates, image).context(
                format!(
                    "{failed}: failed merging artist cluster {name:?} ({})",
                    winner.id
                ),
            )?;
            releases += moved.0;
            tracks += moved.1;
        }
        check_integrity(ctx, window.deploy, db).context(format!(
            "{failed}: post-reconciliation integrity check failed"
        ))?;
        let left = library.artists(ctx, SAME_NAME).context(failed)?;
        let left = analyze(left).0.len();
        if left > 0 {
            fail!(
                "{failed}: reconciliation incomplete: {left} proved duplicate groups still remain"
            );
        }
        window.close(ctx, options.global);
    } else {
        for duplicate in proven.iter().flat_map(|g| &g.duplicates) {
            releases += duplicate.release_count;
            tracks += duplicate.track_count;
        }
    }

    let (clusters, duplicates) = (proven.len(), rows(&proven));
    let preserved: usize = ambiguous.iter().map(|g| g.artists.len()).sum();
    out!("YTMDL ARTIST RECONCILIATION REPORT\n==================================\n");
    let mode = if options.apply { APPLIED } else { PREVIEW };
    out!("Execution mode:       {mode}\nArtists scanned:      {scanned}\n");
    out!("Proved duplicate:     {clusters} clusters ({duplicates} duplicate rows)\n");
    out!(
        "Ambiguous clusters:   {} clusters ({preserved} rows preserved untouched)\n\n",
        ambiguous.len()
    );
    if let Some(window) = &window {
        out!("Reconciliation Results\n----------------------\n");
        out!("Merged clusters:      {clusters}\nDeleted duplicate rows: {duplicates}\n");
        out!("Reassigned releases:  {releases}\nReassigned tracks:    {tracks}\n");
        let (path, size) = (&window.backup.path, file_size(window.backup.size));
        out!("Preserved backup:     {path} ({size})\n");
        out!(
            "Post-integrity check: PASS (0 dangling references, 0 proved duplicates remaining)\n\n"
        );
        out!("RESULT:\nSUCCESS\n");
    } else {
        out!("Planned merges\n--------------\nMerged clusters:      {clusters}\n");
        out!("Duplicate rows:       {duplicates} to be deleted\n");
        out!("Releases:             {releases} to be repointed\n");
        out!("Tracks:               {tracks} to be repointed\n\nRESULT:\nPREVIEW COMPLETE\n");
        out!(
            "[DRY RUN] No modifications made. Pass --apply (with -y to auto-confirm) to execute reconciliation.\n"
        );
    }
    if options.verbose {
        print_details(&proven, &ambiguous);
    }
    Ok(0)
}

fn print_details(proven: &[Proven], ambiguous: &[Ambiguous]) {
    if !proven.is_empty() {
        out!("\nProved Duplicate Details:\n");
    }
    for (i, group) in proven.iter().enumerate() {
        let w = &group.winner;
        out!("  [{}] {:?} ({})\n", i + 1, w.name, w.provider);
        out!(
            "      Canonical Winner: {} (source: {}, sub: {}, items: {})\n",
            w.id,
            w.source_id,
            w.has_sub,
            w.items()
        );
        for d in &group.duplicates {
            out!(
                "      -> Duplicate:     {} (source: {}, items: {})\n",
                d.id,
                d.source_id,
                d.items()
            );
        }
    }
    if !ambiguous.is_empty() {
        out!("\nAmbiguous Cluster Details (preserved):\n");
    }
    for (i, group) in ambiguous.iter().enumerate() {
        out!(
            "  [{}] {:?}\n      Reason: {}\n",
            i + 1,
            group.name,
            group.reason
        );
        for a in &group.artists {
            out!(
                "      - {} (provider: {}, source: {}, items: {})\n",
                a.id,
                a.provider,
                a.source_id,
                a.items()
            );
        }
    }
}

// --- merge-artists -------------------------------------------------------------------------

/// Reads `<canonical> <duplicate>...`; `Err` is the message for the operator.
pub fn merge_ids(words: &[String]) -> std::result::Result<Vec<String>, String> {
    let [canonical, duplicates @ ..] = words else {
        return Err(String::new());
    };
    let mut ids = vec![canonical.trim().to_owned()];
    for id in duplicates.iter().map(|id| id.trim()) {
        if id == ids[0] && !id.is_empty() {
            return Err(format!("cannot merge canonical artist {id} into itself"));
        }
        if !id.is_empty() && !ids.iter().any(|known| known == id) {
            ids.push(id.to_owned());
        }
    }
    if ids.len() < 2 {
        return Err("at least one unique duplicate artist ID is required".into());
    }
    Ok(ids)
}

/// `ids` holds the canonical artist, then the duplicates.
pub fn merge(ctx: Ctx, options: &Options, ids: &[String]) -> Result<i32> {
    let installation = open(ctx, options, "merge")?;
    let db = &installation.db;
    let library = match &installation.deploy {
        Some(deploy) => Library::Container(deploy, db),
        None => Library::Direct(options.db_url),
    };
    let chosen = library
        .by_id(ctx, ids)
        .context("failed querying artists")
        .and_then(|mut found| {
            let mut artists = vec![];
            for (i, id) in ids.iter().enumerate() {
                let Some(at) = found.iter().position(|a| a.id == *id) else {
                    let role = if i == 0 { "canonical" } else { "duplicate" };
                    fail!("{role} artist {id} not found in database");
                };
                artists.push(found.swap_remove(at));
            }
            let canonical = artists.remove(0);
            refuse_distinct(&canonical, &artists)?;
            Ok((canonical, artists))
        });
    let (canonical, duplicates) = match chosen {
        Ok(chosen) => chosen,
        Err(e) => {
            err!("ytmdlctl merge-artists: {e}\n");
            return Ok(1);
        }
    };

    let title = "YTMDL ARTIST MANUAL MERGE REPORT\n================================\n";
    let Some(deploy) = installation.deploy.as_ref().filter(|_| options.apply) else {
        let show = |a: &Artist| {
            format!(
                "{} ({:?}, provider: {}, source: {}, items: {})",
                a.id,
                a.name,
                a.provider,
                a.source_id,
                a.items()
            )
        };
        let sum = |count: fn(&Artist) -> i64| duplicates.iter().map(count).sum::<i64>();
        out!("{title}Execution mode:       {PREVIEW}\n");
        out!("Canonical Artist:     {}\n", show(&canonical));
        out!("Duplicate Artists to merge ({}):\n", duplicates.len());
        for duplicate in &duplicates {
            out!("  - {}\n", show(duplicate));
        }
        out!("\nPlanned moves:\n");
        out!(
            "  Releases:           {} to be repointed\n",
            sum(|a| a.release_count)
        );
        out!(
            "  Tracks:             {} to be repointed\n\n",
            sum(|a| a.track_count)
        );
        out!(
            "RESULT:\nPREVIEW COMPLETE\n[DRY RUN] No modifications made. Pass --apply (with -y to auto-confirm) to execute merge.\n"
        );
        return Ok(0);
    };
    let warning = format!(
        "This will permanently merge {} duplicate artist entities into canonical artist {} ({:?}).",
        duplicates.len(),
        canonical.id,
        canonical.name
    );
    if declined(options, &warning, "Merge") {
        return Ok(0);
    }
    let mut window = open_window(ctx, &installation, deploy, options, ("merge", "merge"))?;
    let image = best_image(&canonical, &duplicates);
    let (releases, tracks) =
        merge_rows(ctx, deploy, db, &canonical.id, &duplicates, image).context("merge failed")?;
    check_integrity(ctx, deploy, db).context("post-merge integrity check failed")?;
    window.close(ctx, options.global);

    out!("{title}Execution mode:       {APPLIED}\n");
    out!(
        "Canonical Artist:     {} ({:?})\n",
        canonical.id,
        canonical.name
    );
    out!("Merged Duplicates:    {}\n", duplicates.len());
    out!("Reassigned Releases:  {releases}\nReassigned Tracks:    {tracks}\n");
    let (path, size) = (&window.backup.path, file_size(window.backup.size));
    out!("Preserved Backup:     {path} ({size})\n");
    out!("Post-integrity check: PASS (0 dangling references)\n\nRESULT:\nSUCCESS\n");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(id: &str, name: &str, provider: &str, source: &str) -> Artist {
        Artist {
            id: id.into(),
            name: name.into(),
            provider: provider.into(),
            source_id: source.into(),
            image_url: String::new(),
            created_at: DateTime::UNIX_EPOCH,
            release_count: 1,
            track_count: 2,
            has_sub: false,
        }
    }

    #[test]
    fn only_synthetic_rows_of_one_provider_are_proven_duplicates() {
        let (proven, ambiguous) = analyze(vec![
            artist("s", "Echo ", "deezer", "artist:echo"),
            artist("r", "ECHO", "deezer", "42"),
            artist("1", "John Williams", "deezer", "1"),
            artist("2", "John Williams", "deezer", "2"),
            artist("3", "John Williams", "deezer", "artist:john williams"),
            artist("x", "Same", "deezer", "9"),
            artist("y", "Same", "spotify", "artist:same"),
            artist("z", "Single", "deezer", "artist:single"),
        ]);
        assert_eq!(proven.len(), 1);
        assert_eq!(proven[0].winner.id, "r");
        assert_eq!(proven[0].duplicates[0].id, "s");
        assert_eq!(ambiguous.len(), 2);
        assert!(ambiguous[0].reason.contains("2 distinct IDs"));
        assert!(ambiguous[1].reason.contains("deezer, spotify"));
    }

    #[test]
    fn a_subscribed_row_stays_and_a_real_one_is_never_removed() {
        let mut subscribed = artist("s", "Echo", "deezer", "artist:echo");
        subscribed.has_sub = true;
        let real = artist("r", "Echo", "deezer", "42");
        assert!(analyze(vec![subscribed.clone(), real.clone()]).0.is_empty());
        let mut other = artist("t", "Echo", "deezer", "");
        other.image_url = " cover ".into();
        let (proven, _) = analyze(vec![real, other, subscribed]);
        assert_eq!(proven[0].winner.id, "s");
        assert_eq!(proven[0].duplicates.len(), 1);
        assert_eq!(
            best_image(&proven[0].winner, &proven[0].duplicates),
            "cover"
        );
    }

    #[test]
    fn distinct_real_ids_are_refused() {
        let synthetic = artist("c", "A", "deezer", "artist:a");
        let (one, two) = (
            artist("1", "A", "deezer", "1"),
            artist("2", "A", "deezer", "2"),
        );
        let elsewhere = artist("3", "A", "spotify", "3");
        assert!(refuse_distinct(&one, std::slice::from_ref(&two)).is_err());
        assert!(refuse_distinct(&synthetic, &[one.clone(), two]).is_err());
        assert!(refuse_distinct(&one, &[synthetic, elsewhere]).is_ok());
    }

    #[test]
    fn merge_arguments_are_checked() {
        let ids = |words: &str| {
            let words: Vec<_> = words.split(',').map(str::to_owned).collect();
            merge_ids(&words)
        };
        assert_eq!(ids("a, b,b,c").unwrap(), ["a", "b", "c"]);
        assert!(ids("a,a").unwrap_err().contains("into itself"));
        assert!(ids("a, ").is_err());
    }

    #[test]
    fn counts_are_read_from_the_notice_of_psql() {
        let notice = "BEGIN\nNOTICE:  MERGE_OK:3:14\nDO\nCOMMIT\n";
        assert_eq!(moved_counts(notice), Some((3, 14)));
        assert_eq!(moved_counts("DO\n"), None);
    }
}
