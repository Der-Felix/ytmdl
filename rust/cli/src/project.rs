//! The files of an installation: .env, compose selection and `.ytmdl` state.
use crate::fail;
use crate::util::{Context, Error, Result, absolute, clean, lossy, redact, relative, strip_v};
use crate::util::{Version, loose_json, replace_file, state_dir};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::{ErrorKind, Read, Seek, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

// --- .env --------------------------------------------------------------------

pub type Env = BTreeMap<String, String>;

pub fn read_env(project: &Path) -> Env {
    let data = std::fs::read(project.join(".env")).unwrap_or_default();
    lossy(&data).lines().filter_map(env_entry).collect()
}

fn env_entry(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let line = line.strip_prefix("export ").unwrap_or(line);
    let (key, value) = line.split_once('=')?;
    let mut value = value.trim();
    if !value.starts_with(['"', '\'']) {
        let comment = value.find(" #").or_else(|| value.find("\t#"));
        value = value[..comment.unwrap_or(value.len())].trim();
    }
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            value = inner;
            break;
        }
    }
    Some((key.trim().to_owned(), value.to_owned()))
}

/// The process environment wins over .env; blank values count as unset.
pub fn effective(key: &str, env: &Env) -> String {
    let process = std::env::var(key).unwrap_or_default();
    match process.trim() {
        "" => env.get(key).map_or("", |v| v.trim()).to_owned(),
        value => value.to_owned(),
    }
}

/// The pinned version of a .env that a managed update may change.
pub fn pinned_version(project: &Path) -> Result<String> {
    let (_, _, value) = version_line(&project.join(".env"))?;
    let version = strip_v(&value);
    if Version::parse(version).is_err() {
        fail!(
            "invalid or unpinned YTMDL_VERSION value: {value:?} (managed updates require an exact pinned SemVer)"
        );
    }
    Ok(version.to_owned())
}

/// Rewrites only the YTMDL_VERSION line; every other byte stays.
pub fn set_version(project: &Path, version: &str) -> Result {
    let new = strip_v(version);
    if Version::parse(new).is_err() {
        fail!("invalid or unpinned YTMDL_VERSION value: {version:?} (target must be valid SemVer)");
    }
    let path = project.join(".env");
    let (mut lines, index, _) = version_line(&path)?;
    let old = lossy(&lines[index]);
    let export = if old.trim().starts_with("export ") {
        "export "
    } else {
        ""
    };
    let ending = &old[old.trim_end_matches(['\r', '\n']).len()..];
    lines[index] = format!("{export}YTMDL_VERSION={new}{ending}").into_bytes();
    let mode = path
        .metadata()
        .context("failed reading .env permissions")?
        .permissions()
        .mode();
    replace_file(&path, &lines.concat(), mode & 0o777)
        .context(format!("failed updating {}", path.display()))
}

type VersionLine = (Vec<Vec<u8>>, usize, String);
fn version_line(path: &Path) -> Result<VersionLine> {
    let kind = path
        .symlink_metadata()
        .context(format!("lstat {}", path.display()))?
        .file_type();
    if kind.is_symlink() {
        fail!(".env is a symlink; refusing mutation");
    }
    if !kind.is_file() {
        fail!(".env is not a regular file");
    }
    let data = std::fs::read(path).context(format!("open {}", path.display()))?;
    let lines: Vec<Vec<u8>> = data
        .split_inclusive(|b| *b == b'\n')
        .map(<[u8]>::to_vec)
        .collect();
    let mut found = lines.iter().enumerate().filter_map(|(i, line)| {
        env_entry(&lossy(line))
            .filter(|(key, _)| key == "YTMDL_VERSION")
            .map(|(_, value)| (i, value))
    });
    let Some((index, value)) = found.next() else {
        fail!(".env does not define active YTMDL_VERSION");
    };
    if found.next().is_some() {
        fail!(".env contains multiple active YTMDL_VERSION definitions");
    }
    drop(found);
    Ok((lines, index, value))
}

// --- .ytmdl/config.json --------------------------------------------------------

/// The operator's persistent choices.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub config_version: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub compose_file: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub engine: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
}

impl Config {
    /// An unreadable or unsupported file counts as no stored choice.
    pub fn load(project: &Path) -> Config {
        std::fs::read(project.join(".ytmdl/config.json"))
            .ok()
            .and_then(|data| loose_json::<Config>(&data).ok())
            .filter(|config| config.config_version == 1)
            .unwrap_or_default()
    }

    pub fn save(&self, project: &Path) -> Result {
        save_json(project, "config.json", self).context("config")
    }
}

