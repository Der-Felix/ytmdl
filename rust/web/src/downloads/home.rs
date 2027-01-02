//! The start page of the download area: search, what runs, what arrived.

use serde_json::Value;
use yew::prelude::*;

use super::{
    icons::icon,
    jobs::JobCard,
    live::{
        Patch, jobs_of, preview, replace_job, use_current_tracks, use_fetch, use_jobs, use_summary,
    },
    ui::{Cover, SearchField, empty, failure, rows},
    util::*,
};
use crate::api;

/// How many open jobs are listed; the rest live under Downloads.
const ACTIVE: usize = 5;

#[component(DownloadHome)]
pub fn download_home() -> Html {
    let running = use_jobs(format!("/jobs?view=active&limit={ACTIVE}"), None, true);
    let finished = use_jobs("/jobs?view=done&limit=4".into(), None, true);
    let summary = use_summary();
    let tracks = use_current_tracks();

    let jobs = running.body.as_ref().map(jobs_of).unwrap_or_default();
    let open = summary
        .data()
        .map(|sum| n(sum, "active_jobs") + n(sum, "queued_jobs"));
    // What the dispatcher takes next fills the list; running jobs are in there too.
    let next: Vec<&Value> = summary
        .data()
        .map_or(&[][..], |sum| preview(sum, "next"))
        .iter()
        .filter(|job| !jobs.iter().any(|running| running["id"] == job["job_id"]))
        .take(ACTIVE.saturating_sub(jobs.len()))
        .collect();
    let listed = jobs.len() + next.len();
    let more = open.unwrap_or(0) - listed as i64;
    let changed = running
        .patch()
        .reform(|job: Value| -> Patch { Box::new(move |body| replace_job(body, &job)) });

    html! {
        <>
            <header>
                <h1>{"Übersicht"}</h1>
                <p class="muted">{"Musik finden und Downloads im Blick behalten."}</p>
            </header>
            <section aria-label="Suche" class="dl-stack hero">
                <SearchField />
                <p class="muted">{"Name eines Künstlers oder eines Albums — oder ein Link von YouTube Music, YouTube oder Spotify."}</p>
            </section>

            <section aria-labelledby="active-downloads" class="dl-stack">
                <div class="dl-between">
                    <div>
                        <h2 id="active-downloads">{"Aktive Aufträge"}</h2>
                        if let Some(open) = open.filter(|open| *open > 0) {
                            <p class="muted">{plural(open, "offener Auftrag", "offene Aufträge")}</p>
                        }
                    </div>
                    <a href="/downloads" class="dl-btn small ghost">{"Alle Aufträge"}{icon("arrow-right")}</a>
                </div>
                if running.loading() { {rows("Aufträge werden geladen", 2)} }
                if let Some(error) = &running.error { {failure(error, running.reload())} }
                if running.body.is_some() && listed == 0 {
                    <p class="card dl-line muted"><span class="dl-tile">{icon("download")}</span>
                        {if open.unwrap_or(0) > 0 { "Die offenen Aufträge warten oder sind pausiert." } else { "Zurzeit läuft kein Download." }}</p>
                }
                {for jobs.iter().map(|job| html! {
                    <JobCard key={s(job, "id").to_owned()} job={job.clone()} track={tracks.of(job)} on_changed={changed.clone()} />
                })}
                if !next.is_empty() {
                    <div class="card">
                        <h3 class="muted dl-small">{"Als Nächstes"}</h3>
                        <ul class="dl-list">{for next.iter().map(|job| html! {
                            <li key={s(job, "job_id").to_owned()}><a href={format!("/downloads/{}", api::encode(s(job, "job_id")))}>
                                <Cover src={s(job, "cover_url").to_owned()} class="tiny" />
                                <span class="dl-grow">
                                    <span class="dl-cut">{or(s(job, "release"), "Unbekannter Auftrag").to_owned()}</span>
                                    <span class="dl-cut muted dl-small">{s(job, "artist").to_owned()}</span>
                                </span>
                                <span class="muted dl-small dl-figures">{format!("{} / {}", num(n(job, "open_tracks")), num(n(job, "total_tracks")))}</span>
                            </a></li>
                        })}</ul>
                    </div>
                }
                if more > 0 {
                    <p><a href="/downloads">{plural(more, "weiterer Auftrag", "weitere Aufträge")}</a></p>
                }
            </section>

            <div class="dl-two">
                <section class="card dl-stack">
                    <div>
                        <h2>{"Zuletzt geladen"}</h2>
                        <p class="muted">{"Die zuletzt abgeschlossenen Aufträge"}</p>
                    </div>
                    if finished.loading() { {rows("Aufträge werden geladen", 3)} }
                    if let Some(error) = &finished.error { {failure(error, finished.reload())} }
                    {match finished.body.as_ref().map(jobs_of) {
                        Some(jobs) if jobs.is_empty() => empty("check", "Noch nichts heruntergeladen", "Abgeschlossene Aufträge erscheinen hier.", html! {}),
                        Some(jobs) => html! { <ul class="dl-list">{for jobs.iter().map(recent)}</ul> },
                        None => html! {},
                    }}
                </section>
                <Library />
            </div>
            <Health />
        </>
    }
}

