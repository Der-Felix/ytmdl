//! YouTube Music catalogue through the InnerTube API of its web player. The
//! parser looks for known renderers anywhere in a page instead of following
//! fixed paths, so a rearranged layout does not break it.
use super::{Release, Track, absent, body, endpoint, invalid, setting, title_kind, unavailable};
use crate::auth::{Result, internal};
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};
use tokio::{sync::Mutex, time::Instant};
use ytmdl_server::{apperr::Code, layout::album_artist};

pub(super) const NAME: &str = "ytmusic";
const VERSION: &str = "1.20240103.01.00";
/// The opaque value behind the web player's artist filter tab.
const ARTISTS: &str = "Eg-KAQwIABAAGAAgASgAMABqChAEEAUQAxAKEAk%3D";
const ARTIST_IDS: &[&str] = &["UC", "MPLA"];
const RELEASE_IDS: &[&str] = &["MPRE", "OLAK"];
const MAX_RELEASES: usize = 400;

pub(super) struct YtMusic {
    client: Client,
    base: String,
    interval: Duration,
    next: Mutex<Instant>,
}

/// Visits a subtree in document order with sorted object keys.
fn walk<'a>(v: &'a Value, name: &str, found: &mut impl FnMut(&'a Value) -> bool) -> bool {
    match v {
        Value::Object(map) => map
            .iter()
            .all(|(k, v)| (k != name || found(v)) && walk(v, name, found)),
        Value::Array(items) => items.iter().all(|v| walk(v, name, found)),
        _ => true,
    }
}
fn all<'a>(v: &'a Value, name: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    walk(v, name, &mut |v| {
        out.push(v);
        true
    });
    out
}
fn first<'a>(v: &'a Value, name: &str) -> &'a Value {
    let mut out = &Value::Null;
    walk(v, name, &mut |v| {
        out = v;
        false
    });
    out
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
/// Renders a text object, which is a list of runs or a simple string.
fn text(v: &Value) -> String {
    let simple = &v["simpleText"];
    if !simple.is_null() {
        return string(simple).trim().into();
    }
    if v["runs"].as_array().is_none_or(Vec::is_empty) {
        return string(v).trim().into();
    }
    let joined: String = items(&v["runs"]).map(|run| string(&run["text"])).collect();
    joined.trim().into()
}
fn column(item: &Value, n: usize) -> &Value {
    first(&item["flexColumns"][n], "text")
}
fn image(v: &Value) -> &str {
    let mut best = ("", 0);
    for thumb in all(v, "thumbnails").into_iter().flat_map(items) {
        let (url, width) = (
            string(&thumb["url"]),
            thumb["width"].as_i64().unwrap_or_default(),
        );
        if !url.is_empty() && (best.0.is_empty() || width > best.1) {
            best = (url, width)
        }
    }
    best.0
}
/// The item's own target wins. Its overflow menu also links to the artist.
fn browse_id(v: &Value) -> &str {
    [&v["navigationEndpoint"], &v["overlay"], v]
        .into_iter()
        .map(|part| string(&first(part, "browseEndpoint")["browseId"]))
        .find(|id| !id.is_empty())
        .unwrap_or_default()
}
fn video_id(v: &Value) -> &str {
    [
        &v["videoId"],
        &first(v, "playlistItemData")["videoId"],
        &first(v, "watchEndpoint")["videoId"],
        first(v, "videoId"),
    ]
    .into_iter()
    .map(string)
    .find(|id| !id.is_empty())
    .unwrap_or_default()
}
fn starts(id: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| id.starts_with(p))
}
/// Converts "3:45" or "1:02:03" into milliseconds.
fn duration(text: &str) -> Option<i64> {
    let parts: Vec<_> = text.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let total = parts.iter().try_fold(0i64, |sum, part| {
        sum.checked_mul(60)?
            .checked_add(part.trim().parse::<u32>().ok()?.into())
    })?;
    total.checked_mul(1000).filter(|ms| *ms > 0)
}
/// The first standalone four digit year in the text, or zero.
fn year(text: &str) -> i64 {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|s| s.len() == 4)
        .filter_map(|s| s.parse().ok())
        .find(|y| (1900..=2100).contains(y))
        .unwrap_or(0)
}
/// The English and German words for a release type in a subtitle.
fn declared(part: &str) -> Option<&'static str> {
    match part.trim().to_lowercase().as_str() {
        "album" => Some("album"),
        "single" => Some("single"),
        "ep" => Some("ep"),
        "compilation" | "compilations" | "sampler" => Some("compilation"),
        _ => None,
    }
}
fn kind(subtitle: &str, title: &str) -> &'static str {
    let named = subtitle.split('•').find_map(declared);
    if named == Some("compilation") {
        return "compilation";
    }
    let lower = title.to_lowercase();
    title_kind(title).or(named).unwrap_or(
        if lower.trim().ends_with(" ep") || lower.contains("(ep)") {
            "ep"
        } else {
            "album"
        },
    )
}
/// Artists named by runs that carry a channel id. Only those tell two artists
/// from one whose name contains an ampersand.
fn linked(v: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    items(&v["runs"])
        .map(|run| (string(&run["text"]).trim(), browse_id(run)))
        .filter(|(name, id)| {
            !matches!(*name, "" | "•" | "·" | "&" | "," | "and" | "-") && id.starts_with("UC")
        })
        .filter(|(name, _)| seen.insert(name.to_lowercase()))
        .map(|(name, _)| name.to_owned())
        .collect()
}
/// Falls back to the rendered text, which is split at bullets only.
fn artists(v: &Value, fallback: &str) -> Vec<String> {
    let mut names = linked(v);
    if names.is_empty() {
        names = text(v)
            .split('•')
            .map(str::trim)
            .filter(|s| !s.is_empty() && declared(s).is_none() && year(s) == 0)
            .map(str::to_owned)
            .collect();
    }
    if names.is_empty() && !fallback.trim().is_empty() {
        names.push(fallback.trim().into())
    }
    names
}

