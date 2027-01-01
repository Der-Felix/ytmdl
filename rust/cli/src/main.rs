//! ytmdlctl, the host-side update and lifecycle tool of YTMDL.
//!
//! Every command finds its installation through [`Global`]; anything that
//! changes one holds the update lock.
mod artists;
mod backup;
mod check;
mod discovery;
mod engine;
mod flags;
mod manifest;
mod process;
mod project;
mod recovery;
mod release;
mod update;
mod util;

use crate::engine::{Database, Deploy, Engine};
use crate::flags::{Flags, Kind::*, Spec};
use crate::manifest::{Platform, normalize_platform};
use crate::process::Ctx;
use crate::project::{Config, Env, Lock, choose_compose, effective, read_env};
use crate::util::{Context, Error, Result, absolute, file_size};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const fn or(value: Option<&'static str>, default: &'static str) -> &'static str {
    match value {
        Some(value) => value,
        None => default,
    }
}
// The release build sets these.
pub const VERSION: &str = or(option_env!("YTMDLCTL_VERSION"), "dev");
const COMMIT: &str = or(option_env!("YTMDLCTL_COMMIT"), "none");
const DATE: &str = or(option_env!("YTMDLCTL_DATE"), "unknown");

/// The flags in front of the command: which installation, and how to reach it.
pub struct Global {
    pub project: PathBuf,
    pub project_as_given: String,
    pub file: String,
    pub engine: String,
    pub base_url: String,
}

type Found<T> = std::result::Result<T, (&'static str, Error)>;

impl Global {
    /// The deployment; an error says which half could not be found.
    pub fn deploy(&self, ctx: Ctx, mutating: bool) -> Found<Deploy> {
        let stored = Config::load(&self.project);
        let compose = choose_compose(&self.project, &self.file, &stored.compose_file, mutating)
            .map_err(|e| ("compose", e))?;
        let file = &compose.file;
        let engine = Engine::choose(ctx, &self.project, file, &self.engine, &stored.engine)
            .map_err(|e| ("engine", e))?;
        Ok(Deploy::new(engine, &self.project, file))
    }

    fn base_url(&self, ctx: Ctx, deploy: &Deploy) -> Result<String> {
        let stored = Config::load(&self.project).base_url;
        let env = read_env(&self.project);
        discovery::base_url(ctx, &self.base_url, &stored, Some(deploy), &env)
            .ok_or_else(|| Error::Message("the configured base URL is invalid".into()))
    }

    /// The same flags are also accepted behind some commands, and win there.
    fn with(mut self, flags: &Flags) -> Global {
        for (flag, value) in [
            ("file", &mut self.file),
            ("engine", &mut self.engine),
            ("base-url", &mut self.base_url),
        ] {
            if !flags.text(flag).is_empty() {
                flags.text(flag).clone_into(value);
            }
        }
        if !flags.text("project-dir").is_empty() {
            self.project = absolute(Path::new(flags.text("project-dir")));
        }
        self
    }
}

fn plain<T>(found: Found<T>) -> Result<T> {
    found.map_err(|(_, e)| e)
}

fn explained<T>(found: Found<T>) -> Result<T> {
    found.map_err(|(what, e)| Error::Message(format!("{what} resolution failed: {e}")))
}

const GLOBAL: Spec = Spec {
    flags: &[
        ("project-dir", Text),
        ("file|f", Text),
        ("engine", Text),
        ("base-url", Text),
        ("verbose", Switch),
    ],
    help: include_str!("help/main.txt"),
    errors_to_stdout: false,
    help_to_stdout: true,
};

/// A command that reports its own flags on stdout.
const fn spec(flags: &'static [(&'static str, flags::Kind)], help: &'static str) -> Spec {
    Spec {
        flags,
        help,
        errors_to_stdout: true,
        help_to_stdout: true,
    }
}