fn recent(job: &Value) -> Html {
    let when = relative(s(job, "finished_at"));
    html! {
        <li key={s(job, "id").to_owned()} class="dl-line">
            <span class="dl-tile">{icon("music")}</span>
            <span class="dl-grow">
                <b class="dl-cut">{or(s(job, "label"), "Unbenannter Auftrag").to_owned()}</b>
                <span class="dl-cut muted dl-small">
                    {format!("{} von {} Titel", num(n(job, "completed")), num(n(job, "total")))}
                    if !when.is_empty() { {" · "}{when} }
                </span>
            </span>
        </li>
    }
}

#[component(Library)]
fn library() -> Html {
    let stats = use_fetch("/library/stats".into());
    let latest = use_fetch("/library/releases?limit=5&sort=recent&order=desc".into());
    let none = Value::Null;
    let data = stats.data().unwrap_or(&none);
    let total = n(data, "total_tracks");
    let coverage = &data["lyrics_coverage"];
    let (synced, plain) = (
        n(coverage, "available_synced"),
        n(coverage, "available_plain"),
    );
    let share = |count: i64| count as f64 * 100.0 / total.max(1) as f64;
    // Drawn as SVG: the page's policy blocks inline styles.
    let bar = |tone: &'static str, label: &str, from: i64, count: i64| {
        html! {
            <rect class={tone} x={share(from).to_string()} width={share(count).to_string()} height="1">
                <title>{format!("{label}: {}", num(count))}</title>
            </rect>
        }
    };
    html! {
        <section class="card dl-stack">
            <div class="dl-between"><h2>{"Bibliothek"}</h2>
                <a href="/library" class="dl-btn small ghost">{"Öffnen"}{icon("arrow-right")}</a></div>
            if let Some(error) = &stats.error {
                {failure(error, stats.reload())}
            } else {
                <dl class="dl-figuregrid three">
                    {for [("Künstler", "total_artists"), ("Alben", "total_releases"), ("Titel", "total_tracks")].into_iter().map(|(label, key)| html! {
                        <div><dt class="muted">{label}</dt><dd>{if stats.loading() { "…".into() } else { num(n(data, key)) }}</dd></div>
                    })}
                </dl>
            }
            if total > 0 {
                <div>
                    <p class="dl-between dl-small muted"><span>{"Songtexte"}</span>
                        <span>{format!("{} / {} ({:.0} %)", num(synced + plain), num(total), share(synced + plain))}</span></p>
                    <svg class="dl-bar" viewBox="0 0 100 1" preserveAspectRatio="none" aria-hidden="true">
                        {bar("good", "Synchronisiert", 0, synced)}
                        {bar("info", "Text", synced, plain)}
                        {bar("", "Instrumental", synced + plain, n(coverage, "instrumental"))}
                    </svg>
                </div>
            }
            if let Some(error) = &latest.error { {failure(error, latest.reload())} }
            if let Some(releases) = latest.data().map(list).filter(|r| !r.is_empty()) {
                <div>
                    <h3 class="muted dl-small">{"Zuletzt hinzugefügt"}</h3>
                    <ul class="dl-latest">{for releases.iter().map(|release| {
                        let name = format!("{} · {}", s(release, "title"), s(release, "album_artist"));
                        html! {
                            <li key={s(release, "id").to_owned()}><a href={format!("/library/releases/{}", api::encode(s(release, "id")))}
                                title={name.clone()} aria-label={name}><Cover src={s(release, "cover_url").to_owned()} /></a></li>
                        }
                    })}</ul>
                </div>
            }
            if stats.body.is_some() && n(data, "total_artists") == 0 {
                <p class="muted">{"Die Bibliothek ist leer. "}<a href="/discover">{"Etwas suchen"}</a>{"."}</p>
            }
        </section>
    }
}

#[component(Health)]
fn health() -> Html {
    let health = use_fetch("/health".into());
    html! {
        <section class="card dl-stack">
            <div class="dl-between"><h2>{"Serverstatus"}</h2>
                <a href="/settings/server" class="dl-btn small ghost">{"Einstellungen"}{icon("arrow-right")}</a></div>
            if health.loading() { {rows("Serverstatus wird geladen", 1)} }
            if let Some(error) = &health.error { {failure(error, health.reload())} }
            if let Some(data) = health.data() {
                {match s(data, "status") {
                    "ok" => state("dl-good", "Alles betriebsbereit", data),
                    "degraded" => state("dl-warn", "Eingeschränkt betriebsbereit", data),
                    _ => state("dl-bad", "Nicht betriebsbereit", data),
                }}
            }
        </section>
    }
}

fn state(tone: &'static str, text: &'static str, data: &Value) -> Html {
    let checks = data["checks"].as_object().into_iter().flatten();
    html! {
        <>
            <p class="dl-line"><span class={tone}>{icon("activity")}</span><b>{text}</b>
                if !s(data, "version").is_empty() { <span class="muted">{"Version "}{s(data, "version").to_owned()}</span> }</p>
            <ul class="dl-outcome dl-small">{for checks.clone().map(|(name, check)| html! {
                <li><i class={classes!("dl-dot", if on(check, "ok") { "good" } else { "bad" })} /><span class="muted">{name.clone()}</span></li>
            })}</ul>
            {for checks.filter(|(_, check)| !on(check, "ok")).map(|(name, check)| html! {
                <p class="dl-warn dl-small">{format!("{name}: {}", or(s(check, "detail"), "nicht verfügbar"))}</p>
            })}
        </>
    }
}