fn artist(id: &str, name: &str, cover: &str) -> Value {
    let mut out = json!({"id":id,"name":name,"provider":NAME,"source_id":id,
        "source_url":format!("https://music.youtube.com/channel/{id}")});
    if !cover.is_empty() {
        out["image_url"] = json!(cover)
    }
    out
}
fn header<'a>(page: &'a Value, names: &[&str]) -> Option<(&'a Value, String)> {
    names
        .iter()
        .map(|name| first(page, name))
        .map(|v| (v, text(&v["title"])))
        .find(|(_, title)| !title.is_empty())
}
fn artist_header(page: &Value, id: &str) -> Option<Value> {
    let (v, name) = header(
        page,
        &[
            "musicImmersiveHeaderRenderer",
            "musicVisualHeaderRenderer",
            "musicDetailHeaderRenderer",
            "musicResponsiveHeaderRenderer",
            "musicHeaderRenderer",
        ],
    )?;
    Some(artist(id, &name, image(v)))
}
fn release(id: &str, title: String, subtitle: &str, names: Vec<String>, cover: &str) -> Release {
    Release {
        id: id.into(),
        album_artist: album_artist(names.first().map_or("", String::as_str), &names),
        artists: (!names.is_empty()).then_some(names),
        artist_ids: Vec::new(),
        release_type: kind(subtitle, &title),
        title,
        compilation: false,
        year: year(subtitle),
        track_count: 0,
        cover_url: cover.into(),
        provider: NAME,
        source_id: id.into(),
        source_url: format!("https://music.youtube.com/browse/{id}"),
        release_date: String::new(),
    }
}
/// Carousel entries first, then the list entries of the "show all" pages.
fn releases(page: &Value, owner: &str) -> Vec<Release> {
    let cards = all(page, "musicTwoRowItemRenderer")
        .into_iter()
        .map(|v| (v, &v["title"], &v["subtitle"]));
    let rows = all(page, "musicResponsiveListItemRenderer")
        .into_iter()
        .map(|v| (v, column(v, 0), column(v, 1)));
    cards
        .chain(rows)
        .map(|(v, title, subtitle)| (v, browse_id(v), text(title), subtitle))
        .filter(|(_, id, title, _)| starts(id, RELEASE_IDS) && !title.is_empty())
        .map(|(v, id, title, subtitle)| {
            release(
                id,
                title,
                &text(subtitle),
                artists(subtitle, owner),
                image(v),
            )
        })
        .collect()
}
fn release_header(page: &Value, id: &str) -> Option<Release> {
    let (v, title) = header(
        page,
        &[
            "musicDetailHeaderRenderer",
            "musicResponsiveHeaderRenderer",
            "musicImmersiveHeaderRenderer",
            "musicHeaderRenderer",
        ],
    )?;
    let strapline = &v["straplineTextOne"];
    let mut names = linked(strapline);
    for source in [&v["subtitle"], strapline] {
        if names.is_empty() {
            names = artists(source, "")
        }
    }
    // Only the release's own picture, never the artist's next to the strapline.
    let cover = [&v["thumbnail"], &v["thumbnailRenderer"]]
        .into_iter()
        .map(image)
        .find(|url| !url.is_empty())
        .unwrap_or_default();
    let mut out = release(id, title, &text(&v["subtitle"]), names, cover);
    out.track_count = [&v["secondSubtitle"], &v["subtitle"]]
        .into_iter()
        .find_map(|v| text(v).split('•').find_map(song_count))
        .unwrap_or(0);
    Some(out)
}
/// Reads "12 songs" and its variants.
fn song_count(part: &str) -> Option<i64> {
    let mut words = part.split_whitespace();
    let (count, unit) = (words.next()?, words.next()?.to_lowercase());
    starts(&unit, &["song", "track", "titel", "lied"])
        .then(|| count.parse().ok().filter(|n| *n > 0))?
}
fn tracks(page: &Value, release: &Release) -> Vec<Track> {
    let mut seen = HashSet::new();
    let mut out: Vec<Track> = Vec::new();
    for item in all(page, "musicResponsiveListItemRenderer") {
        let (id, title) = (video_id(item), text(column(item, 0)));
        if id.is_empty() || title.is_empty() || !seen.insert(id) {
            continue;
        }
        let names = artists(column(item, 1), "");
        let fixed = items(&item["fixedColumns"]).map(|c| text(first(c, "text")));
        let flexible = items(&item["flexColumns"])
            .flat_map(|c| items(&first(c, "text")["runs"]))
            .map(|run| string(&run["text"]).to_owned());
        out.push(Track {
            id: id.into(),
            title,
            artists: if names.is_empty() {
                release.artists.clone()
            } else {
                Some(names)
            },
            track_number: text(&item["index"])
                .parse()
                .ok()
                .filter(|n| *n > 0)
                .unwrap_or(out.len() as i64 + 1),
            track_total: release.track_count,
            duration_ms: fixed
                .chain(flexible)
                .find_map(|s| duration(&s))
                .unwrap_or(0),
            source_url: format!("https://music.youtube.com/watch?v={id}"),
            ..Default::default()
        });
        if out.len() == 300 {
            break;
        }
    }
    if release.track_count == 0 {
        let total = out.len() as i64;
        out.iter_mut().for_each(|t| t.track_total = total);
    }
    out
}

