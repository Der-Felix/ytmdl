use cap_std::fs::Dir;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command};

pub(in crate::auth) type Tags = BTreeMap<String, String>;
pub(in crate::auth) fn program() -> Option<PathBuf> {
    std::env::var_os("YTMDL_RUST_FFPROBE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
pub(in crate::auth) async fn probe(root: Arc<Dir>, path: String, program: &Path) -> Option<Tags> {
    inspect(root, path, program).await.map(|(mut tags, _)| {
        tags.remove("source_id");
        tags
    })
}
pub(in crate::auth) async fn inspect(
    root: Arc<Dir>,
    path: String,
    program: &Path,
) -> Option<(Tags, i64)> {
    let file = tokio::task::spawn_blocking(move || {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = root.open_with(path, &options).ok()?.into_std();
        let meta = file.metadata().ok()?;
        (meta.is_file() && meta.len() > 0).then_some(file)
    })
    .await
    .ok()??;
    tokio::time::timeout(Duration::from_secs(15),async{
        let mut child=Command::new(program).env_clear().args(["-v","error","-protocol_whitelist","file,pipe",
            "-format_whitelist","mp3,flac,ogg,mov,matroska,webm,aac","-select_streams","a:0","-show_entries",
            "stream=codec_type,duration:format=duration:stream_tags=title,artist,album,tracknumber,track,discnumber,disc,date,isrc,source_id",
            "-of","json","/dev/fd/0"]).kill_on_drop(true).stdin(file).stderr(Stdio::null()).stdout(Stdio::piped()).spawn().ok()?;
        let mut bytes=Vec::new();
        child.stdout.take()?.take(131073).read_to_end(&mut bytes).await.ok()?;
        if bytes.len()>131072||!child.wait().await.ok()?.success(){return None}
        let data:Value=serde_json::from_slice(&bytes).ok()?;
        let stream=&data["streams"][0];
        let duration=[&data["format"]["duration"],&stream["duration"]].iter().filter_map(|v|v.as_str()?.parse::<f64>().ok()).find(|n|n.is_finite()&&*n>0.0)?;
        if stream["codec_type"]!="audio"{return None}
        let tags=stream["tags"].as_object().into_iter().flatten().filter_map(|(k,v)|Some((k.to_ascii_lowercase(),v.as_str()?.trim().to_owned()))).collect();
        Some((tags,(duration*1000.).round() as i64))
    }).await.ok().flatten()
}

fn normalized(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
pub(in crate::auth) fn mismatches(t: &Value, tags: &Tags) -> Vec<&'static str> {
    if tags.is_empty() {
        return vec!["tags_empty"];
    }
    let get = |key: &str| tags.get(key).map_or("", String::as_str);
    let mut changes = Vec::new();
    let title = t["title"].as_str().unwrap_or_default();
    if !title.is_empty() && normalized(title) != normalized(get("title")) {
        changes.push("title")
    }
    let credits: Vec<_> = t["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|n| !n.is_empty())
        .collect();
    if !credits.is_empty()
        && ![credits[0], &credits.join("; ")]
            .iter()
            .any(|name| normalized(name) == normalized(get("artist")))
    {
        changes.push("artist")
    }
    let album = t["album"].as_str().unwrap_or_default();
    if !album.is_empty() && normalized(album) != normalized(get("album")) {
        changes.push("album")
    }
    for (field, key, alias) in [
        ("track_number", "tracknumber", "track"),
        ("disc_number", "discnumber", "disc"),
        ("year", "date", "date"),
    ] {
        let wanted = t[field].as_i64().unwrap_or_default();
        let raw = tags.get(key).map_or_else(|| get(alias), String::as_str);
        if wanted > 0
            && raw
                .split(['/', '-'])
                .next()
                .and_then(|v| v.trim().parse::<i64>().ok())
                != Some(wanted)
        {
            changes.push(field)
        }
    }
    let isrc = t["isrc"].as_str().unwrap_or_default().trim();
    if !isrc.is_empty() && !isrc.eq_ignore_ascii_case(get("isrc")) {
        changes.push("isrc")
    }
    changes
}
