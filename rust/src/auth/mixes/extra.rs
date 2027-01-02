//! Mixes the Go server does not have. Each lists its candidates with a query
//! of its own; the shared one reads them and applies the user's exclusions.
use super::*;
use crate::auth::collections::LANGUAGES;
use chrono::{DateTime, NaiveTime};

// Genres as Deezer names them in German, and common names set by hand.
const ENERGY: &str = "heavy metal|metal|rock|hard rock|punk|dance|electro|electronic|edm|techno|house|trance|drum & bass|drum and bass|rap/hip hop|rap|hip hop|hip-hop";
const CALM: &str = "klassik|classical|jazz|blues|folk|ambient|chillout|lo-fi|acoustic|singer-songwriter|soul|new age";

/// The languages whose lyrics `collections` can tell apart.
fn language(code: &str) -> Option<&'static str> {
    Some(match code {
        "de" => "Deutsch",
        "en" => "Englisch",
        "fr" => "Französisch",
        "es" => "Spanisch",
        "it" => "Italienisch",
        "pt" => "Portugiesisch",
        "nl" => "Niederländisch",
        "tr" => "Türkisch",
        "pl" => "Polnisch",
        _ => return None,
    })
}

fn genres(names: &str) -> Vec<String> {
    names.split('|').map(Into::into).collect()
}

struct Taste {
    genres: Option<Vec<String>>,
    avoid: Vec<String>,
    /// Bounds in LUFS, for tracks that were measured.
    loudness: (f64, f64),
    language: Option<String>,
}
enum Source {
    Taste(Taste),
    Weekly,
    Releases,
}
struct Mix {
    id: String,
    group: &'static str,
    spec: Spec,
    source: Source,
}
impl Mix {
    fn new(
        id: &str,
        group: &'static str,
        kind: &'static str,
        title: &str,
        description: &str,
        source: Source,
    ) -> Self {
        Self {
            id: id.into(),
            group,
            spec: Spec::new(
                kind,
                include_str!(concat!(env!("OUT_DIR"), "/mix-daypart.sql")),
                title,
                description,
                "",
            ),
            source,
        }
    }
}

/// The user's own genres of a family. A single one would repeat its genre mix.
fn family(own: &[String], names: &str) -> Option<Vec<String>> {
    let names = genres(names);
    let found: Vec<_> = own.iter().filter(|g| names.contains(g)).cloned().collect();
    (found.len() > 1).then_some(found)
}

fn monday(clock: NaiveDateTime) -> NaiveDateTime {
    let days = clock.weekday().num_days_from_monday();
    (clock.date() - chrono::Days::new(days.into())).and_time(NaiveTime::MIN)
}

