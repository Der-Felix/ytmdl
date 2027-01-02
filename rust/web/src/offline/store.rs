//! Same IndexedDB layout as frontend/src/lib/offline-store.ts, so existing copies stay usable.
use crate::api::encode;
use gloo_net::http::{Request, Response};
use js_sys::{Array, Date, Function, Object, Promise, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortSignal, Blob, BlobPropertyBag, IdbDatabase, IdbObjectStoreParameters, IdbOpenDbRequest,
    IdbRequest, IdbTransaction, IdbTransactionMode, RequestCache, RequestCredentials, Url,
};

const MIB: f64 = 1024.0 * 1024.0;
const MAX_AUDIO: f64 = 64.0 * MIB;
const MAX_PLAYLIST: f64 = 512.0 * MIB;
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const ABORTED: &str = "Speichern abgebrochen. Die vorherige Offline-Kopie bleibt erhalten.";
const INCOMPLETE: &str = "Die Datei konnte nicht vollständig geladen werden.";
const TOO_LARGE: &str = "Eine Datei überschreitet das Offline-Größenlimit.";
const UNREADABLE: &str = "Lokale Musik konnte nicht gelesen werden.";
const UNWRITABLE: &str = "Lokaler Musikspeicher konnte nicht geschrieben werden. Prüfe den freien Speicher und verwende ein normales Browserfenster mit erlaubten Websitedaten.";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub key: String,
    pub owner: String,
    pub owner_name: String,
    pub id: String,
    pub name: String,
    pub saved_at: String,
    pub bytes: f64,
    pub tracks: Vec<Value>,
}

/// An object URL that is revoked when its last user is gone.
pub struct BlobUrl(pub String);
impl BlobUrl {
    fn new(blob: &Blob) -> Result<Self, String> {
        Url::create_object_url_with_blob(blob)
            .map(Self)
            .map_err(|_| UNREADABLE.into())
    }
}
impl Drop for BlobUrl {
    fn drop(&mut self) {
        let _ = Url::revoke_object_url(&self.0);
    }
}

#[wasm_bindgen]
extern "C" {
    // getRandomValues also works on HTTP IP origins; randomUUID does not.
    #[wasm_bindgen(js_namespace = crypto, js_name = getRandomValues)]
    fn random_values(bytes: &Uint8Array);
    #[wasm_bindgen(js_namespace = AbortSignal, js_name = timeout)]
    fn timeout_signal(ms: u32) -> AbortSignal;
    #[wasm_bindgen(js_namespace = AbortSignal, js_name = any)]
    fn any_signal(signals: &Array) -> AbortSignal;
    type Reader;
    #[wasm_bindgen(method, catch)]
    async fn read(this: &Reader) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method)]
    fn cancel(this: &Reader) -> Promise;
}