fn key<'a>(id: &'a str, prefixes: &[&str]) -> Result<&'a str> {
    if id.len() > 128
        || !starts(id, prefixes)
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(invalid("Ungültige YouTube-Music-Kennung."));
    }
    Ok(id)
}

impl YtMusic {
    pub(super) fn load(client: Client) -> Result<Self> {
        let rate = setting(&[
            "MUSICDL_YTMUSIC_REQUESTS_PER_SECOND",
            "YTDM_YTMUSIC_REQUESTS_PER_SECOND",
        ])
        .map_or(Ok(0.), |v| v.parse::<f64>().map_err(|_| internal()))?;
        // Zero keeps the default of one request per second.
        let interval = Duration::try_from_secs_f64(if rate == 0. { 1. } else { 1. / rate })
            .ok()
            .filter(|d| *d <= Duration::from_secs(3600))
            .ok_or_else(internal)?;
        Ok(Self {
            client,
            base: endpoint(
                setting(&["YTDM_YTMUSIC_BASE_URL"]),
                "https://music.youtube.com",
            )?,
            interval,
            next: Mutex::new(Instant::now()),
        })
    }
    async fn call(&self, action: &str, mut payload: Value, missing: Code) -> Result<Value> {
        payload["context"] = json!({"client":{"clientName":"WEB_REMIX","clientVersion":VERSION,
            "hl":"en","gl":"US"}});
        // Held until the reply is read: one paced request at a time.
        let mut next = self.next.lock().await;
        tokio::time::sleep_until(*next).await;
        *next = Instant::now() + self.interval;
        let response = self
            .client
            .post(format!(
                "{}/youtubei/v1/{action}?prettyPrint=false",
                self.base
            ))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            )
            .header("X-Goog-Api-Format-Version", "1")
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", VERSION)
            .header(header::ORIGIN, "https://music.youtube.com")
            .header(header::REFERER, "https://music.youtube.com/")
            .body(payload.to_string())
            .send()
            .await;
        // An unknown id is answered as a bad request.
        if matches!(&response, Ok(r) if r.status() == StatusCode::BAD_REQUEST) {
            return Err(absent(missing));
        }
        body(response, 32 << 20, missing).await
    }
    async fn browse(&self, id: &str, missing: Code) -> Result<Value> {
        self.call("browse", json!({"browseId":id}), missing).await
    }
    async fn find(&self, q: &str) -> Result<Value> {
        let payload = json!({"query":q,"params":ARTISTS});
        self.call("search", payload, Code::ProviderNotFound).await
    }
    pub(super) async fn available(&self) -> Result<()> {
        self.find("test").await.map(drop)
    }
    pub(super) async fn search(&self, q: &str) -> Result<Vec<Value>> {
        let page = self.find(q).await?;
        let mut seen = HashSet::new();
        Ok(all(&page, "musicResponsiveListItemRenderer")
            .into_iter()
            .map(|v| (v, browse_id(v), text(column(v, 0))))
            .filter(|(_, id, name)| id.starts_with("UC") && !name.is_empty() && seen.insert(*id))
            .take(20)
            .map(|(v, id, name)| artist(id, &name, image(v)))
            .collect())
    }
    pub(super) async fn artist(&self, id: &str) -> Result<Value> {
        let page = self
            .browse(key(id, ARTIST_IDS)?, Code::ArtistNotFound)
            .await?;
        artist_header(&page, id).ok_or_else(|| absent(Code::ArtistNotFound))
    }
    /// The artist page only previews each shelf, so every "show all" link is followed.
    pub(super) async fn discography(&self, id: &str) -> Result<Vec<Release>> {
        let page = self
            .browse(key(id, ARTIST_IDS)?, Code::ArtistNotFound)
            .await?;
        let owner = artist_header(&page, id).unwrap_or_default();
        let owner = string(&owner["name"]);
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut collect = |page: &Value| {
            for item in releases(page, owner) {
                if out.len() < MAX_RELEASES && seen.insert(item.id.clone()) {
                    out.push(item)
                }
            }
            out.len() < MAX_RELEASES
        };
        let mut more = collect(&page);
        let mut visited = HashSet::new();
        for shelf in all(&page, "musicCarouselShelfBasicHeaderRenderer") {
            let link = first(shelf, "browseEndpoint");
            let target = (string(&link["browseId"]), string(&link["params"]));
            if !more || target.0.is_empty() || target.1.is_empty() || !visited.insert(target) {
                continue;
            }
            let payload = json!({"browseId":target.0,"params":target.1});
            // One unavailable shelf must not fail the whole discography.
            if let Ok(page) = self.call("browse", payload, Code::ArtistNotFound).await {
                more = collect(&page)
            }
        }
        Ok(out)
    }
    pub(super) async fn release(&self, id: &str) -> Result<(Release, Vec<Track>)> {
        let page = self
            .browse(key(id, RELEASE_IDS)?, Code::ReleaseNotFound)
            .await?;
        let release = release_header(&page, id).ok_or_else(|| absent(Code::ReleaseNotFound))?;
        let tracks = tracks(&page, &release);
        // A release page without tracks means that the page layout is unknown.
        if tracks.is_empty() {
            return Err(unavailable());
        }
        Ok((release, tracks))
    }
    /// Plain lyrics of a video with the credit of their source. Timed ones need a login.
    pub(super) async fn lyrics(&self, id: &str) -> Result<Option<String>> {
        let known = |page: Result<Value>| match page {
            Err(e) if e.code == Code::ProviderNotFound => Ok(Value::Null),
            page => page,
        };
        // Ids of other platforms are no videos.
        if id.len() != 11 || key(id, &[""]).is_err() {
            return Ok(None);
        }
        let payload = json!({"videoId":id});
        let watch = known(self.call("next", payload, Code::ProviderNotFound).await)?;
        let Some(target) = lyrics_id(&watch) else {
            return Ok(None);
        };
        let page = known(self.browse(target, Code::ProviderNotFound).await)?;
        let shelf = first(&page, "musicDescriptionShelfRenderer");
        let (body, source) = (text(&shelf["description"]), text(&shelf["footer"]));
        Ok(match (body.is_empty(), source.is_empty()) {
            (true, _) => None,
            (_, true) => Some(body),
            _ => Some(format!("{body}\n\n{source}")),
        })
    }
}
/// The lyrics tab of a watch page.
fn lyrics_id(watch: &Value) -> Option<&str> {
    all(watch, "tabRenderer")
        .into_iter()
        .map(|tab| &tab["endpoint"]["browseEndpoint"])
        .filter(|link| {
            link["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"]
                == "MUSIC_PAGE_TYPE_TRACK_LYRICS"
        })
        .map(|link| string(&link["browseId"]))
        .find(|id| id.starts_with("MPLY"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_facts() {
        assert_eq!(duration("1:02:03"), Some(3_723_000));
        for bad in ["", "45", "1:-2", "0:00", "1:2:3:4"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
        assert_eq!(year("Album • 12345 • 1999"), 1999);
        assert_eq!(year("20011"), 0);
        assert_eq!(song_count(" 12 Songs "), Some(12));
        assert_eq!(song_count("45 minutes"), None);
        assert_eq!(kind("Single • 2001", "Example (Remixes)"), "remix");
        assert_eq!(kind("2001", "Example EP"), "ep");
    }
    #[test]
    fn own_link_wins_over_the_menu() {
        let link = |id: &str| json!({"browseEndpoint":{"browseId":id}});
        let item = json!({"menu":link("UCartist"),"navigationEndpoint":link("MPREalbum")});
        assert_eq!(browse_id(&item), "MPREalbum");
        assert_eq!(browse_id(&json!({"menu":link("UCartist")})), "UCartist");
    }
    #[test]
    fn an_ampersand_only_separates_linked_artists() {
        let run = |name: &str| json!({"text":name,"navigationEndpoint":{"browseEndpoint":{"browseId":"UC1"}}});
        let joined = json!({"runs":[{"text":"Album • Simon & Example • 2001"}]});
        assert_eq!(artists(&joined, ""), ["Simon & Example"]);
        let linked = json!({"runs":[run("One"),{"text":" & "},run("Two")]});
        assert_eq!(artists(&linked, ""), ["One", "Two"]);
    }
}
