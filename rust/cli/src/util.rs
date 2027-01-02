//! Errors, output, paths, versions and redaction shared by every command.
use regex::Regex;
use serde::{Deserialize, Deserializer};
use std::cmp::Ordering;
use std::fmt::Display;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug)]
pub enum Error {
    Message(String),
    /// The operator declined a confirmation: a clean exit.
    Cancelled,
    /// Docker and Podman are both installed and neither owns the project.
    AmbiguousEngine,
}
pub type Result<T = ()> = std::result::Result<T, Error>;

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::Message(text) => text,
            Error::Cancelled => "operation cancelled by operator",
            Error::AmbiguousEngine => {
                "both docker compose and podman compose are installed; explicit --engine is required"
            }
        })
    }
}
impl From<String> for Error {
    fn from(text: String) -> Self {
        Error::Message(text)
    }
}

pub trait Context<T> {
    /// Prefixes an error the way the messages of this tool are nested.
    fn context(self, prefix: impl Display) -> Result<T>;
}
impl<T, E: Display> Context<T> for std::result::Result<T, E> {
    fn context(self, prefix: impl Display) -> Result<T> {
        self.map_err(|e| Error::Message(format!("{prefix}: {e}")))
    }
}

#[macro_export]
macro_rules! fail {
    ($($arg:tt)*) => { return Err($crate::util::Error::Message(format!($($arg)*))) };
}
/// Writes without panicking: a closed pipe must not abort a running update.
#[macro_export]
macro_rules! out {
    ($($arg:tt)*) => { $crate::util::write(&mut std::io::stdout(), format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! err {
    ($($arg:tt)*) => { $crate::util::write(&mut std::io::stderr(), format_args!($($arg)*)) };
}
pub fn write(to: &mut dyn Write, text: std::fmt::Arguments) {
    let _ = to.write_fmt(text).and_then(|()| to.flush());
}

/// `[a b]`, the list notation of the established messages.
pub fn list<T: Display>(items: &[T]) -> String {
    let items: Vec<_> = items.iter().map(T::to_string).collect();
    format!("[{}]", items.join(" "))
}

pub fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn random_hex(bytes: usize) -> Result<String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer).context("no random numbers available")?;
    Ok(buffer.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn file_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

// --- Paths -----------------------------------------------------------------

/// Resolves `.` and `..` by name only.
pub fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) => {}
                _ => out.push(".."),
            },
            _ => out.push(part),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// The working directory as the shell names it, symlinks included: Compose
/// derives the project name from it.
fn working_directory() -> PathBuf {
    let real = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let id = |p: &Path| p.metadata().map(|m| (m.dev(), m.ino())).ok();
    match std::env::var_os("PWD").map(PathBuf::from) {
        Some(pwd) if pwd.is_absolute() && id(&pwd).is_some() && id(&pwd) == id(&real) => pwd,
        _ => real,
    }
}

pub fn absolute(path: &Path) -> PathBuf {
    clean(&working_directory().join(path))
}

/// `target` seen from `base`; both must be absolute and clean.
pub fn relative(base: &Path, target: &Path) -> PathBuf {
    let (base, target): (Vec<_>, Vec<_>) =
        (base.components().collect(), target.components().collect());
    let shared = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    std::iter::repeat_n(Component::ParentDir, base.len() - shared)
        .chain(target[shared..].iter().copied())
        .collect()
}

/// Replaces a file in one step; readers see the old or the new content.
pub fn replace_file(target: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let temp = target.with_file_name(format!("{name}.tmp.{}", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&temp)
        .and_then(|mut file| file.write_all(data).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&temp, target));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    sync_dir(target.parent());
    written
}

/// Not every file system can sync a directory.
pub fn sync_dir(dir: Option<&Path>) {
    if let Some(Ok(dir)) = dir.map(std::fs::File::open) {
        let _ = dir.sync_all();
    }
}

/// `.ytmdl` inside the project, private to its owner.
pub fn state_dir(project: &Path) -> std::io::Result<PathBuf> {
    let dir = project.join(".ytmdl");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    Ok(dir)
}

// --- JSON ------------------------------------------------------------------

/// Reads JSON whose key case differs between engines and where null means absent.
pub fn loose_json<T: serde::de::DeserializeOwned>(data: &[u8]) -> serde_json::Result<T> {
    use serde_json::Value;
    fn normalize(value: Value) -> Value {
        match value {
            Value::Object(map) => map
                .into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.to_lowercase(), normalize(v)))
                .collect(),
            Value::Array(items) => items.into_iter().map(normalize).collect(),
            other => other,
        }
    }
    serde_json::from_value(normalize(serde_json::from_slice(data)?))
}

pub fn null_is_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    input: D,
) -> std::result::Result<T, D::Error> {
    Ok(Option::deserialize(input)?.unwrap_or_default())
}

