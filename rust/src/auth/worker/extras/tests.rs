use super::*;
use serde_json::json;

fn track(title: &str, cover: String) -> Track {
    serde_json::from_value(json!({
        "title": title, "artists": [" ", " Artist ", "Guest"], "album": "Album",
        "duration_ms": 180_500, "cover_url": cover,
    }))
    .unwrap()
}

#[test]
fn cover_hosts() {
    let check = |raw: &str| allowed(&Url::parse(raw).unwrap(), None);
    for raw in [
        "https://cdn-images.dzcdn.net/images/cover/a/1000x1000.jpg",
        "https://i.scdn.co/image/a",
        "https://lh3.googleusercontent.com/a=w544-h544",
    ] {
        assert!(check(raw), "{raw}");
    }
    for raw in [
        "http://i.scdn.co/image/a",
        "https://i.scdn.co:8443/image/a",
        "https://user@i.scdn.co/image/a",
        "https://i.scdn.co.example/image/a",
        "https://cdn-images.dzcdn.net/other",
        "https://127.0.0.1/image/a",
        "file:///image/a",
    ] {
        assert!(!check(raw), "{raw}");
    }
    let fixture = Url::parse("http://127.0.0.1:1/").unwrap();
    let official = Url::parse("https://i.scdn.co/image/a").unwrap();
    assert!(!allowed(&official, Some(&fixture)));
}

/// Run by tests/worker_extras.py, which serves the synthetic provider.
#[tokio::test]
#[ignore = "needs the fixture of tests/worker_extras.py"]
async fn fixture() {
    let base = Url::parse(&std::env::var("YTMDL_RUST_LRCLIB").unwrap()).unwrap();
    assert!(base.scheme() == "http", "only a loopback fixture");
    let provider = Provider::load().unwrap();
    let provider = provider.as_deref();
    let url = |name: &str| base.join(name).unwrap().to_string();
    let on = Settings::default();

    let (cover, lyrics) = find(
        provider,
        Some(&base),
        &track("synced", url("pixel.png")),
        "",
        &on,
    )
    .await;
    assert!(cover.unwrap().starts_with(b"\x89PNG"), "original bytes");
    let lyrics = lyrics.unwrap();
    assert_eq!(lyrics.provider, "lrclib");
    assert!(matches!(lyrics.text, Text::Synced(s) if s == "[00:01.00] synthetic"));
    for (name, title) in [
        ("webp", "plain"),
        ("html", "instrumental"),
        ("cut.png", "missing"),
        ("large", "broken"),
        ("redirect", ""),
        ("absent", "plain"),
    ] {
        let (cover, lyrics) = find(provider, Some(&base), &track(title, url(name)), "", &on).await;
        assert!(cover.is_none(), "{name}");
        let text = lyrics.map(|l| l.text);
        assert!(
            match title {
                "plain" => matches!(text, Some(Text::Plain(s)) if s == "synthetic"),
                "instrumental" => matches!(text, Some(Text::Instrumental)),
                "broken" => text.is_none(),
                _ => matches!(text, Some(Text::NotFound)),
            },
            "{title}"
        );
    }
    let missing = track("missing", "https://i.scdn.co/image/a".into());
    let genius = Settings {
        lyrics_genius_enabled: true,
        ..on.clone()
    };
    let (cover, lyrics) = find(provider, Some(&base), &missing, "", &genius).await;
    assert!(cover.is_none() && lyrics.is_none());
    let (_, lyrics) = find(provider, None, &missing, "invented-01", &on).await;
    let lyrics = lyrics.unwrap();
    assert_eq!(lyrics.provider, "ytmusic");
    assert!(matches!(lyrics.text, Text::Plain(s) if s == "synthetic"));

    let off = Settings {
        embed_cover: false,
        lyrics_enabled: false,
        ..on.clone()
    };
    let (cover, lyrics) = find(provider, Some(&base), &track("off", url("off")), "", &off).await;
    assert!(cover.is_none() && lyrics.is_none());
    let file_only = Settings {
        write_cover_file: true,
        ..off
    };
    let (cover, _) = find(
        None,
        Some(&base),
        &track("off", url("pixel.png")),
        "",
        &file_only,
    )
    .await;
    assert!(cover.is_some());
    // The second lookup stays inside the wait the provider asked for.
    for _ in 0..2 {
        assert!(
            find(provider, None, &track("limited", String::new()), "", &on)
                .await
                .1
                .is_none()
        );
    }
}