fn save_json(project: &Path, name: &str, value: &impl Serialize) -> Result {
    let dir = state_dir(project).context("failed to create directory .ytmdl")?;
    let mut data = serde_json::to_vec_pretty(value).context("failed to marshal JSON")?;
    data.push(b'\n');
    replace_file(&dir.join(name), &data, 0o600).context(format!("failed to write {name}"))
}

// --- .ytmdl/update-state.json ---------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    Quiescing,
    Prepared,
    Migrating,
    Mutating,
    Verifying,
    Success,
    RollbackInProgress,
    RolledBack,
    RecoveryRequired,
    RecoveryInProgress,
    Recovered,
}
use Status::*;

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.serialize(f)
    }
}

impl Status {
    /// A transaction stopped halfway.
    pub fn is_interrupted(self) -> bool {
        matches!(
            self,
            Quiescing
                | Prepared
                | Migrating
                | Mutating
                | Verifying
                | RollbackInProgress
                | RecoveryInProgress
        )
    }

    fn may_become(self, to: Status) -> bool {
        match self {
            Idle | RolledBack | Recovered => matches!(to, Quiescing | Prepared),
            Success => matches!(to, Quiescing | Prepared | RollbackInProgress),
            Quiescing => matches!(to, Prepared | RollbackInProgress | RolledBack),
            Prepared => matches!(to, Migrating | Mutating | RolledBack | RollbackInProgress),
            Migrating | Mutating => {
                matches!(to, Verifying | RollbackInProgress | RecoveryRequired)
            }
            Verifying => matches!(to, Success | RollbackInProgress | RecoveryRequired),
            RollbackInProgress => matches!(to, RolledBack | RecoveryRequired),
            RecoveryRequired => matches!(to, RecoveryInProgress | RollbackInProgress),
            RecoveryInProgress => matches!(to, Success | Recovered | RecoveryRequired),
        }
    }
}

fn no_time() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("0001-01-01T00:00:00Z")
        .expect("valid time")
        .to_utc()
}

/// The transaction record. ytmdlctl releases written in Go read and write the same file.
#[derive(Serialize, Deserialize)]
pub struct State {
    pub state_version: i64,
    #[serde(default)]
    pub operation_id: String,
    pub status: Status,
    #[serde(default = "no_time")]
    pub started_at: DateTime<Utc>,
    #[serde(default = "no_time")]
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub current_version: String,
    #[serde(default)]
    pub target_version: String,
    #[serde(default)]
    pub compose_file: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_url: String,
    #[serde(default)]
    pub schema_before: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub target_schema: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub update_classification: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rollback_classification: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_source_schemas: Vec<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backup_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub recovery_safety_backup_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quarantine_db_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub restored_db_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub previous_backend_image: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub previous_backend_image_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub previous_backend_digest: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_backend_digests: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub previous_frontend_image: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub previous_frontend_image_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub previous_frontend_digest: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_frontend_digests: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_backend_image: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_backend_digest: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_frontend_image: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_frontend_digest: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_error: String,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

impl Default for State {
    fn default() -> State {
        serde_json::from_str(r#"{"state_version":2,"status":"idle"}"#).expect("complete defaults")
    }
}

impl State {
    /// `None` when no transaction was ever recorded.
    pub fn load(project: &Path) -> Result<Option<State>> {
        let path = project.join(".ytmdl/update-state.json");
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => fail!("state: failed to read {}: {e}", path.display()),
        };
        let invalid = format!("state: invalid JSON in {}", path.display());
        let head: serde_json::Value = loose_json(&data).context(&invalid)?;
        let version = head["state_version"].as_i64().unwrap_or(0);
        if version != 1 && version != 2 {
            fail!("unsupported state version: {version} (expected 1 or 2)");
        }
        if Status::deserialize(&head["status"]).is_err() {
            fail!(
                "unknown update state status: {:?}",
                head["status"].as_str().unwrap_or("")
            );
        }
        serde_json::from_value(head).context(invalid).map(Some)
    }

    pub fn save(&mut self, project: &Path) -> Result {
        self.updated_at = Utc::now();
        self.last_error = redact(&self.last_error);
        save_json(project, "update-state.json", self).context("state")
    }

    pub fn advance(&mut self, to: Status) -> Result {
        if !self.status.may_become(to) {
            fail!(
                "invalid state transition: cannot transition from \"{}\" to \"{to}\"",
                self.status
            );
        }
        self.status = to;
        Ok(())
    }