const ARTISTS: &[(&str, flags::Kind)] = &[
    ("project-dir", Text),
    ("file|f", Text),
    ("engine", Text),
    ("base-url", Text),
    ("backup-dir", Text),
    ("dry-run", Switch),
    ("apply", Switch),
    ("yes|y", Switch),
    ("verbose|v", Switch),
    ("db-url", Text),
];

fn main() {
    process::watch_signals();
    let args: std::result::Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect();
    let code = match args {
        Ok(args) => run(Ctx::OPERATOR, &args),
        Err(_) => {
            err!("ytmdlctl: arguments must be valid UTF-8\n");
            2
        }
    };
    std::process::exit(code);
}

fn run(ctx: Ctx, args: &[String]) -> i32 {
    let flags = match flags::parse(&GLOBAL, args) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let Some((command, args)) = flags.rest.split_first() else {
        err!("{}", GLOBAL.help);
        return 2;
    };
    let given = match flags.text("project-dir") {
        "" => ".",
        dir => dir,
    };
    let global = Global {
        project: absolute(Path::new(given)),
        project_as_given: given.to_owned(),
        file: flags.text("file").to_owned(),
        engine: flags.text("engine").to_owned(),
        base_url: flags.text("base-url").to_owned(),
    };
    let result = match (command.as_str(), args) {
        ("version", _) => version(args),
        ("status", _) => status(ctx, &global, args),
        ("check", _) => check(ctx, &global, args),
        ("update", _) => update(ctx, &global, args),
        ("backup", _) => backup(ctx, global, args),
        ("rollback", _) => rollback(ctx, &global, args),
        ("manifest-gen", _) => manifest_gen(args),
        ("setup-token", _) => setup_token(ctx, global, args),
        ("recover" | "recovery", _) => recover(ctx, &global, args),
        ("maintenance", [command, args @ ..])
            if ["reconcile-artists", "merge-artists"].contains(&command.as_str()) =>
        {
            maintain_artists(ctx, global, command, args)
        }
        ("reconcile-artists" | "merge-artists", _) => maintain_artists(ctx, global, command, args),
        ("maintenance", _) => {
            err!(
                "ytmdlctl maintenance: unknown subcommand. Supported: 'reconcile-artists', 'merge-artists'\n"
            );
            Ok(2)
        }
        ("help", _) => {
            out!("{}", GLOBAL.help);
            Ok(0)
        }
        _ => {
            err!("ytmdlctl: unknown command {command:?}. Run 'ytmdlctl --help' for usage.\n");
            Ok(2)
        }
    };
    finish(result, "ytmdlctl")
}

fn finish(result: Result<i32>, name: &str) -> i32 {
    match result {
        Ok(code) => code,
        Err(Error::Cancelled) => 0,
        Err(e) => {
            err!("{name}: {e}\n");
            1
        }
    }
}

/// Flags of a command, or its exit status when it ends here.
macro_rules! flags {
    ($spec:expr, $args:expr) => {
        match flags::parse(&$spec, $args) {
            Ok(flags) => flags,
            Err(code) => return Ok(code),
        }
    };
}

fn version(args: &[String]) -> Result<i32> {
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "-h" | "--help" | "help"))
    {
        out!("{}", include_str!("help/version.txt"));
        return Ok(0);
    }
    // The names release assets carry.
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    };
    out!("ytmdlctl version: {VERSION}\ngit commit:      {COMMIT}\n");
    out!("build date:      {DATE}\nplatform:        {os}/{arch}\n");
    Ok(0)
}

fn status(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let flags = flags!(
        spec(&[("save", Switch)], include_str!("help/status.txt")),
        args
    );
    check::status(ctx, global, flags.on("save"))
}

fn check(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let known = &[("channel", Text), ("target", Text)];
    let flags = flags!(spec(known, include_str!("help/check.txt")), args);
    check::check(ctx, global, flags.text("channel"), flags.text("target"))
}

