use super::*;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

// The SQL document stores folded tokens, but the client highlights original text.
// Keep a byte-to-source map even for characters expanded to multiple letters.
pub(in crate::auth) fn fold(text: &str) -> (String, Vec<usize>) {
    let mut result = String::new();
    let mut offsets = Vec::new();
    for (offset, c) in text.char_indices() {
        match c {
            'ß' | 'ẞ' => result.push_str("ss"),
            'æ' | 'Æ' => result.push_str("ae"),
            'œ' | 'Œ' => result.push_str("oe"),
            'ø' | 'Ø' => result.push('o'),
            'ł' | 'Ł' => result.push('l'),
            'đ' | 'Đ' => result.push('d'),
            'þ' | 'Þ' => result.push_str("th"),
            'ı' => result.push('i'),
            '’' | '‘' => result.push('\''),
            _ => result.extend(
                std::iter::once(c)
                    .nfd()
                    .filter(|v| !is_combining_mark(*v))
                    .flat_map(char::to_lowercase),
            ),
        }
        offsets.resize(result.len(), offset);
    }
    offsets.push(text.len());
    (result, offsets)
}
fn normalize(input: &str) -> String {
    let mut text = input
        .split(['\r', '\n'])
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    if !text.is_empty() {
        if input
            .trim_start_matches([' ', '\t'])
            .starts_with(['\r', '\n'])
        {
            text.insert_str(0, "/ ")
        }
        if input.trim_end_matches([' ', '\t']).ends_with(['\r', '\n']) {
            text.push_str(" /")
        }
    }
    text
}
fn snippet(text: &str, words: &[&str]) -> (String, String) {
    let (folded, offsets) = fold(text);
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in folded
        .char_indices()
        .chain(std::iter::once((folded.len(), ' ')))
    {
        if c.is_alphanumeric() {
            start.get_or_insert(i);
        } else if let Some(from) = start.take() {
            spans.push((from, i, &folded[from..i]))
        }
    }
    let phrase = spans
        .windows(words.len())
        .find(|w| {
            w.iter().zip(words).enumerate().all(|(i, ((_, _, s), q))| {
                if i + 1 == words.len() {
                    s.starts_with(q)
                } else {
                    s == q
                }
            })
        })
        .map(|w| (w[0].0, w[w.len() - 1].1));
    let Some((a, b)) = phrase.or_else(|| {
        spans
            .iter()
            .find(|(_, _, s)| words.iter().any(|q| s.starts_with(q)))
            .map(|(a, b, _)| (*a, *b))
    }) else {
        return Default::default();
    };
    let (a, b) = (offsets[a], offsets[b]);
    let (mut before, mut after) = (&text[..a], &text[b..]);
    let mut pre = String::new();
    let mut post = String::new();
    if let Some((i, c)) = before.char_indices().rev().nth(45) {
        before = &before[i + c.len_utf8()..];
        if let Some(j) = before.find(char::is_whitespace) {
            before = &before[j..]
        }
        pre.push_str("… ");
    }
    if let Some((i, _)) = after.char_indices().nth(45) {
        after = &after[..i];
        if let Some((j, c)) = after.char_indices().rev().find(|(_, c)| c.is_whitespace()) {
            after = &after[..j + c.len_utf8()]
        }
        post.push_str(" …");
    }
    let mut left = normalize(before);
    let mut right = normalize(after);
    if !left.is_empty() && before.ends_with(char::is_whitespace) {
        left.push(' ')
    }
    if !right.is_empty() && after.starts_with(char::is_whitespace) {
        right.insert(0, ' ')
    }
    let found = normalize(&text[a..b]);
    (
        format!("{pre}{left}{found}{right}{post}").trim().into(),
        found,
    )
}

async fn lyrics(conn: &mut PgConnection, user: &str, text: &str, limit: i64) -> Result<Vec<Value>> {
    let folded = fold(text).0;
    let words = folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(8)
        .collect::<Vec<_>>();
    if words.iter().map(|w| w.chars().count()).sum::<usize>() < 3 {
        return Ok(Vec::new());
    }
    let rows=sqlx::query_as::<_,(String,String)>("WITH q AS (SELECT to_tsquery('simple',$1) AS q,to_tsquery('simple',$2) AS p),
        m AS (SELECT s.track_id,s.body,s.document FROM track_lyrics_search s,q WHERE s.document @@ q.q LIMIT 1000)
        SELECT m.track_id,m.body FROM m CROSS JOIN q JOIN tracks t ON t.id=m.track_id
        WHERE t.lyrics_state IN ('available_synced','available_plain') AND EXISTS(SELECT 1 FROM files WHERE track_id=t.id)
        ORDER BY (m.document @@ q.p) DESC,ts_rank_cd(m.document,q.q) DESC,m.track_id LIMIT $3")
        .bind(words.join(" & ")+":*").bind(words.join(" <-> ")+":*").bind(limit.min(20)).fetch_all(&mut *conn).await?;
    let ids = rows.iter().map(|r| r.0.clone()).collect();
    let items = entities(conn, user, Kind::Track, ids).await?;
    Ok(items
        .into_iter()
        .zip(rows)
        .map(|(track, (_, text))| {
            let (snippet, found) = snippet(&text, &words);
            json!({"track":track,"snippet":snippet,"match":found})
        })
        .collect())
}

pub(super) async fn search(conn: &mut PgConnection, user: &str, params: Params) -> Result<Value> {
    let query = params.get("q");
    if query.len() > 200 {
        return Err(invalid());
    }
    let limit = params.number("limit", 5, 1).unwrap_or(5).min(50);
    let track_limit = if limit <= 5 { limit * 2 } else { limit };
    let mut response = json!({"artists":[],"releases":[],"tracks":[],"lyrics":[],"has_more":{"artists":false,"releases":false,"tracks":false}});
    if query.is_empty() {
        return Ok(response);
    }
    for (kind, name, n) in [
        (Kind::Artist, "artists", limit),
        (Kind::Release, "releases", limit),
        (Kind::Track, "tracks", track_limit),
    ] {
        let list = List::new(
            conn,
            kind,
            Params(HashMap::from([("q".into(), query.to_owned())])),
        )
        .await?;
        if list.folded.is_empty() {
            continue;
        }
        let mut sql = Sql::new("SELECT ");
        sql.push(kind.id());
        list.source(&mut sql, user)?;
        sql.push(" ORDER BY (SELECT ")
            .push(RANK)
            .push(" FROM (SELECT ")
            .push_bind(&list.folded)
            .push("::text AS term) terms),");
        sql.push(if kind == Kind::Artist {
            "i.sort_key,i.artist_id"
        } else if kind == Kind::Track {
            "i.created_at DESC,i.track_id DESC"
        } else {
            "i.created_at DESC,i.release_id DESC"
        });
        sql.push(" LIMIT ").push_bind(n + 1);
        let mut ids = sql
            .build_query_scalar::<String>()
            .fetch_all(&mut *conn)
            .await?;
        response["has_more"][name] = json!(ids.len() > n as usize);
        ids.truncate(n as usize);
        response[name] = Value::Array(entities(conn, user, kind, ids).await?);
    }
    if !matches!(
        params.get("lyrics").to_ascii_lowercase().as_str(),
        "0" | "false"
    ) {
        response["lyrics"] = Value::Array(lyrics(conn, user, query, track_limit).await?);
    }
    Ok(response)
}