/// Up to `room` mixes, or only the one called `key`, which then has its tracks.
pub(super) async fn mixes(
    conn: &mut PgConnection,
    user: &str,
    clock: NaiveDateTime,
    affinities: &HashMap<String, f64>,
    key: &str,
    room: usize,
) -> Result<Vec<Value>> {
    let mut result = vec![];
    if room == 0 {
        return Ok(result);
    }
    let all = |language| Taste {
        genres: None,
        avoid: vec![],
        loudness: (f64::NEG_INFINITY, f64::INFINITY),
        language,
    };
    let mut pending = vec![
        Mix::new(
            "daily",
            "made_for_you",
            "daily",
            "Dein Tages-Mix",
            "Quer durch deinen Geschmack, jeden Tag neu",
            Source::Taste(all(None)),
        ),
        Mix::new(
            "weekly",
            "discover",
            "weekly",
            "Entdeckungen der Woche",
            "Neue Künstler und ungehörte Titel aus deinen Genres, jeden Montag neu",
            Source::Weekly,
        ),
        Mix::new(
            "releases",
            "discover",
            "releases",
            "Neu von deinen Abos",
            "Veröffentlichungen der letzten 60 Tage",
            Source::Releases,
        ),
    ];
    if key.is_empty() || key.starts_with("mood-") {
        let own: Vec<(String, f64)> = sqlx::query_as(include_str!(
            "../../../../backend/internal/database/repository/mixes/userGenres.sql"
        ))
        .bind(user)
        .fetch_all(&mut *conn)
        .await?;
        let own: Vec<_> = own
            .into_iter()
            .filter(|(_, w)| *w > 0.0)
            .map(|(g, _)| g.to_lowercase())
            .collect();
        for (id, title, description, names, avoid, loudness) in [
            (
                "mood-energy",
                "Energie-Mix",
                "Treibende Titel für Sport und unterwegs",
                ENERGY,
                CALM,
                (-13.0, f64::INFINITY),
            ),
            (
                "mood-calm",
                "Ruhe-Mix",
                "Ruhige Titel zum Lesen, Arbeiten und Abschalten",
                CALM,
                ENERGY,
                (f64::NEG_INFINITY, -9.0),
            ),
        ] {
            if let Some(found) = family(&own, names) {
                pending.push(Mix::new(
                    id,
                    "made_for_you",
                    "mood",
                    title,
                    description,
                    Source::Taste(Taste {
                        genres: Some(found),
                        avoid: genres(avoid),
                        loudness,
                        language: None,
                    }),
                ));
            }
        }
    }
    let (codes, words): (Vec<&str>, Vec<&str>) = LANGUAGES
        .iter()
        .flat_map(|(code, words)| words.split(' ').map(move |word| (*code, word)))
        .unzip();
    let spoken: Vec<String> = if let Some(code) = key.strip_prefix("language-") {
        vec![code.into()]
    } else if key.is_empty() {
        sqlx::query_scalar(include_str!("extra/languages.sql"))
            .bind(user)
            .bind(&codes)
            .bind(&words)
            .fetch_all(&mut *conn)
            .await?
    } else {
        vec![]
    };
    for code in spoken {
        if let Some(name) = language(&code) {
            pending.push(Mix::new(
                &format!("language-{code}"),
                "made_for_you",
                "language",
                &format!("Dein Mix auf {name}"),
                "Nach den Liedtexten in deiner Mediathek",
                Source::Taste(all(Some(code))),
            ));
        }
    }
    let now = Utc::now();
    for mix in pending {
        if result.len() == room {
            break;
        }
        if !key.is_empty() && key != mix.id {
            continue;
        }
        let week = monday(clock);
        let day = match mix.source {
            Source::Weekly => week.date(),
            _ => clock.date(),
        };
        let seed = format!("{user}|{day}|{}", mix.id);
        let query = match mix.source {
            Source::Taste(taste) => sqlx::query_as(include_str!("extra/taste.sql"))
                .bind(user)
                .bind(&seed)
                .bind(taste.genres)
                .bind(taste.avoid)
                .bind(taste.loudness.0)
                .bind(taste.loudness.1)
                .bind(taste.language)
                .bind(&codes)
                .bind(&words),
            Source::Weekly => {
                let start: DateTime<Utc> = now - (clock - week);
                sqlx::query_as(include_str!("extra/weekly.sql"))
                    .bind(user)
                    .bind(&seed)
                    .bind(start)
            }
            Source::Releases => sqlx::query_as(include_str!("extra/releases.sql")),
        };
        let rows: Vec<(String, f64)> = query.fetch_all(&mut *conn).await?;
        let (ids, weights): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let pool = sqlx::query(mix.spec.sql)
            .bind(user)
            .bind(&seed)
            .bind(ids)
            .bind(weights)
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .map(|r| Candidate::read(r, now, affinities))
            .collect::<Result<Vec<_>>>()?;
        let picked = score::compose(&pool, mix.spec.kind, "");
        if picked.len() < 10 {
            continue;
        }
        let mut item = describe(&mix.spec, &picked, 0);
        item["id"] = json!(mix.id);
        item["group"] = json!(mix.group);
        if !key.is_empty() {
            let ids = picked.iter().map(|t| t.id.clone()).collect();
            item["tracks"] = json!(tracks(conn, user, "", Some(ids)).await?);
        }
        result.push(item);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_begin_on_monday() {
        let at = |s| NaiveDateTime::parse_from_str(s, "%F %T").unwrap();
        for day in [
            "2026-12-28 00:00:00",
            "2027-01-02 12:30:00",
            "2027-01-03 23:59:59",
        ] {
            assert_eq!(monday(at(day)), at("2026-12-28 00:00:00"));
        }
    }

    #[test]
    fn every_known_language_has_a_name() {
        assert!(LANGUAGES.iter().all(|(code, _)| language(code).is_some()));
    }

    #[test]
    fn moods_need_two_own_genres() {
        let own = ["jazz", "pop", "folk", "rock"].map(String::from);
        assert_eq!(family(&own, CALM).unwrap(), ["jazz", "folk"]);
        assert!(family(&own, ENERGY).is_none());
    }
}