fn update(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let known = &[
        ("dry-run", Switch),
        ("yes|y", Switch),
        ("target", Text),
        ("channel", Text),
        ("backup-dir", Text),
    ];
    let flags = flags!(spec(known, include_str!("help/update.txt")), args);
    let channel = flags.text("channel");
    if let Err(e) = util::Channel::parse(channel) {
        err!("ytmdlctl update: {e}\n");
        return Ok(2);
    }
    if flags.on("dry-run") {
        return check::dry_run(ctx, global, channel, flags.text("target"));
    }
    let _lock = Lock::acquire(&global.project).context("failed acquiring lock")?;
    let deploy = plain(global.deploy(ctx, true))?;
    let base_url = global.base_url(ctx, &deploy)?;
    let choice = check::Choice::of_installation(channel, ctx, Some(&deploy))?;
    choice.describe();
    let options = update::Options {
        base_url: &base_url,
        channel: choice.channel,
        target: flags.text("target"),
        backup_dir: flags.text("backup-dir"),
        assume_yes: flags.on("yes"),
    };
    update::update(ctx, &deploy, &options).map(|()| 0)
}

fn rollback(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let flags = flags!(
        spec(&[("yes|y", Switch)], include_str!("help/rollback.txt")),
        args
    );
    let _lock = Lock::acquire(&global.project).context("failed acquiring lock")?;
    let deploy = plain(global.deploy(ctx, true))?;
    let base_url = global.base_url(ctx, &deploy)?;
    update::rollback(ctx, &deploy, &base_url, flags.on("yes")).map(|()| 0)
}

fn backup(ctx: Ctx, global: Global, args: &[String]) -> Result<i32> {
    let command = Spec {
        flags: &[("file|f", Text), ("engine", Text), ("backup-dir", Text)],
        help: include_str!("help/backup.txt"),
        errors_to_stdout: false,
        help_to_stdout: false,
    };
    let flags = flags!(command, args);
    let deploy = explained(global.with(&flags).deploy(ctx, false))?;
    let env = read_env(&deploy.dir);
    let options = backup::Options {
        dir: flags.text("backup-dir"),
        current: &effective("YTMDL_VERSION", &env),
        target: "",
        db: &Database::effective(&env),
        locked: false,
    };
    let made = backup::create(ctx, &deploy, &options).context("backup failed")?;
    out!("Backup created: {}\n", made.path);
    out!("Size:           {}\n", file_size(made.size));
    out!("Validation:     PASS\n");
    Ok(0)
}

/// Prints the token for creating the first administrator, which the backend
/// logs at every start until an account exists.
fn setup_token(ctx: Ctx, global: Global, args: &[String]) -> Result<i32> {
    let command = Spec {
        flags: &[("file|f", Text), ("engine", Text)],
        help: include_str!("help/setup-token.txt"),
        errors_to_stdout: false,
        help_to_stdout: true,
    };
    let flags = flags!(command, args);
    let deploy = explained(global.with(&flags).deploy(ctx, false))?;
    let name = deploy.engine.name();
    if !deploy.is_running(ctx, "backend").unwrap_or(false) {
        if deploy.is_running(ctx, "ytmdl").unwrap_or(false) {
            fail!(
                "this is a single-image installation, which ytmdlctl does not manage. Look for \"setup_token\" in the log of its ytmdl container ({name} compose logs ytmdl)."
            );
        }
        fail!(
            "the backend is not running, so there is no setup token. Start the stack ({name} compose up -d) and run this command again."
        );
    }
    let env: Env = read_env(&deploy.dir);
    match Database::effective(&env).accounts(ctx, &deploy) {
        Ok(1..) => fail!(
            "this instance is already set up: an account exists, so the backend issues no setup token. Sign in with an existing account."
        ),
        Ok(_) => {}
        Err(e) => {
            err!("ytmdlctl: note: could not count the accounts ({e}); reading the log anyway.\n")
        }
    }
    let container = deploy
        .container(ctx, "backend")
        .context("the backend is not running, so there is no setup token")?;
    // A restarted container still holds the tokens of its earlier starts.
    let started = deploy
        .engine
        .started_at(ctx, &container)
        .context("could not tell when the backend started")?;
    let log = deploy
        .engine
        .logs_since(ctx, &container, started)
        .context("could not read the backend log")?;
    let Some(token) = discovery::latest_setup_token(&log) else {
        fail!(
            "no setup token found in the log of the current backend start. If the first administrator was created meanwhile, sign in; otherwise restart the backend ({name} compose restart backend) to get a new token."
        );
    };
    err!(
        "Setup token of the current backend start (valid until the first administrator exists):\n"
    );
    out!("{token}\n");
    Ok(0)
}