// --- Redaction -------------------------------------------------------------

static SECRETS: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
    let re = |p| Regex::new(p).expect("valid pattern");
    [
        (
            re(r"(postgres(?:ql)?://[^:]+:)([^@]+)(@)"),
            "${1}***REDACTED***${3}",
        ),
        (re(r"(ytmdl-storage:)([^\s]+)"), "${1}***REDACTED***"),
        (
            re(r#"(?i)\b(POSTGRES_PASSWORD|PASSWORD|SECRET|TOKEN)=([^\s"']+)"#),
            "${1}=***REDACTED***",
        ),
        (
            re(r#"(?i)("?setup_token"?\s*[:=]\s*"?)([^\s"]+)"#),
            "${1}***REDACTED***",
        ),
    ]
});

pub fn redact(text: &str) -> String {
    SECRETS.iter().fold(text.to_owned(), |text, (re, with)| {
        re.replace_all(&text, *with).into_owned()
    })
}

// --- Versions and channels -------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pub pre: String,
}

static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?([0-9]+)\.([0-9]+)\.([0-9]+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")
        .expect("valid pattern")
});

impl Version {
    pub fn parse(text: &str) -> Result<Version> {
        let text = text.trim();
        let Some(found) = VERSION.captures(text) else {
            fail!("invalid semver string: {text:?}");
        };
        let number = |i: usize| found[i].parse().unwrap_or(u64::MAX);
        Ok(Version {
            core: [number(1), number(2), number(3)],
            pre: found.get(4).map_or("", |m| m.as_str()).to_owned(),
        })
    }
}

impl Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.core;
        write!(f, "{major}.{minor}.{patch}")?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre)?;
        }
        Ok(())
    }
}

/// SemVer 2.0.0 precedence: a prerelease sorts before its release and numeric
/// identifiers sort before words.
impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        fn identifier(part: &str) -> (bool, u64, &str) {
            match part.parse() {
                Ok(number) => (false, number, ""),
                Err(_) => (true, 0, part),
            }
        }
        self.core
            .cmp(&other.core)
            .then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty()))
            .then_with(|| {
                self.pre
                    .split('.')
                    .map(identifier)
                    .cmp(other.pre.split('.').map(identifier))
            })
    }
}
impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn strip_v(version: &str) -> &str {
    let version = version.trim();
    version.strip_prefix('v').unwrap_or(version)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Development,
}

impl Channel {
    pub fn parse(raw: &str) -> Result<Channel> {
        match raw.trim().to_lowercase().as_str() {
            "" | "stable" => Ok(Channel::Stable),
            "development" => Ok(Channel::Development),
            _ => fail!("unknown update channel {raw:?} (expected \"stable\" or \"development\")"),
        }
    }
}

impl Display for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Channel::Stable => "stable",
            Channel::Development => "development",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_follow_semver_precedence() {
        let order = [
            "0.27.1",
            "0.27.2-1",
            "0.27.2-rc",
            "0.27.2-rc.1",
            "0.27.2-rc.2",
            "0.27.2-rc.10",
            "0.27.2-rc.x",
            "v0.27.2",
            "1.0.0+build.5",
        ];
        for pair in order.windows(2) {
            assert!(Version::parse(pair[0]).unwrap() < Version::parse(pair[1]).unwrap());
        }
        assert_eq!(
            Version::parse(" v1.2.3-rc.1+x ").unwrap().to_string(),
            "1.2.3-rc.1"
        );
        for bad in ["", "1.2", "latest", "1.2.3 4", "apple-v0.7.0-48"] {
            assert!(Version::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn paths_are_resolved_by_name() {
        assert_eq!(clean(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(clean(Path::new("/../a")), Path::new("/a"));
        assert_eq!(clean(Path::new("a/../../b")), Path::new("../b"));
        assert_eq!(clean(Path::new("a/..")), Path::new("."));
        assert_eq!(
            relative(Path::new("/p"), Path::new("/p/backups/x")),
            Path::new("backups/x")
        );
        assert_eq!(
            relative(Path::new("/p/q"), Path::new("/o/x")),
            Path::new("../../o/x")
        );
    }

    #[test]
    fn secrets_are_redacted() {
        let text = redact(
            "postgres://u:hunter2@db/x ytmdl-storage:abc password=hunter2 {\"setup_token\":\"f00\"} ok",
        );
        assert!(!text.contains("hunter2") && !text.contains("abc") && !text.contains("f00"));
        assert!(text.ends_with(" ok"));
    }

    #[test]
    fn engine_json_ignores_key_case_and_null() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Entry {
            repodigests: Vec<String>,
            id: String,
        }
        let entry: Entry = loose_json(br#"{"Id":"x","RepoDigests":null}"#).unwrap();
        assert_eq!((entry.id.as_str(), entry.repodigests.len()), ("x", 0));
    }
}
