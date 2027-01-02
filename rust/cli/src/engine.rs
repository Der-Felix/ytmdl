//! Docker and Podman: which one runs the project, and the commands it gets.
use crate::fail;
use crate::manifest::{is_digest, normalize_platform};
use crate::process::{Captured, Ctx, Failed, Input, Output, Run, run};
use crate::util::{Context, Error, Result, list, loose_json, lossy};
use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use serde::Deserialize;
use std::fs::File;
use std::path::{Path, PathBuf};

pub const GHCR: &str = "compose.ghcr.yaml";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Docker,
    Podman,
}

fn command(name: &str, args: &[&str]) -> Vec<String> {
    std::iter::once(name)
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect()
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::Docker => "docker",
            Engine::Podman => "podman",
        }
    }

    /// An explicit engine wins over the stored one, and that over the only
    /// installed one. With both installed, the one running the project counts.
    pub fn choose(
        ctx: Ctx,
        project: &Path,
        file: &str,
        explicit: &str,
        stored: &str,
    ) -> Result<Engine> {
        for (wanted, required) in [(explicit, true), (stored, false)] {
            match wanted.trim().to_lowercase().as_str() {
                "docker" => return Ok(Engine::Docker),
                "podman" => return Ok(Engine::Podman),
                _ if required && !wanted.is_empty() => {
                    fail!("unsupported container engine {wanted:?} (expected docker or podman)")
                }
                _ => {}
            }
        }
        let installed: Vec<_> = [Engine::Docker, Engine::Podman]
            .into_iter()
            .filter(|engine| engine.compose_version(ctx).is_ok())
            .collect();
        match installed[..] {
            [] => fail!("neither docker compose nor podman compose is available in PATH"),
            [only] => return Ok(only),
            _ => {}
        }
        if !file.is_empty() {
            let owners: Vec<_> = installed
                .into_iter()
                .filter(|engine| {
                    Deploy::new(*engine, project, file)
                        .compose(ctx, &["ps", "-q"])
                        .is_ok_and(|ids| !ids.text().is_empty())
                })
                .collect();
            if let [owner] = owners[..] {
                return Ok(owner);
            }
        }
        Err(Error::AmbiguousEngine)
    }

    fn run(self, ctx: Ctx, args: &[&str]) -> std::result::Result<Captured, Failed> {
        run(
            ctx,
            Run {
                program: self.name(),
                args: args.iter().map(|a| (*a).to_owned()).collect(),
                dir: None,
                env: vec![],
                stdin: Input::None,
                stdout: Output::Capture,
            },
        )
    }

    pub fn compose_version(self, ctx: Ctx) -> Result<String> {
        match self.run(ctx, &["compose", "version"]) {
            Ok(done) => Ok(done.text()),
            Err(e) => fail!("{e}"),
        }
    }

    /// podman-compose 1.x cannot express the user namespace the stack needs.
    pub fn check_provider(self, ctx: Ctx) -> Result {
        if self != Engine::Podman {
            return Ok(());
        }
        let version = self
            .compose_version(ctx)
            .context("failed determining Podman Compose provider version")?;
        if version.to_lowercase().contains("podman-compose") {
            fail!(
                "the active Podman Compose provider (\"podman-compose\") is not compatible with YTMDL's user namespace configuration. Install a Compose V2 provider (e.g. docker-compose-v2 or docker-compose-plugin) and rerun ytmdlctl"
            );
        }
        Ok(())
    }

    pub fn image(self, ctx: Ctx, reference: &str) -> Result<Image> {
        match self.run(ctx, &["image", "inspect", reference]) {
            Ok(done) => Image::parse(&done.stdout),
            Err(e) => fail!("{e}"),
        }
    }

    /// Proves both that the image belongs to the release index and that it is
    /// the expected platform image, also in stores that keep one RepoDigest.
    pub fn verify_release_image(
        self,
        ctx: Ctx,
        reference: &str,
        index: &str,
        platform: &str,
    ) -> Result {
        let image = self
            .image(ctx, reference)
            .map_err(|_| Error::Message("pulled image inspection unavailable".into()))?;
        if !is_digest(index) || !is_digest(platform) {
            fail!("invalid expected release image digests");
        }
        let digests = image.repo_digests(reference);
        let has = |digest: &str| digests.iter().any(|d| d == digest);
        if has(index) && has(platform) {
            return Ok(());
        }
        if !has(index) && !has(platform) {
            fail!("pulled image is not associated with either expected release digest");
        }
        // Docker commonly keeps only the index digest, Podman only the platform
        // digest. The immutable registry manifests then link the two.
        let id = image.full_id();
        if !is_digest(&id) {
            fail!("pulled image configuration identity is unavailable");
        }
        let repository = repository_of(reference);
        let manifest = |digest: &str| {
            self.run(
                ctx,
                &["manifest", "inspect", &format!("{repository}@{digest}")],
            )
            .map_err(|_| {
                Error::Message("immutable release manifest verification unavailable".into())
            })
        };
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Document {
            manifests: Vec<Entry>,
            config: Descriptor,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Entry {
            digest: String,
            platform: Target,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Target {
            os: String,
            architecture: String,
        }
        let Ok(listed) = loose_json::<Document>(&manifest(index)?.stdout) else {
            fail!("invalid immutable release index");
        };
        if !listed.manifests.iter().any(|entry| {
            entry.digest == platform
                && entry.platform.os == image.os
                && entry.platform.architecture == image.architecture
        }) {
            fail!("release index does not contain the expected image platform and digest");
        }
        let config = match loose_json::<Document>(&manifest(platform)?.stdout) {
            Ok(document) if is_digest(&document.config.digest) => document.config.digest,
            _ => fail!("invalid immutable release platform configuration"),
        };
        // Containerd image stores (Docker 29+) name images by a descriptor
        // instead of the config digest.
        let kind = image.descriptor.mediatype.as_str();
        let by_descriptor = id == image.descriptor.digest
            && ((id == index
                && matches!(
                    kind,
                    "application/vnd.oci.image.index.v1+json"
                        | "application/vnd.docker.distribution.manifest.list.v2+json"
                ))
                || (id == platform
                    && matches!(
                        kind,
                        "application/vnd.oci.image.manifest.v1+json"
                            | "application/vnd.docker.distribution.manifest.v2+json"
                    )));
        if config != id && !by_descriptor {
            fail!("pulled image configuration does not match the verified release platform");
        }
        Ok(())
    }

    /// The platform images are pulled for, as linux/amd64 or linux/arm64.
    pub fn platform(self, ctx: Ctx) -> Result<String> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Side {
            osarch: String,
            os: String,
            arch: String,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Versions {
            server: Side,
            client: Side,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Info {
            architecture: String,
            ostype: String,
            host: Side,
        }
        fn answer<T: serde::de::DeserializeOwned + Default>(
            engine: Engine,
            ctx: Ctx,
            topic: &str,
        ) -> T {
            engine
                .run(ctx, &[topic, "--format", "{{json .}}"])
                .ok()
                .and_then(|done| loose_json(&done.stdout).ok())
                .unwrap_or_default()
        }
        let pair = |os: &str, arch: &str| match (os, arch) {
            (_, "") => String::new(),
            ("", arch) => format!("linux/{arch}"),
            (os, arch) => format!("{os}/{arch}"),
        };
        let first_valid = |options: &[String]| {
            options
                .iter()
                .filter(|o| !o.is_empty())
                .find_map(|o| normalize_platform(o).ok())
        };
        let versions: Versions = answer(self, ctx, "version");
        let (server, client) = (&versions.server, &versions.client);
        if let Some(platform) = first_valid(&[
            server.osarch.clone(),
            pair(&server.os, &server.arch),
            client.osarch.clone(),
            pair(&client.os, &client.arch),
        ]) {
            return Ok(platform.into());
        }
        let info: Info = answer(self, ctx, "info");
        let either = |a: &str, b: &str| if a.is_empty() { b } else { a }.to_owned();
        let (os, arch) = (
            either(&info.host.os, &info.ostype),
            either(&info.host.arch, &info.architecture),
        );
        Ok(first_valid(&[pair(&os, &arch)])
            .map_or_else(|| normalize_platform(std::env::consts::ARCH), Ok)?
            .into())
    }

    /// Image reference and image ID of a container.
    pub fn container_image(self, ctx: Ctx, container: &str) -> Result<(String, String)> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Settings {
            image: String,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Container {
            image: String,
            config: Settings,
        }
        let done = match self.run(ctx, &["inspect", container]) {
            Ok(done) => done,
            Err(e) => fail!("{e}"),
        };
        let found: Vec<Container> =
            loose_json(&done.stdout).context("failed parsing container inspect JSON")?;
        match found.into_iter().next() {
            Some(c) => Ok((c.config.image, c.image)),
            None => fail!("empty container inspect for {container}"),
        }
    }

    pub fn started_at(self, ctx: Ctx, container: &str) -> Result<DateTime<Utc>> {
        let format = "{{.State.StartedAt}}";
        match self.run(ctx, &["inspect", "--format", format, container]) {
            Ok(done) => parse_started(&done.text()),
            Err(e) => fail!("{e}"),
        }
    }

    pub fn logs_since(self, ctx: Ctx, container: &str, since: DateTime<Utc>) -> Result<String> {
        let since = since.to_rfc3339_opts(SecondsFormat::AutoSi, true);
        match self.run(ctx, &["logs", "--since", &since, container]) {
            Ok(done) => Ok(lossy(&done.stdout) + "\n" + &lossy(&done.stderr)),
            Err(e) => fail!("{e}"),
        }
    }
}

/// Docker prints RFC 3339, Podman Go's own time format.
fn parse_started(raw: &str) -> Result<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(raw)
        .or_else(|_| DateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f %z %Z"));
    match time {
        Ok(time) if time.year() < 2000 => fail!("container has not started (start time {raw:?})"),
        Ok(time) => Ok(time.to_utc()),
        Err(_) => fail!("unrecognised container start time {raw:?}"),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Descriptor {
    digest: String,
    mediatype: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Image {
    id: String,
    repodigests: Vec<String>,
    architecture: String,
    os: String,
    descriptor: Descriptor,
}

impl Image {
    fn parse(data: &[u8]) -> Result<Image> {
        let image = match loose_json::<Vec<Image>>(data) {
            Ok(list) => list.into_iter().next(),
            Err(_) => Some(loose_json(data).context("failed parsing image inspect JSON")?),
        };
        image.ok_or_else(|| Error::Message("image inspect returned empty data".into()))
    }

    pub fn id(&self) -> Result<String> {
        match self.id.trim() {
            "" => fail!("image inspect returned empty image ID"),
            id => Ok(id.to_owned()),
        }
    }

    /// Podman reports the config ID as bare hex.
    fn full_id(&self) -> String {
        if self.id.len() == 64 {
            format!("sha256:{}", self.id)
        } else {
            self.id.clone()
        }
    }

    pub fn platform(&self) -> Result<&'static str> {
        if self.architecture.is_empty() {
            return normalize_platform(std::env::consts::ARCH);
        }
        let os = if self.os.is_empty() {
            "linux"
        } else {
            &self.os
        };
        normalize_platform(&format!("{os}/{}", self.architecture))
    }

    /// The digests registered for the repository of `reference`, and no other.
    pub fn repo_digests(&self, reference: &str) -> Vec<String> {
        let wanted = repository_of(reference);
        let mut found = vec![];
        for entry in &self.repodigests {
            let Some((repository, digest)) = entry.trim().split_once('@') else {
                continue;
            };
            let (repository, digest) = (repository.trim(), digest.trim().to_lowercase());
            let same = repository == wanted
                || repository.ends_with(&format!("/{wanted}"))
                || wanted.ends_with(&format!("/{repository}"));
            if same && is_digest(&digest) && !found.contains(&digest) {
                found.push(digest);
            }
        }
        found
    }

    pub fn verify_digest(&self, reference: &str, expected: &[String]) -> Result {
        if expected.is_empty() {
            fail!("expected digests list cannot be empty");
        }
        let clean: Vec<_> = expected.iter().map(|d| d.trim().to_lowercase()).collect();
        if let Some(bad) = clean.iter().position(|d| !is_digest(d)) {
            fail!("invalid expected digest format {:?}", expected[bad]);
        }
        let found = self.repo_digests(reference);
        if found.is_empty() {
            fail!("no repository digests found for repository {reference:?} in inspect data");
        }
        if !clean.iter().any(|d| found.contains(d)) {
            fail!(
                "image digest mismatch for repository {reference:?}: expected one of {}, found {}",
                list(expected),
                list(&found)
            );
        }
        Ok(())
    }
}

fn repository_of(reference: &str) -> &str {
    let end = reference.find([':', '@']).unwrap_or(reference.len());
    reference[..end].trim()
}

/// One Compose project run by one engine.
pub struct Deploy {
    pub engine: Engine,
    pub dir: PathBuf,
    /// Relative to `dir`.
    pub file: String,
}

type Ran = std::result::Result<Captured, Failed>;

impl Deploy {
    pub fn new(engine: Engine, dir: &Path, file: &str) -> Deploy {
        Deploy {
            engine,
            dir: dir.to_path_buf(),
            file: file.to_owned(),
        }
    }

    pub fn is_ghcr(&self) -> bool {
        Path::new(&self.file).file_name() == Some(GHCR.as_ref())
    }

    /// `compose -f …`, followed by the engine's own settings and then the
    /// host's overrides where they exist.
    fn base_args(&self) -> Vec<String> {
        let mut args = command("compose", &["-f", &self.file]);
        if self.is_ghcr() {
            let podman = (self.engine == Engine::Podman).then_some("compose.ghcr.podman.yaml");
            for file in podman.into_iter().chain(["compose.ghcr.override.yaml"]) {
                if self.dir.join(file).metadata().is_ok_and(|m| !m.is_dir()) {
                    args.extend(command("-f", &[file]));
                }
            }
        }
        args
    }

    fn start(
        &self,
        ctx: Ctx,
        args: &[&str],
        version: Option<&str>,
        stdin: Input,
        stdout: Output,
    ) -> Ran {
        let mut all = self.base_args();
        all.extend(args.iter().map(|a| (*a).to_owned()));
        run(
            ctx,
            Run {
                program: self.engine.name(),
                args: all,
                dir: Some(&self.dir),
                env: version.map(|v| ("YTMDL_VERSION", v)).into_iter().collect(),
                stdin,
                stdout,
            },
        )
    }

    pub fn compose(&self, ctx: Ctx, args: &[&str]) -> Ran {
        self.start(ctx, args, None, Input::None, Output::Capture)
    }

    /// Runs a command in a service container.
    pub fn exec(&self, ctx: Ctx, service: &str, stdin: Input, command: &[&str]) -> Ran {
        self.stream(ctx, service, stdin, Output::Capture, command)
    }

    pub fn stream(
        &self,
        ctx: Ctx,
        service: &str,
        stdin: Input,
        stdout: Output,
        command: &[&str],
    ) -> Ran {
        let args = [&["exec", "-T", service], command].concat();
        self.start(ctx, &args, None, stdin, stdout)
    }

    /// Writes a database dump to `to`.
    pub fn dump(&self, ctx: Ctx, db: &Database, to: File) -> Ran {
        let command = ["pg_dump", "-U", &db.user, "-d", &db.name, "-Fc"];
        self.stream(ctx, "db", Input::None, Output::File(to), &command)
    }

    /// Runs SQL against `database` and returns what psql printed, unaligned.
    pub fn query(&self, ctx: Ctx, user: &str, database: &str, sql: &str) -> Ran {
        let command = ["psql", "-U", user, "-d", database, "-t", "-A", "-c", sql];
        self.exec(ctx, "db", Input::None, &command)
    }

    /// Runs administrative SQL from the maintenance database.
    pub fn admin(&self, ctx: Ctx, user: &str, sql: &str) -> Ran {
        let command = ["psql", "-U", user, "-d", "postgres", "-c", sql];
        self.exec(ctx, "db", Input::None, &command)
    }

    pub fn is_running(&self, ctx: Ctx, service: &str) -> Result<bool> {
        match self.compose(ctx, &["ps", "--format", "{{.Service}}"]) {
            Ok(done) => Ok(lossy(&done.stdout).lines().any(|l| l.trim() == service)),
            Err(e) => fail!("{e}"),
        }
    }

    pub fn container(&self, ctx: Ctx, service: &str) -> Result<String> {
        match self.compose(ctx, &["ps", "-q", service]) {
            Ok(done) => match done.text().lines().next() {
                Some(id) if !id.trim().is_empty() => Ok(id.trim().to_owned()),
                _ => fail!("no container found for service {service:?}"),
            },
            Err(e) => fail!("{e}"),
        }
    }

    /// The effective configuration for `version`.
    pub fn config(&self, ctx: Ctx, version: &str) -> Ran {
        self.start(
            ctx,
            &["config"],
            Some(version),
            Input::None,
            Output::Capture,
        )
    }

    pub fn pull(&self, ctx: Ctx, version: &str) -> Ran {
        self.start(
            ctx,
            &["pull", "backend", "frontend"],
            Some(version),
            Input::None,
            Output::Capture,
        )
    }

    /// Recreates only the named services, never their dependencies.
    pub fn up(&self, ctx: Ctx, version: Option<&str>, services: &[&str]) -> Ran {
        let args = [&["up", "-d", "--no-deps"], services].concat();
        self.start(ctx, &args, version, Input::None, Output::Capture)
    }

    pub fn stop_backend(&self, ctx: Ctx) -> Ran {
        self.compose(ctx, &["stop", "backend"])
    }
}

pub struct Database {
    pub user: String,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    const REF: &str = "ghcr.io/der-felix/ytmdl-backend:1.0.0";

    #[test]
    fn digests_of_other_repositories_do_not_count() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let json = format!(
            r#"[{{"Id":"{a}","Architecture":"x86_64","RepoDigests":[
                "ghcr.io/der-felix/ytmdl-backend@sha256:{a}",
                "ghcr.io/evil/ytmdl-backend@sha256:{b}", "broken"]}}]"#
        );
        let image = Image::parse(json.as_bytes()).unwrap();
        assert_eq!(image.repo_digests(REF), [format!("sha256:{a}")]);
        assert!(image.verify_digest(REF, &[format!("sha256:{b}")]).is_err());
        assert!(
            image
                .verify_digest(REF, &[format!(" SHA256:{}", a.to_uppercase())])
                .is_ok()
        );
        assert!(image.verify_digest(REF, &["sha256:1".into()]).is_err());
        assert_eq!(image.platform().unwrap(), "linux/amd64");
        assert_eq!(image.full_id(), format!("sha256:{a}"));
        assert!(Image::parse(b"[]").is_err());
    }

    #[test]
    fn start_times_of_both_engines_are_read() {
        let docker = parse_started("2026-12-31T23:00:00.123456789Z").unwrap();
        let podman = parse_started("2027-01-01 01:00:00.123456789 +0200 CEST").unwrap();
        assert_eq!(docker, podman);
        for bad in ["0001-01-01T00:00:00Z", "", "yesterday"] {
            assert!(parse_started(bad).is_err(), "{bad}");
        }
    }
}