fn recover(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let (action, args) = match args.split_first() {
        Some((action, args)) => (action.as_str(), args),
        None => ("status", args),
    };
    let result = match action {
        "status" => {
            let deploy = plain(global.deploy(ctx, false)).ok();
            recovery::status(ctx, &global.project, deploy.as_ref()).map(|()| 0)
        }
        "resume" => recover_resume(ctx, global, args),
        "restore" => recover_restore(ctx, global, args),
        "help" | "-h" | "--help" => {
            out!("{}", include_str!("help/recover.txt"));
            return Ok(0);
        }
        _ => {
            err!(
                "ytmdlctl recover: unknown action {action:?}. Supported: 'status', 'resume', 'restore'\n"
            );
            return Ok(2);
        }
    };
    if matches!(result, Err(Error::Cancelled)) {
        out!("Operation cancelled by operator.\n");
    }
    Ok(finish(result, &format!("ytmdlctl recover {action}")))
}

fn recover_resume(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let help = include_str!("help/recover-resume.txt");
    let _flags = flags!(spec(&[("yes|y", Switch)], help), args);
    let _lock = Lock::acquire(&global.project).context("failed acquiring lock")?;
    let deploy = plain(global.deploy(ctx, true))?;
    let base_url = global.base_url(ctx, &deploy)?;
    recovery::resume(ctx, &deploy, &base_url).map(|()| 0)
}

fn recover_restore(ctx: Ctx, global: &Global, args: &[String]) -> Result<i32> {
    let help = include_str!("help/recover-restore.txt");
    let known = &[("yes|y", Switch), ("backup-dir", Text)];
    let flags = flags!(spec(known, help), args);
    let _lock = Lock::acquire(&global.project).context("failed acquiring lock")?;
    let deploy = plain(global.deploy(ctx, true))?;
    let base_url = global.base_url(ctx, &deploy)?;
    let (dir, assume_yes) = (flags.text("backup-dir"), flags.on("yes"));
    recovery::restore(ctx, &deploy, &base_url, dir, assume_yes).map(|()| 0)
}

fn maintain_artists(ctx: Ctx, global: Global, command: &str, args: &[String]) -> Result<i32> {
    let merging = command == "merge-artists";
    let known = Spec {
        flags: ARTISTS,
        help: if merging {
            include_str!("help/merge-artists.txt")
        } else {
            include_str!("help/reconcile-artists.txt")
        },
        errors_to_stdout: false,
        help_to_stdout: false,
    };
    let flags = flags!(known, args);
    if merging && flags.rest.len() < 2 {
        let ids = "<canonical-id> <duplicate-id> [duplicate-ids...]";
        err!("ytmdlctl merge-artists: requires at least 2 artist IDs: {ids}\n");
        err!("Usage: ytmdlctl merge-artists [flags] {ids}\n");
        return Ok(2);
    }
    if flags.on("dry-run") && flags.on("apply") {
        err!("ytmdlctl: cannot specify both --dry-run and --apply\n");
        return Ok(2);
    }
    let global = global.with(&flags);
    let options = artists::Options {
        global: &global,
        apply: flags.on("apply"),
        assume_yes: flags.on("yes"),
        verbose: flags.on("verbose"),
        backup_dir: flags.text("backup-dir"),
        db_url: flags.text("db-url"),
    };
    if !merging {
        return artists::reconcile(ctx, &options);
    }
    match artists::merge_ids(&flags.rest) {
        Ok(ids) => artists::merge(ctx, &options, &ids),
        Err(e) => {
            err!("ytmdlctl merge-artists: {e}\n");
            Ok(2)
        }
    }
}

