use super::{Code, Deezer, Result, entities, num, text};
use crate::auth::Auth;
use sqlx::PgPool;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::sleep;
use ytmdl_server::matcher::artist;

#[derive(Default)]
struct Names {
    known: HashMap<i64, String>,
    loaded: bool,
}
impl Names {
    async fn name(&mut self, client: &Deezer, id: i64) -> Result<String> {
        if !self.loaded {
            let list = client.one("/genre", Code::ProviderUnavailable).await?;
            for genre in entities(&list)? {
                self.known
                    .insert(num(genre, "id"), text(genre, "name").to_owned());
            }
            self.loaded = true;
        }
        if let Some(name) = self.known.get(&id) {
            return Ok(name.clone());
        }
        let name = match client
            .one(&format!("/genre/{id}"), Code::ProviderNotFound)
            .await
        {
            Ok(one) => text(&one, "name").to_owned(),
            Err(e) if matches!(e.code, Code::ProviderNotFound | Code::InvalidRequest) => {
                String::new()
            }
            Err(e) => return Err(e),
        };
        self.known.insert(id, name.clone());
        Ok(name)
    }
    async fn lookup(
        &mut self,
        client: &Deezer,
        name: &str,
        mut source: String,
        album: &str,
    ) -> Result<Vec<String>> {
        if source.is_empty() {
            let raw = client
                .one(&format!("/album/{album}"), Code::ReleaseNotFound)
                .await?;
            let person = &raw["artist"];
            if num(person, "id") <= 0 || artist(text(person, "name")) != artist(name) {
                return Ok(vec![]);
            }
            source = num(person, "id").to_string()
        }
        let albums = client
            .bounded_pages(
                &format!("/artist/{source}/albums?limit=100"),
                Code::ArtistNotFound,
                Some(2),
            )
            .await?;
        let mut genres = Vec::new();
        let mut seen = HashSet::new();
        for id in leading(albums.iter().map(|a| num(a, "genre_id"))) {
            let name = self.name(client, id).await?;
            if !name.is_empty()
                && name.chars().count() <= 80
                && !name.chars().any(char::is_control)
                && seen.insert(name.to_lowercase())
            {
                genres.push(name)
            }
        }
        Ok(genres)
    }
}
fn leading(ids: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut counts = HashMap::<i64, usize>::new();
    for id in ids.filter(|id| *id > 0) {
        *counts.entry(id).or_default() += 1
    }
    let max = counts.values().copied().max().unwrap_or_default();
    let mut rows: Vec<_> = counts
        .into_iter()
        .filter(|(_, count)| 4 * count >= max)
        .collect();
    rows.sort_unstable_by_key(|&(id, n)| (std::cmp::Reverse(n), id));
    rows.into_iter().take(3).map(|(id, _)| id).collect()
}
async fn record(pool: &PgPool, id: &str, genres: &[String]) -> Result<()> {
    let mut tx = pool.begin().await?;
    if !genres.is_empty() {
        sqlx::query("UPDATE artists SET genres_json=$1::text::jsonb WHERE id=$2 AND NOT genres_manual AND genres_json='[]'::jsonb")
 .bind(serde_json::json!(genres).to_string()).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("INSERT INTO artist_genre_lookups(artist_id,checked_at,found,failed) SELECT id,now(),$2,false FROM artists WHERE id=$1 ON CONFLICT(artist_id) DO UPDATE SET checked_at=now(),found=EXCLUDED.found,failed=false")
 .bind(id).bind(!genres.is_empty()).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
async fn flush(pool: &PgPool, failed: &mut Vec<String>) -> Result<()> {
    for id in failed.drain(..) {
        sqlx::query("INSERT INTO artist_genre_lookups(artist_id,checked_at,found,failed) SELECT id,now(),false,true FROM artists WHERE id=$1 ON CONFLICT(artist_id) DO UPDATE SET checked_at=now(),failed=true WHERE NOT artist_genre_lookups.found").bind(id).execute(pool).await?;
    }
    Ok(())
}

async fn pass(pool: &PgPool, client: &Deezer) -> Result<()> {
    let mut names = Names::default();
    let mut failed = Vec::new();
    let mut count = 0;
    while count < 1000_i64 {
        let rows = sqlx::query_as::<_, (String, String, String, String)>(include_str!(
            "../../../../backend/internal/database/repository/genre_candidates.sql"
        ))
        .bind("deezer")
        .bind(30. * 86400.)
        .bind((1000 - count).min(100))
        .bind(86400.)
        .fetch_all(pool)
        .await?;
        if rows.is_empty() {
            break;
        }
        let mut progressed = false;
        for (id, name, source, album) in rows {
            if failed.contains(&id) {
                continue;
            }
            if count > 0 {
                sleep(Duration::from_secs(2)).await
            }
            count += 1;
            let items = match names.lookup(client, &name, source, &album).await {
                Ok(items) => items,
                Err(e)
                    if matches!(
                        e.code,
                        Code::ArtistNotFound
                            | Code::ReleaseNotFound
                            | Code::ProviderNotFound
                            | Code::InvalidRequest
                    ) =>
                {
                    vec![]
                }
                Err(e) if e.code == Code::ProviderUnavailable => {
                    failed.push(id);
                    if failed.len() >= 3 {
                        return Err(e);
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            record(pool, &id, &items).await?;
            progressed = true;
            flush(pool, &mut failed).await?;
        }
        if !progressed {
            flush(pool, &mut failed).await?;
        }
    }
    flush(pool, &mut failed).await
}
pub(crate) async fn run(auth: Arc<Auth>, stop: tokio::sync::oneshot::Receiver<()>) {
    let work = async {
        let Some(client) = auth.deezer.as_ref() else {
            return;
        };
        let mut delay = if client.is_local() { 1 } else { 120 };
        loop {
            sleep(Duration::from_secs(delay)).await;
            delay = match pass(&auth.db, client).await {
                Ok(()) => 21600,
                Err(_) => {
                    eprintln!("artist genre lookup paused, retry in 15 minutes");
                    900
                }
            };
        }
    };
    tokio::select! {_=stop=>{},_=work=>{}}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_unknown_and_rare_and_sorts_ties() {
        assert_eq!(
            leading([0, -1, 8, 7, 9, 10, 7, 8, 9, 10].into_iter()),
            [7, 8, 9]
        );
        assert_eq!(leading([1, 1, 1, 1, 1, 2, 2, 3].into_iter()), [1, 2]);
        assert!(leading([0, -1].into_iter()).is_empty())
    }
}
