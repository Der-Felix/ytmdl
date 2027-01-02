use axum::body::to_bytes;
use serde_json::{Value, json};
use ytmdl_server::{
    apperr::{AppError, Code},
    artistidentity::Candidate,
    response::RequestId,
};

#[tokio::test]
#[ignore = "run via tests/compare.sh to capture the Go reference"]
async fn compare_go() {
    let cases = std::fs::read_to_string(std::env::var("YTMDL_ORACLE").unwrap()).unwrap();
    let mut artists: Vec<Candidate> = vec![];
    let mut paths = 0;
    let (mut codes, mut pairs) = (0, 0);
    for line in cases.lines() {
        let row: Vec<Value> = serde_json::from_str(line).unwrap();
        let text = |i: usize| row[i].as_str().unwrap();
        let number = |i: usize| row[i].as_i64().unwrap();
        match text(0) {
            "reread" => {
                use ytmdl_server::discography::*;
                let t = serde_json::from_value(row[1].clone()).unwrap();
                let expected = match number(4) {
                    0 => KeyVerdict::Current,
                    1 => KeyVerdict::Rewrite(text(3).to_owned()),
                    _ => KeyVerdict::NotDerivable,
                };
                assert_eq!(reread(&t, text(2)), expected);
            }
            "ownership" => {
                use ytmdl_server::discography::*;
                let release: Release = serde_json::from_value(row[1].clone()).unwrap();
                assert_eq!(release.ownership(text(2), text(3)) as i64, number(4));
            }
            "equivalent" => {
                use ytmdl_server::discography::*;
                let r: Release = serde_json::from_value(row[1].clone()).unwrap();
                let a = serde_json::from_value(row[2].clone()).unwrap();
                let b = serde_json::from_value::<Option<Vec<_>>>(row[3].clone())
                    .unwrap()
                    .unwrap_or_default();
                assert_eq!(
                    distinct_releases(vec![(r.clone(), a), (r, b)]).len() == 1,
                    row[4]
                );
            }
            "identity" => {
                use ytmdl_server::{discography::*, matcher::Recording};
                let tracks: Vec<Recording> = serde_json::from_value(row[1].clone()).unwrap();
                assert_eq!(json!(identity(&tracks[0])), row[2]);
                let groups = deduplicate(&tracks, 0);
                let actual: Vec<_> = groups
                    .iter()
                    .map(|g| {
                        json!([
                            g.track.id,
                            g.key,
                            g.reason,
                            g.duplicates.iter().map(|t| &t.id).collect::<Vec<_>>()
                        ])
                    })
                    .collect();
                assert_eq!(json!(actual), row[3]);
            }
            "title" => {
                use ytmdl_server::matcher::*;
                let result = analyze(text(1), row[2] == true);
                assert_eq!(result.base, text(3), "{line}");
                assert_eq!(versions(result.versions), text(4), "{line}");
                assert_eq!(
                    json!((!result.featured.is_empty()).then_some(result.featured)),
                    row[5]
                );
                assert_eq!(artist(text(1)), text(6));
            }
            "score" => {
                use ytmdl_server::matcher::*;
                let target = serde_json::from_value(row[1].clone()).unwrap();
                let candidate = serde_json::from_value(row[2].clone()).unwrap();
                let result = score(&target, &candidate, 4000);
                assert!(
                    (result.value - row[3].as_f64().unwrap()).abs() < 1e-8,
                    "{line} {result:?}"
                );
                for (field, flag) in [
                    ("duration_mismatch", result.duration_mismatch),
                    (
                        "primary_artist_unconfirmed",
                        result.primary_artist_unconfirmed,
                    ),
                    ("isrc_match", result.isrc_match),
                    ("isrc_mismatch", result.isrc_mismatch),
                ] {
                    assert_eq!(flag, row[4][field] == true, "{line}");
                }
                for (field, value) in [
                    ("title", result.title),
                    ("artist", result.artist),
                    ("duration", result.duration),
                    ("album", result.album),
                    ("base", result.base),
                    ("version_penalty", result.version_penalty),
                ] {
                    assert!(
                        (value - row[4][field].as_f64().unwrap()).abs() < 1e-8,
                        "{line} {field}"
                    );
                }
            }
            "credit" => {
                let names: Vec<String> = serde_json::from_value(row[2].clone()).unwrap();
                assert_eq!(
                    ytmdl_server::layout::album_artist(text(1), &names),
                    text(3),
                    "{line}"
                );
            }
            "path" => {
                use ytmdl_server::layout::{Scheme, TrackPath, disambiguate};
                let scheme = if number(1) == 1 {
                    Scheme::Legacy
                } else {
                    Scheme::Fullwidth
                };
                let t = TrackPath {
                    artist: text(2),
                    album: text(2),
                    kind: text(3),
                    year: 2004,
                    title: text(2),
                    disc: 2,
                    discs: 2,
                    number: number(4) as i32,
                };
                let path = scheme.relative(&t, ".FLAC");
                assert_eq!(path, text(5));
                assert_eq!(
                    disambiguate(path.rsplit('/').next().unwrap(), "provider", text(2)),
                    text(6)
                );
                paths += 1;
            }
            "error" => {
                let code = Code::from_wire(text(1)).unwrap();
                let err = AppError::new(code, "prüfen <&>")
                    .with_cause(std::io::Error::other("private cause"));
                let res = RequestId::parse("abcd").unwrap().error(&err);
                let status = res.status().as_u16();
                let body =
                    String::from_utf8(to_bytes(res.into_body(), 4096).await.unwrap().to_vec())
                        .unwrap();
                assert_eq!(
                    json!(row),
                    json!([
                        "error",
                        code.as_str(),
                        status,
                        format!("{:?}", code.scope()).to_lowercase(),
                        code.retryable(),
                        code.allows_candidate_fallback(),
                        code.stops_candidate_fanout(),
                        code.consumes_job_retry(),
                        code.is_session_wait(),
                        code.is_storage_wait(),
                        code.is_space_wait(),
                        body
                    ])
                );
                codes += 1;
            }
            "artist" => {
                let a = Candidate {
                    id: text(1).into(),
                    provider: text(2).into(),
                    source_id: text(3).into(),
                    has_subscription: row[4].as_bool().unwrap(),
                    source_kind: text(5).into(),
                    created_unix_nanos: i128::from(number(6)) * 1_000_000_000,
                    track_count: number(7),
                    release_count: number(8),
                    image_url: text(9).into(),
                    ..Default::default()
                };
                assert_eq!(a.is_synthetic(), row[10]);
                artists.push(a);
            }
            "pair" => {
                let (a, b) = (&artists[number(1) as usize], &artists[number(2) as usize]);
                assert_eq!(a.classify(b).as_str(), text(3), "{line}");
                assert_eq!(a.is_better_than(b), row[4], "{line}");
                pairs += 1;
            }
            _ => panic!("unexpected oracle record"),
        }
    }
    assert_eq!(paths, 396);
    assert_eq!((codes, artists.len(), pairs), (57, 42, 1764));
}