struct Db(IdbDatabase);
impl Drop for Db {
    // Closing waits for running transactions and never blocks another tab's upgrade.
    fn drop(&mut self) {
        self.0.close();
    }
}
impl Db {
    async fn open() -> Result<Self, String> {
        let factory = web_sys::window()
            .and_then(|w| w.indexed_db().ok().flatten())
            .ok_or("Dieser Browser unterstützt den lokalen Musikspeicher nicht.")?;
        let failed = "Lokaler Musikspeicher konnte nicht geöffnet werden.";
        let request = factory
            .open_with_u32("ytmdl.offline.v1", 1)
            .map_err(|_| failed)?;
        // Do not keep the request alive through its own upgrade callback.
        let upgrade = Closure::<dyn FnMut(web_sys::Event)>::new(|event: web_sys::Event| {
            let Some(target) = event
                .target()
                .and_then(|t| t.dyn_into::<IdbOpenDbRequest>().ok())
            else {
                return;
            };
            if let Ok(db) = target.result() {
                let db: IdbDatabase = db.unchecked_into();
                let options = IdbObjectStoreParameters::new();
                options.set_key_path(&"key".into());
                for name in ["playlists", "audio"] {
                    let _ = db.create_object_store_with_optional_parameters(name, &options);
                }
            }
        })
        // JavaScript keeps it: a blocked upgrade can still run after we gave up waiting.
        .into_js_value();
        request.set_onupgradeneeded(Some(upgrade.unchecked_ref()));
        let opened = Promise::new(&mut |resolve: Function, reject: Function| {
            request.set_onsuccess(Some(&resolve));
            request.set_onerror(Some(&reject));
            request.set_onblocked(Some(&reject));
        });
        JsFuture::from(opened).await.map_err(|event| {
            if event
                .dyn_ref::<web_sys::Event>()
                .is_some_and(|e| e.type_() == "blocked")
            {
                "Bitte andere YTMDL-Tabs schließen und erneut versuchen."
            } else {
                failed
            }
        })?;
        opened_db(&request)
    }
    fn read(&self, store: &str) -> Result<IdbTransaction, String> {
        self.0
            .transaction_with_str(store)
            .map_err(|_| UNREADABLE.into())
    }
    fn write(&self) -> Result<(IdbTransaction, JsFuture), String> {
        let stores = Array::of2(&"audio".into(), &"playlists".into());
        let tx = self
            .0
            .transaction_with_str_sequence_and_mode(&stores, IdbTransactionMode::Readwrite)
            .map_err(|_| UNWRITABLE)?;
        // Listen right away: the transaction may finish before anyone awaits it.
        let done = JsFuture::from(Promise::new(&mut |resolve: Function, reject: Function| {
            tx.set_oncomplete(Some(&resolve));
            tx.set_onabort(Some(&reject));
        }));
        Ok((tx, done))
    }
}
fn opened_db(request: &IdbOpenDbRequest) -> Result<Db, String> {
    let db = request.result().map_err(|_| UNREADABLE)?;
    Ok(Db(db.unchecked_into()))
}
async fn committed(tx: &IdbTransaction, done: JsFuture) -> Result<(), String> {
    done.await.map(|_| ()).map_err(|_| {
        match tx.error() {
            Some(e) if e.name() == "QuotaExceededError" => {
                "Der Browser hat zu wenig freien Speicher. Vorhandene Offline-Kopien bleiben erhalten."
            }
            Some(_) => UNWRITABLE,
            None => "Lokaler Speichervorgang wurde abgebrochen.",
        }
        .into()
    })
}
async fn result(request: Result<IdbRequest, JsValue>) -> Result<JsValue, String> {
    let request = request.map_err(|_| UNREADABLE)?;
    let ready = Promise::new(&mut |resolve: Function, reject: Function| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    JsFuture::from(ready).await.map_err(|_| UNREADABLE)?;
    request.result().map_err(|_| UNREADABLE.into())
}
fn store(tx: &IdbTransaction, name: &str) -> Result<web_sys::IdbObjectStore, String> {
    tx.object_store(name).map_err(|_| UNREADABLE.into())
}
fn decode<T: serde::de::DeserializeOwned>(value: JsValue) -> Result<T, String> {
    serde_wasm_bindgen::from_value(value).map_err(|_| UNREADABLE.into())
}
pub fn blob_key(track: &Value) -> Option<&str> {
    track["offline_blob_key"].as_str().filter(|k| !k.is_empty())
}

/// All copies of `owner`, newest first; without an owner those of everyone in this browser.
pub async fn list(owner: Option<&str>) -> Result<Vec<Playlist>, String> {
    let db = Db::open().await?;
    let tx = db.read("playlists")?;
    let mut all: Vec<Playlist> = decode(result(store(&tx, "playlists")?.get_all()).await?)?;
    all.retain(|p| owner.is_none_or(|owner| p.owner == owner));
    all.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));
    Ok(all)
}

pub async fn remove(key: &str) -> Result<(), String> {
    let db = Db::open().await?;
    let (tx, done) = db.write()?;
    let playlists = store(&tx, "playlists")?;
    let previous: Option<Playlist> = decode(result(playlists.get(&key.into())).await?)?;
    delete_audio(
        &tx,
        previous.iter().flat_map(|p| &p.tracks).filter_map(blob_key),
    )?;
    playlists.delete(&key.into()).map_err(|_| UNWRITABLE)?;
    committed(&tx, done).await
}
fn delete_audio<'a>(
    tx: &IdbTransaction,
    keys: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let audio = store(tx, "audio")?;
    for key in keys {
        audio.delete(&key.into()).map_err(|_| UNWRITABLE)?;
    }
    Ok(())
}