    /// Records a failure that only a recovery command may resolve.
    pub fn require_recovery(&mut self, project: &Path, why: impl std::fmt::Display) {
        self.status = RecoveryRequired;
        self.last_error = why.to_string();
        let _ = self.save(project);
    }
}

// --- .ytmdl/update.lock ----------------------------------------------------------

/// The exclusive update lock, released when dropped. It is a flock, so it also
/// excludes the Go ytmdlctl.
pub struct Lock {
    _file: File,
}

pub struct Holder {
    pub pid: i64,
    pub since: DateTime<Utc>,
}

impl Lock {
    pub fn acquire(project: &Path) -> Result<Lock> {
        let dir = state_dir(project).context("lock: failed to create directory .ytmdl")?;
        let path = dir.join("update.lock");
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .context(format!("lock: failed to open lock file {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let holder = Holder::read(&mut file)
                    .filter(|h| h.pid > 0)
                    .map(|h| {
                        let since = h.since.to_rfc3339_opts(SecondsFormat::Secs, true);
                        format!(" (PID {} since {since})", h.pid)
                    })
                    .unwrap_or_default();
                fail!("update is already in progress by another process{holder}");
            }
            Err(TryLockError::Error(e)) => fail!("lock: flock failed: {e}"),
        }
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        // The lock itself counts; who holds it is only information.
        let _ = file
            .set_len(0)
            .and_then(|()| {
                file.write_all(format!("pid={}\nstarted_at={now}\n", std::process::id()).as_bytes())
            })
            .and_then(|()| file.sync_all());
        Ok(Lock { _file: file })
    }

    /// Who holds the lock right now. Creates nothing.
    pub fn holder(project: &Path) -> Option<Holder> {
        let mut file = File::open(project.join(".ytmdl/update.lock")).ok()?;
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => Holder::read(&mut file),
            _ => None,
        }
    }
}

impl Holder {
    fn read(file: &mut File) -> Option<Holder> {
        let mut text = String::new();
        file.rewind().ok()?;
        file.take(512).read_to_string(&mut text).ok()?;
        if text.is_empty() {
            return None;
        }
        let env: Env = text.lines().filter_map(env_entry).collect();
        let value = |key: &str| env.get(key).map_or("", String::as_str);
        Some(Holder {
            pid: value("pid").parse().unwrap_or(0),
            since: DateTime::parse_from_rfc3339(value("started_at"))
                .map_or_else(|_| no_time(), |t| t.to_utc()),
        })
    }
}

// --- Compose file ------------------------------------------------------------------

const CANDIDATES: [&str; 5] = [
    "compose.ghcr.yaml",
    "compose.registry.yaml",
    "compose.yaml",
    "docker-compose.yaml",
    "docker-compose.yml",
];

pub struct ComposeChoice {
    /// Relative to the project directory.
    pub file: String,
    pub candidates: Vec<&'static str>,
    pub ambiguous: bool,
}

/// An explicit file wins over the stored one, and that over the only candidate.
/// Several candidates are reported, but never picked for a change.
pub fn choose_compose(
    project: &Path,
    explicit: &str,
    stored: &str,
    mutating: bool,
) -> Result<ComposeChoice> {
    let project = absolute(project);
    for wanted in [explicit, stored] {
        if !wanted.is_empty() {
            return Ok(ComposeChoice {
                file: inside(&project, wanted)?,
                candidates: vec![],
                ambiguous: false,
            });
        }
    }
    let found: Vec<_> = CANDIDATES
        .into_iter()
        .filter(|name| project.join(name).metadata().is_ok_and(|m| !m.is_dir()))
        .collect();
    let Some(first) = found.first() else {
        fail!(
            "no supported compose file found in project directory in {}",
            project.display()
        );
    };
    let ambiguous = found.len() > 1;
    if ambiguous && mutating {
        fail!(
            "multiple compose files found; explicit --file is required for mutation: {}",
            found.join(", ")
        );
    }
    Ok(ComposeChoice {
        file: (*first).to_owned(),
        ambiguous,
        candidates: found,
    })
}

