use std::{env, fs, path::PathBuf};
fn main() {
    radio();
    mixes();
    let dir = "../backend/internal/database/migrations";
    println!("cargo:rerun-if-changed={dir}");
    let mut entries = Vec::new();
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|s| s != "sql") {
            continue;
        }
        let (prefix, name) = path
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .split_once('_')
            .unwrap();
        let version: i32 = prefix.parse().unwrap();
        entries.push((version, name.to_owned(), path.canonicalize().unwrap()));
    }
    entries.sort();
    let mut source = String::from("&[\n");
    for (i, (version, name, path)) in entries.iter().enumerate() {
        assert_eq!(
            *version,
            i as i32 + 1,
            "missing or duplicate schema version"
        );
        source.push_str(&format!("({version},{name:?},include_str!({path:?})),\n"));
    }
    source.push(']');
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("schema.rs"),
        source,
    )
    .unwrap();
}

fn radio() {
    let dir = "../backend/internal/database/repository/radio";
    println!("cargo:rerun-if-changed={dir}");
    let read = |name: &str| fs::read_to_string(format!("{dir}/{name}.sql")).unwrap();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in ["general", "track", "artist", "release"] {
        let mut query = if name == "general" {
            read(name)
        } else {
            read("seeded").replace("{{seed}}", &read(name))
        };
        for part in ["exclusions", "filter", "penalty"] {
            query = query.replace(&format!("{{{{{part}}}}}"), &read(part));
        }
        assert!(!query.contains("{{"));
        fs::write(out.join(format!("{name}.sql")), query).unwrap();
    }
}

fn mixes() {
    let dir = "../backend/internal/database/repository/mixes";
    println!("cargo:rerun-if-changed={dir}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let read = |name: &str| fs::read_to_string(format!("{dir}/{name}.sql")).unwrap();
    let common = read("common")
        // The Rust handler loads the shared affinity query once per request.
        .replace("{{affinity_column}}", "")
        .replace("{{affinity_join}}", "")
        .replace("{{exclusions}}", &read("../radio/exclusions"))
        .replace("{{filter}}", &read("../radio/filter"));
    for name in [
        "genre",
        "onRepeat",
        "unheard",
        "new",
        "rediscover",
        "artist",
        "decade",
        "favorites",
        "forgotten",
        "daypart",
    ] {
        let query = common.replace("{{candidates}}", &read(name));
        assert!(!query.contains("{{"));
        fs::write(out.join(format!("mix-{name}.sql")), query).unwrap();
    }
    fs::write(
        out.join("topArtists.sql"),
        read("topArtists").replace("{{exclusions}}", &read("../radio/exclusions")),
    )
    .unwrap();
}