async fn blob(key: &str, field: &str) -> Result<Option<Blob>, String> {
    let db = Db::open().await?;
    let tx = db.read("audio")?;
    let record = result(store(&tx, "audio")?.get(&key.into())).await?;
    Ok(Reflect::get(&record, &field.into())
        .ok()
        .and_then(|value| value.dyn_into().ok()))
}
pub async fn audio_url(key: &str) -> Result<BlobUrl, String> {
    let audio = blob(key, "audio").await?.ok_or(
        "Diese Offline-Kopie ist nicht mehr vorhanden. Bitte die Playlist erneut speichern.",
    )?;
    BlobUrl::new(&audio)
}
pub async fn cover_url(key: &str) -> Result<Option<BlobUrl>, String> {
    blob(key, "cover")
        .await?
        .as_ref()
        .map(BlobUrl::new)
        .transpose()
}

/// Stores the playlist document of the detail API for the signed-in user.
pub async fn save(user: &Value, detail: &Value) -> Result<(), String> {
    save_with(user, detail, None, |_, _| {}).await
}

/// `save` with cancellation and a `(done, total)` report after every track.
pub async fn save_with(
    user: &Value,
    detail: &Value,
    signal: Option<&AbortSignal>,
    progress: impl Fn(usize, usize),
) -> Result<(), String> {
    let text = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(String::from);
    let owner =
        text(&user["id"]).ok_or("Bitte erneut anmelden, bevor du die Playlist speicherst.")?;
    let id = text(&detail["id"]).ok_or("Playlist konnte nicht gelesen werden.")?;
    let tracks = detail["tracks"].as_array().map_or(&[][..], Vec::as_slice);
    if tracks.is_empty() || tracks.len() > 200 {
        return Err("Offline-Kopien unterstützen 1–200 Titel pro Playlist.".into());
    }
    let limit = timeout_signal(60 * 60 * 1000);
    let signal = match signal {
        Some(signal) => any_signal(&Array::of2(signal, &limit)),
        None => limit,
    };
    prune().await?;
    let bytes = Uint8Array::new_with_length(16);
    random_values(&bytes);
    let batch: String = bytes.to_vec().iter().map(|b| format!("{b:02x}")).collect();
    let playlist = Playlist {
        key: serde_json::to_string(&[&owner, &id]).map_err(|_| UNWRITABLE)?,
        owner,
        owner_name: text(&user["username"]).unwrap_or_default(),
        id,
        name: text(&detail["name"]).unwrap_or_default(),
        ..Default::default()
    };
    let mut keys = Vec::new();
    let saved = store_copy(playlist, tracks, &batch, &signal, &mut keys, progress).await;
    if saved.is_err() {
        // Keeps the original error and the original copy; prune() retries leftovers.
        let _ = discard_staging(&keys).await;
    }
    saved
}
async fn discard_staging(keys: &[String]) -> Result<(), String> {
    let db = Db::open().await?;
    let (tx, done) = db.write()?;
    delete_audio(&tx, keys.iter().map(String::as_str))?;
    committed(&tx, done).await
}
async fn store_copy(
    mut playlist: Playlist,
    tracks: &[Value],
    batch: &str,
    signal: &AbortSignal,
    keys: &mut Vec<String>,
    progress: impl Fn(usize, usize),
) -> Result<(), String> {
    for (i, track) in tracks.iter().enumerate() {
        let id = track["id"].as_str().unwrap_or_default();
        let response = fetch(
            &format!("/api/v1/library/tracks/{}/stream", encode(id)),
            None,
            signal,
        )
        .await?;
        let mime = mime(&response);
        if response.ok()
            && !mime.starts_with("audio/")
            && !matches!(&*mime, "application/ogg" | "application/octet-stream")
        {
            cancel_body(&response);
            return Err("Der Server hat keine Audiodatei geliefert.".into());
        }
        let limit = MAX_AUDIO.min(MAX_PLAYLIST - playlist.bytes);
        let audio = bounded_blob(&response, limit, signal).await?;
        playlist.bytes += audio.size();
        if free_space()
            .await
            .is_some_and(|free| free < audio.size() + MIB)
        {
            return Err("Der Browser hat nicht genügend freien Speicher. Vorhandene Offline-Kopien bleiben erhalten.".into());
        }
        let cover = cover(track, signal).await;
        if signal.aborted() {
            return Err(ABORTED.into());
        }
        playlist.bytes += cover.as_ref().map_or(0.0, |c| c.size());
        if playlist.bytes > MAX_PLAYLIST {
            return Err(
                "Diese Playlist überschreitet 512 MiB. Bitte eine kleinere Auswahl speichern."
                    .into(),
            );
        }
        let key = format!("{batch}:{i}");
        let record = Object::new();
        for (name, value) in [
            ("key", JsValue::from(&key)),
            ("owner", JsValue::from(&playlist.owner)),
            ("batch", JsValue::from(batch)),
            ("created_at", JsValue::from(Date::now())),
            ("audio", JsValue::from(audio)),
            ("cover", JsValue::from(cover)),
        ] {
            Reflect::set(&record, &name.into(), &value).map_err(|_| UNWRITABLE)?;
        }
        keys.push(key.clone());
        let db = Db::open().await?;
        let (tx, done) = db.write()?;
        store(&tx, "audio")?.put(&record).map_err(|_| UNWRITABLE)?;
        committed(&tx, done).await?;
        playlist.tracks.push(metadata(track, &key));
        progress(i + 1, tracks.len());
    }
    playlist.saved_at = Date::new_0().to_iso_string().into();
    publish(&playlist, keys, signal).await
}
/// Display metadata only: no private paths or provider URLs.
fn metadata(track: &Value, key: &str) -> Value {
    let mut track = track.clone();
    if let Some(fields) = track.as_object_mut() {
        fields.remove("file_path");
        fields.insert("source_url".into(), "".into());
        fields.insert("cover_url".into(), "".into());
        fields.insert("offline_blob_key".into(), key.into());
    }
    track
}
/// Replaces the previous copy in one transaction, so it survives every failure before this.
async fn publish(playlist: &Playlist, keys: &[String], signal: &AbortSignal) -> Result<(), String> {
    // Plain objects as the web app writes them, not JavaScript Maps.
    let value = playlist
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|_| UNWRITABLE)?;
    let db = Db::open().await?;
    let (tx, done) = db.write()?;
    let (playlists, audio) = (store(&tx, "playlists")?, store(&tx, "audio")?);
    let previous: Option<Playlist> =
        decode(result(playlists.get(&playlist.key.as_str().into())).await?)?;
    for key in keys {
        if result(audio.get_key(&key.into())).await?.is_undefined() {
            return Err(
                "Eine vorbereitete Datei fehlt. Die bisherige Offline-Kopie bleibt erhalten."
                    .into(),
            );
        }
    }
    if signal.aborted() {
        return Err(ABORTED.into());
    }
    playlists.put(&value).map_err(|_| UNWRITABLE)?;
    let stale = previous.iter().flat_map(|p| &p.tracks).filter_map(blob_key);
    if let Err(e) = delete_audio(&tx, stale) {
        let _ = tx.abort();
        return Err(e);
    }
    committed(&tx, done).await
}