fn inside(project: &Path, wanted: &str) -> Result<String> {
    let full: PathBuf = clean(&project.join(wanted));
    let escape = "compose file must reside within the project directory";
    if full == project || !full.starts_with(project) {
        fail!(
            "{escape}: {wanted:?} (project dir: {:?})",
            project.display().to_string()
        );
    }
    let shown = full.display().to_string();
    match full.metadata() {
        Ok(meta) if meta.is_dir() => {
            fail!("compose: {shown:?} is a directory, not a compose file")
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => fail!("compose file not found: {shown:?}"),
        Err(e) => fail!("compose: cannot stat {shown:?}: {e}"),
    }
    let real = full
        .canonicalize()
        .context(format!("compose: cannot resolve {shown:?}"))?;
    let real_project = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    if !real.starts_with(real_project) {
        fail!(
            "{escape}: symlink {wanted:?} points outside project directory ({})",
            real.display()
        );
    }
    relative(project, &full)
        .into_os_string()
        .into_string()
        .map_err(|_| Error::Message(format!("compose: {shown:?} is not valid UTF-8")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    pub struct Dir(pub PathBuf);
    impl Dir {
        fn new() -> Dir {
            let name = format!("ytmdlctl-test-{}", crate::util::random_hex(8).unwrap());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir(&dir).unwrap();
            Dir(dir)
        }
        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn env_values_lose_quotes_and_comments() {
        for (line, value) in [
            ("A=b", "b"),
            (" export A = b # note", "b"),
            ("A='b # c'", "b # c"),
            ("A=\"b\"", "b"),
            ("A=b#c", "b#c"),
            ("A=\"", "\""),
            ("A=", ""),
        ] {
            assert_eq!(env_entry(line).unwrap().1, value, "{line}");
        }
        assert!(env_entry("# A=b").is_none() && env_entry("A").is_none());
    }

    #[test]
    fn version_change_keeps_every_other_byte() {
        let dir = Dir::new();
        let before = b"# \xff note\r\nexport YTMDL_VERSION=v1.0.0 # pin\r\nX='a b'".to_vec();
        std::fs::write(dir.0.join(".env"), &before).unwrap();
        assert_eq!(pinned_version(&dir.0).unwrap(), "1.0.0");
        set_version(&dir.0, "v1.1.0").unwrap();
        assert_eq!(
            std::fs::read(dir.0.join(".env")).unwrap(),
            b"# \xff note\r\nexport YTMDL_VERSION=1.1.0\r\nX='a b'"
        );
        for bad in ["latest", "", "1.0"] {
            assert!(set_version(&dir.0, bad).is_err());
        }
    }

    #[test]
    fn unsafe_env_files_are_refused() {
        let dir = Dir::new();
        for text in [
            "A=b\n",
            "YTMDL_VERSION=1.0.0\nYTMDL_VERSION=1.0.1\n",
            "YTMDL_VERSION=latest\n",
        ] {
            dir.write(".env", text);
            assert!(pinned_version(&dir.0).is_err(), "{text}");
        }
        dir.write("real", "YTMDL_VERSION=1.0.0\n");
        std::fs::remove_file(dir.0.join(".env")).unwrap();
        symlink(dir.0.join("real"), dir.0.join(".env")).unwrap();
        assert!(
            set_version(&dir.0, "1.0.1")
                .unwrap_err()
                .to_string()
                .contains("symlink")
        );
    }

    #[test]
    fn compose_files_stay_inside_the_project() {
        let dir = Dir::new();
        dir.write("compose.ghcr.yaml", "");
        assert_eq!(
            choose_compose(&dir.0, "", "", true).unwrap().file,
            "compose.ghcr.yaml"
        );
        dir.write("compose.yaml", "");
        assert!(choose_compose(&dir.0, "", "", true).is_err());
        assert!(choose_compose(&dir.0, "", "", false).unwrap().ambiguous);
        assert_eq!(
            choose_compose(&dir.0, "./compose.yaml", "x", true)
                .unwrap()
                .file,
            "compose.yaml"
        );
        symlink("/etc/hosts", dir.0.join("out.yaml")).unwrap();
        for bad in ["../x", "/etc/hosts", ".", "missing.yaml", "out.yaml"] {
            assert!(choose_compose(&dir.0, bad, "", false).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_lock_excludes_a_second_holder() {
        let dir = Dir::new();
        assert!(Lock::holder(&dir.0).is_none());
        assert!(!dir.0.join(".ytmdl").exists());
        let lock = Lock::acquire(&dir.0).unwrap();
        let pid = std::process::id();
        assert_eq!(Lock::holder(&dir.0).unwrap().pid, i64::from(pid));
        let refused = Lock::acquire(&dir.0).err().unwrap().to_string();
        assert!(refused.contains(&format!("(PID {pid} since ")), "{refused}");
        drop(lock);
        assert!(Lock::acquire(&dir.0).is_ok());
    }

    #[test]
    fn state_survives_a_round_trip_and_rejects_unknown_records() {
        let dir = Dir::new();
        assert!(State::load(&dir.0).unwrap().is_none());
        let mut state = State {
            current_version: "1.0.0".into(),
            ..State::default()
        };
        assert!(state.advance(Success).is_err());
        state.advance(Prepared).unwrap();
        state.last_error = "PASSWORD=hunter2".into();
        state.save(&dir.0).unwrap();
        let path = dir.0.join(".ytmdl/update-state.json");
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let loaded = State::load(&dir.0).unwrap().unwrap();
        assert!(loaded.status.is_interrupted() && loaded.current_version == "1.0.0");
        assert_eq!(loaded.last_error, "PASSWORD=***REDACTED***");
        for bad in [
            r#"{"state_version":3,"status":"idle"}"#,
            r#"{"state_version":2,"status":"new"}"#,
            "{",
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(State::load(&dir.0).is_err());
        }
    }
}
