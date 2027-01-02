use super::{Auth, Catalogue, Result, Value, complete, invalid, json, registry};
pub(in crate::auth) async fn album(auth: &Auth, name: &str, id: &str) -> Result<Value> {
    let (release, tracks) = match registry()?.one(auth, name)? {
        Catalogue::Spotify(p) => p.release(id).await?,
        Catalogue::YtMusic(p) => p.release(id).await?,
        Catalogue::Deezer(p) => return super::deezer::album_tracks(p, id).await,
    };
    Ok(complete(release, tracks))
}
pub(in crate::auth) async fn discography(
    auth: &Auth,
    name: &str,
    id: &str,
) -> Result<(String, Vec<Value>)> {
    let (artist, albums) = match registry()?.one(auth, name)? {
        Catalogue::Spotify(p) => (p.artist(id).await?, p.discography(id).await?),
        Catalogue::YtMusic(p) => (p.artist(id).await?, p.discography(id).await?),
        Catalogue::Deezer(p) => return super::deezer::discography(p, id).await,
    };
    Ok((
        artist["name"].as_str().unwrap_or_default().into(),
        albums.iter().map(|a| json!(a)).collect(),
    ))
}
pub(in crate::auth) async fn track_album(auth: &Auth, name: &str, id: &str) -> Result<String> {
    match registry()?.one(auth, name)? {
        Catalogue::Spotify(p) => p.track_album(id).await,
        _ => Err(invalid(
            "Für diese Aufnahme ist eine Album-ID erforderlich.",
        )),
    }
}

pub(in crate::auth) fn names(auth: &Auth) -> Result<Vec<String>> {
    Ok(registry()?
        .chain(auth, "")
        .into_iter()
        .map(|p| p.name().to_owned())
        .collect())
}
pub(in crate::auth) async fn search(auth: &Auth, name: &str, q: &str) -> Result<Vec<Value>> {
    registry()?.one(auth, name)?.search(q).await
}
/// Plain lyrics of one video through the paced catalogue client, or None.
pub(in crate::auth) async fn lyrics(id: &str) -> Result<Option<String>> {
    match &registry()?.ytmusic {
        Some(p) => p.lyrics(id).await,
        None => Ok(None),
    }
}
