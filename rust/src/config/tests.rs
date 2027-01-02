use super::*;
use std::{collections::HashMap, ffi::OsString};

const URL: (&str, &str) = (
    "MUSICDL_DATABASE_URL",
    "postgres://test@localhost:5432/test",
);

fn resolve(yaml: Option<&str>, env: &[(&str, &str)]) -> Result<Config, String> {
    let env: HashMap<_, _> = env.iter().copied().collect();
    Config::resolve(yaml, &|key| env.get(key).map(OsString::from))
}

#[test]
fn durations_follow_go() {
    let ns = |raw| env::duration(raw).map(|v| v.as_nanos());
    assert_eq!(ns("1h2m3.5s"), Some(3_723_500_000_000));
    assert_eq!(ns("1.5ms10us2ns"), Some(1_510_002));
    assert_eq!(
        (ns("0"), ns("-0s"), ns(".5s")),
        (Some(0), Some(0), Some(500_000_000))
    );
    for raw in ["", "5", "1d", ".s", "1.2.3s", "-1s", "s", "9999999h", "1 s"] {
        assert_eq!(ns(raw), None, "{raw}");
    }
}

#[test]
fn environment_wins_over_yaml_and_keeps_other_defaults() {
    let yaml = "database: {url: 'postgres://test@localhost/a'}\nlibrary:\n  path: /a/../music/\n  embed_cover: off\ndownloads:\n  concurrent: 0o7\nserver:\n  trusted_proxies: [10.0.0.5]\nunknown: 1\nproviders:\n  genius: {enabled: yes, access_token: ignored}\nmatching:\n";
    let c = resolve(Some(yaml), &[("MUSICDL_CONCURRENT_DOWNLOADS", " 3 ")]).unwrap();
    assert_eq!(
        (c.library.path.as_str(), c.library.embed_cover),
        ("/music", false)
    );
    assert!(c.library.write_cover_file && c.providers.genius.enabled);
    assert!(c.providers.genius.access_token.0.is_empty());
    assert_eq!((c.downloads.concurrent, c.matching.min_score), (3, 70.0));
    assert_eq!(c.server.trusted_proxies, ["10.0.0.5"]);
}

#[test]
fn errors_name_settings_without_values() {
    let error = |yaml, env: &[(&str, &str)]| resolve(yaml, env).err().unwrap();
    let e = error(
        Some("database: {url: 'mysql://u:hunter2@h/db'}\nserver: {idle_timeout: 5}"),
        &[("YTDM_MAX_RETRIES", "hunter2")],
    );
    assert!(e.contains("server.idle_timeout") && e.contains("YTDM_MAX_RETRIES"));
    let e2 = error(Some("database: {url: 'mysql://u:hunter2@h/db'}"), &[]);
    let e3 = error(Some("database: [hunter2"), &[URL]);
    assert!(![e, e2, e3].iter().any(|e| e.contains("hunter2")));
    assert!(error(None, &[]).contains("MUSICDL_DATABASE_URL"));
    assert!(error(None, &[URL, ("MUSICDL_DATABASE", "/a.db")]).contains("MUSICDL_DATABASE "));
}

// Driven by tests/config_flow.py, which compares the result with the Go loader.
#[test]
#[ignore = "requires config_flow.py"]
fn dump() {
    let path = std::env::var_os("CONFIG_FLOW_PATH");
    match Config::load(path.as_deref().map(Path::new)) {
        Ok(config) => println!("\nCONFIG {}", serde_json::to_string(&config).unwrap()),
        Err(_) => println!("\nCONFIG null"),
    }
}