fn manifest_gen(args: &[String]) -> Result<i32> {
    let known = &[
        ("version", Text),
        ("tag", Text),
        ("manifest-version", Number),
        ("source-commit", Text),
        ("channel", Text),
        ("schema", Number),
        ("update-classification", Text),
        ("classification", Text),
        ("supported-sources", Text),
        ("min-upgrade", Text),
        ("backend-digest", Text),
        ("frontend-digest", Text),
        ("backend-platform", Text),
        ("frontend-platform", Text),
        ("required-env", Text),
        ("output|o", Text),
    ];
    let flags = flags!(spec(known, include_str!("help/manifest-gen.txt")), args);
    let name = "ytmdlctl manifest-gen";
    let input = match manifest_inputs(&flags) {
        Ok(input) => input,
        Err(e) => {
            err!("{name}: {e}\n");
            return Ok(2);
        }
    };
    let result = manifest::generate(input).and_then(|data| {
        let path = match flags.text("output") {
            "-" => {
                use std::io::Write;
                let mut stdout = std::io::stdout();
                return stdout
                    .write_all(&data)
                    .and_then(|()| stdout.flush())
                    .context("write stdout failed");
            }
            "" if flags.all("output").is_empty() => "release-manifest.json",
            path => path,
        };
        std::fs::write(path, data).context("write file failed")?;
        out!("Successfully generated and validated {path}\n");
        Ok(())
    });
    Ok(finish(result.map(|()| 0), name))
}

fn manifest_inputs(flags: &Flags) -> Result<manifest::Inputs> {
    for required in ["version", "backend-digest", "frontend-digest"] {
        if flags.text(required).is_empty() {
            fail!("--{required} is required");
        }
    }
    let words = |name: &str| -> Vec<String> {
        flags
            .all(name)
            .iter()
            .flat_map(|value| value.split(','))
            .map(|word| word.trim().to_owned())
            .filter(|word| !word.is_empty())
            .collect()
    };
    let platforms = |name: &str| -> Result<BTreeMap<String, Platform>> {
        let mut found = BTreeMap::new();
        for entry in words(name) {
            let Some((platform, digest)) = entry
                .split_once('=')
                .filter(|(platform, digest)| !platform.is_empty() && !digest.is_empty())
            else {
                fail!(
                    "invalid platform format {entry:?}, expected platform=digest (e.g. linux/amd64=sha256:...)"
                );
            };
            let platform = platform.trim();
            let normal =
                normalize_platform(platform).context(format!("invalid platform {platform:?}"))?;
            let digest = digest.trim().to_owned();
            found.insert(normal.to_owned(), Platform { digest });
        }
        Ok(found)
    };
    let mut supported_sources = vec![];
    for word in words("supported-sources") {
        supported_sources.push(
            word.parse()
                .context(format!("invalid supported-sources value {word:?}"))?,
        );
    }
    let text = |name: &str| flags.text(name).to_owned();
    let or_default = |name: &str, default: &str| match flags.all(name).last() {
        Some(value) => value.clone(),
        None => default.to_owned(),
    };
    Ok(manifest::Inputs {
        manifest_version: flags.text("manifest-version").parse().unwrap_or(0),
        version: text("version"),
        tag: text("tag"),
        schema: flags.text("schema").parse().unwrap_or(8),
        update_classification: text("update-classification"),
        classification: text("classification"),
        supported_sources,
        min_upgrade: or_default("min-upgrade", "0.15.0"),
        backend: (text("backend-digest"), platforms("backend-platform")?),
        frontend: (text("frontend-digest"), platforms("frontend-platform")?),
        required_env: words("required-env"),
        source_commit: text("source-commit"),
        channel: text("channel"),
    })
}