/// Reclaims only unreferenced staging older than a day; finished copies stay until removed.
async fn prune() -> Result<(), String> {
    let db = Db::open().await?;
    let (tx, done) = db.write()?;
    let playlists: Vec<Playlist> = decode(result(store(&tx, "playlists")?.get_all()).await?)?;
    let referenced: HashSet<&str> = playlists
        .iter()
        .flat_map(|p| &p.tracks)
        .filter_map(blob_key)
        .collect();
    let audio = store(&tx, "audio")?;
    let keys: Vec<String> = decode(result(audio.get_all_keys()).await?)?;
    for key in keys.iter().filter(|key| !referenced.contains(key.as_str())) {
        let record = result(audio.get(&key.into())).await?;
        let created = Reflect::get(&record, &"created_at".into())
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or_default();
        if created > 0.0 && created < Date::now() - DAY_MS {
            audio.delete(&key.into()).map_err(|_| UNWRITABLE)?;
        }
    }
    committed(&tx, done).await
}

async fn fetch(url: &str, version: Option<&str>, signal: &AbortSignal) -> Result<Response, String> {
    Request::get(url)
        .query(version.map(|v| ("v", v)))
        .credentials(RequestCredentials::SameOrigin)
        .cache(RequestCache::NoStore)
        .abort_signal(Some(signal))
        .send()
        .await
        .map_err(|_| stopped(signal, "Server nicht erreichbar."))
}
fn stopped(signal: &AbortSignal, otherwise: &str) -> String {
    if signal.aborted() { ABORTED } else { otherwise }.into()
}
fn mime(response: &Response) -> String {
    let header = response.headers().get("content-type").unwrap_or_default();
    header.split(';').next().unwrap_or_default().trim().into()
}
fn cancel_body(response: &Response) {
    if let Some(body) = response.body() {
        settle(body.cancel());
    }
}
/// Lets a promise finish without an unhandled rejection.
fn settle(promise: Promise) {
    spawn_local(async move {
        let _ = JsFuture::from(promise).await;
    });
}
/// A missing or oversized cover never fails the copy.
async fn cover(track: &Value, signal: &AbortSignal) -> Option<Blob> {
    let text = |name: &str| track[name].as_str().filter(|s| !s.is_empty());
    let response = match text("release_id") {
        Some(release) => {
            let path = format!("/api/v1/library/releases/{}/cover/800", encode(release));
            fetch(&path, text("cover_hash"), signal).await
        }
        None => {
            let id = encode(text("id").unwrap_or_default());
            fetch(
                &format!("/api/v1/library/tracks/{id}/artwork"),
                None,
                signal,
            )
            .await
        }
    }
    .ok()?;
    if !response.ok() || !mime(&response).starts_with("image/") {
        cancel_body(&response);
        return None;
    }
    bounded_blob(&response, 2.0 * MIB, signal).await.ok()
}
async fn bounded_blob(
    response: &Response,
    limit: f64,
    signal: &AbortSignal,
) -> Result<Blob, String> {
    if !response.ok() {
        cancel_body(response);
        return Err(if response.status() == 401 {
            "Bitte erneut anmelden, bevor du die Playlist speicherst."
        } else {
            "Eine Audiodatei ist nicht verfügbar. Die bisherige Offline-Kopie bleibt erhalten."
        }
        .into());
    }
    let length = response.headers().get("content-length");
    if length
        .and_then(|l| l.parse::<f64>().ok())
        .is_some_and(|l| l > limit)
    {
        cancel_body(response);
        return Err(TOO_LARGE.into());
    }
    let reader: Reader = response
        .body()
        .ok_or(INCOMPLETE)?
        .get_reader()
        .unchecked_into();
    let parts = read_parts(&reader, limit)
        .await
        .map_err(|e| stopped(signal, &e));
    settle(reader.cancel());
    let options = BlobPropertyBag::new();
    let mime = mime(response);
    options.set_type(if mime.is_empty() {
        "application/octet-stream"
    } else {
        &mime
    });
    Blob::new_with_u8_array_sequence_and_options(&parts?.into(), &options)
        .map_err(|_| INCOMPLETE.into())
}
async fn read_parts(reader: &Reader, limit: f64) -> Result<Array, String> {
    let parts = Array::new();
    let mut size = 0.0;
    loop {
        let next = reader.read().await.map_err(|_| INCOMPLETE)?;
        let field = |name: &str| Reflect::get(&next, &name.into()).map_err(|_| INCOMPLETE);
        if field("done")?.is_truthy() {
            break;
        }
        let chunk: Uint8Array = field("value")?.dyn_into().map_err(|_| INCOMPLETE)?;
        size += f64::from(chunk.byte_length());
        if size > limit {
            return Err(TOO_LARGE.into());
        }
        parts.push(&chunk);
    }
    if size == 0.0 {
        return Err("Die Datei ist leer.".into());
    }
    Ok(parts)
}
/// Unknown (`None`) on insecure origins, where the browser hides its estimate.
async fn free_space() -> Option<f64> {
    let navigator = web_sys::window()?.navigator();
    let storage = Reflect::get(&navigator, &"storage".into()).ok()?;
    let estimate: Function = Reflect::get(&storage, &"estimate".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let estimate: Promise = estimate.call0(&storage).ok()?.dyn_into().ok()?;
    let estimate = JsFuture::from(estimate).await.ok()?;
    let number = |name: &str| Reflect::get(&estimate, &name.into()).ok()?.as_f64();
    Some(number("quota")? - number("usage")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn stores_no_private_paths_or_provider_urls() {
        let track = json!({"id":"t","title":"Stille","file_path":"/private/x","source_url":"https://p.invalid","cover_url":"https://c.invalid"});
        assert_eq!(
            metadata(&track, "b:0"),
            json!({"id":"t","title":"Stille","source_url":"","cover_url":"","offline_blob_key":"b:0"})
        );
    }
}
