//! Run by tests/lyrics_providers.py, which serves the synthetic providers.
use super::*;

const VIDEO: &str = "invented-01";

async fn ask(provider: &Provider, title: &str, media_id: &str, genius: bool) -> String {
    let artists = [" ".to_owned(), "Invented Band".to_owned()];
    let track = Lookup {
        title,
        artists: &artists,
        album_artist: "",
        album: "",
        ms: 0,
        media_id,
    };
    match provider.resolve(&track, genius).await {
        Ok((name, Outcome::Text(text, timed))) => format!("{name} {timed} {text}"),
        Ok((name, Outcome::Missing)) => format!("{name}missing"),
        Ok((name, Outcome::Instrumental)) => format!("{name} instrumental"),
        Err(e) => format!("{:?}", e.code),
    }
}

#[tokio::test]
#[ignore = "needs the fixture of tests/lyrics_providers.py"]
async fn providers() {
    let provider = Provider::load().unwrap().unwrap();
    let p = &provider;
    assert!(mocked("YTMDL_RUST_LRCLIB") && p.genius.is_some() && p.ytmusic.is_some());
    let failed = "ProviderUnavailable";

    // The first provider with an answer ends the search.
    assert_eq!(
        ask(p, "First", VIDEO, true).await,
        "lrclib false invented first"
    );
    let credited = "ytmusic false Invented words\nin two lines\n\nSource: Nobody";
    assert_eq!(ask(p, "Paper Boats", VIDEO, true).await, credited);
    for id in [
        "invented-02",
        "invented-03",
        "invented-04",
        "12345",
        "",
        " ",
    ] {
        assert_eq!(ask(p, "Absent", id, false).await, "missing", "{id}");
    }

    let text = "[Part 1]\nInvented paper boats & more\nsail over a made-up sea";
    assert_eq!(
        ask(p, "Paper Boats", "", true).await,
        format!("genius false {text}")
    );
    assert_eq!(ask(p, "Paper Boats", "", false).await, "missing");
    for title in [
        "Paper Boats (Live)",
        "Foreign Page",
        "Gone Page",
        "Wordless",
    ] {
        assert_eq!(ask(p, title, "", true).await, "missing", "{title}");
    }
    // A moved page is no reason to pause, a too large one only the third time.
    for title in ["Moved Page", "Moved Page", "Moved Page", "Large Page"] {
        assert_eq!(ask(p, title, "", true).await, failed, "{title}");
    }
    // A failed provider does not hide the answer of the next one.
    assert!(
        ask(p, "Paper Boats", "invented-05", true)
            .await
            .starts_with("genius ")
    );
    assert_eq!(ask(p, "Absent", "invented-05", false).await, failed);

    // Refusals stop further requests at once. The fixture counts them.
    assert_eq!(ask(p, "Absent", "invented-06", false).await, failed);
    assert_eq!(ask(p, "Absent", VIDEO, false).await, failed);
    assert_eq!(ask(p, "Challenge", "", true).await, failed);
    assert_eq!(ask(p, "Paper Boats", "", true).await, failed);
}

/// Only one address is a mock. The others must not be reached.
#[tokio::test]
#[ignore = "needs the fixture of tests/lyrics_providers.py"]
async fn partly_mocked() {
    let p = Provider::load().unwrap().unwrap();
    let local = mocked("YTMDL_RUST_LRCLIB");
    assert_eq!((p.url.is_some(), p.genius.is_some()), (local, local));
    assert_eq!(p.ytmusic.is_some(), mocked("YTDM_YTMUSIC_BASE_URL"));
    assert!(
        ask(&p, "Absent", "invented-02", true)
            .await
            .ends_with("Unavailable")
    );
}

#[test]
fn breaker() {
    let mut b = Breaker::new();
    b.fail(None);
    b.fail(None);
    assert!(b.wait().is_zero());
    b.fail(None);
    assert!(b.wait() > PAUSE / 2);
    // A shorter refusal never ends a running pause.
    b.fail(Some(Duration::from_secs(1)));
    assert!(b.wait() > PAUSE / 2);
}
