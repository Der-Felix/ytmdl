//! release-manifest.json: generation and strict validation.
use crate::fail;
use crate::util::{Channel, Context, Result, Version, list, null_is_default};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

pub const MAX_BYTES: usize = 64 * 1024;
pub const NEUTRAL: &str = "schema_neutral";
pub const FORWARD: &str = "schema_forward";
pub const RESTORE: &str = "backup_restore_required";
const BACKEND: &str = "ghcr.io/der-felix/ytmdl-backend";
const FRONTEND: &str = "ghcr.io/der-felix/ytmdl-frontend";

static DIGEST: LazyLock<Regex> = LazyLock::new(|| pattern("^sha256:[0-9a-f]{64}$"));
static ENV_NAME: LazyLock<Regex> = LazyLock::new(|| pattern("^[A-Z_][A-Z0-9_]*$"));
static COMMIT: LazyLock<Regex> = LazyLock::new(|| pattern("^[0-9a-f]{40}$"));
fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("valid pattern")
}

pub fn is_digest(text: &str) -> bool {
    DIGEST.is_match(text)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Platform {
    pub digest: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpgradePath {
    pub source_schema: i64,
    pub target_schema: i64,
    pub update_classification: String,
    pub rollback_classification: String,
}

impl UpgradePath {
    fn new(source: i64, target: i64) -> UpgradePath {
        let (update, rollback) = if source == target {
            (NEUTRAL, NEUTRAL)
        } else {
            (FORWARD, RESTORE)
        };
        UpgradePath {
            source_schema: source,
            target_schema: target,
            update_classification: update.into(),
            rollback_classification: rollback.into(),
        }
    }

    pub fn is_forward(&self) -> bool {
        self.update_classification == FORWARD || self.rollback_classification == RESTORE
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Image {
    pub repository: String,
    pub tag: String,
    pub digest: String,
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "null_is_default"
    )]
    pub platforms: BTreeMap<String, Platform>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Images {
    pub backend: Image,
    pub frontend: Image,
}

/// Version 4 is version 3 plus source commit and channel, and required for
/// prereleases. Stable releases may keep version 3, which every installed
/// ytmdlctl can read.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Manifest {
    pub manifest_version: i64,
    pub release_version: String,
    pub release_tag: String,
    pub target_schema: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub update_classification: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rollback_classification: String,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_is_default"
    )]
    pub supported_source_schemas: Vec<i64>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_is_default"
    )]
    pub upgrade_paths: Vec<UpgradePath>,
    pub min_upgrade_from: String,
    pub images: Images,
    #[serde(deserialize_with = "null_is_default")]
    pub required_env: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_commit: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub channel: String,
}

pub fn decode(data: &[u8]) -> Result<Manifest> {
    if data.is_empty() {
        fail!("empty manifest document");
    }
    if data.len() > MAX_BYTES {
        fail!("manifest exceeds maximum allowed size of {MAX_BYTES} bytes");
    }
    let mut input = serde_json::Deserializer::from_slice(data);
    let manifest = Manifest::deserialize(&mut input).context("manifest decode failed")?;
    if input.end().is_err() {
        fail!("manifest contains trailing garbage after JSON object");
    }
    Ok(manifest)
}

impl Manifest {
    pub fn release_channel(&self) -> Option<Channel> {
        match self.manifest_version {
            ..4 => Some(Channel::Stable),
            _ => Channel::parse(&self.channel).ok(),
        }
    }

    pub fn validate(&self, github_tag: &str) -> Result {
        let version = self.manifest_version;
        if !(1..=4).contains(&version) {
            fail!("unsupported manifest version {version} (expected 1, 2, 3 or 4)");
        }
        if self.release_version.is_empty() || self.release_tag.is_empty() {
            fail!("manifest missing release_version or release_tag");
        }
        if self.release_tag != format!("v{}", self.release_version) {
            fail!(
                "release_version and release_tag mismatch: {} vs {}",
                self.release_version,
                self.release_tag
            );
        }
        if !github_tag.is_empty() && self.release_tag != github_tag {
            fail!(
                "GitHub release tag mismatch: manifest has {}, GitHub has {github_tag}",
                self.release_tag
            );
        }
        if self.target_schema <= 0 {
            fail!("manifest missing or invalid target_schema");
        }
        let images = [
            ("backend", &self.images.backend, BACKEND),
            ("frontend", &self.images.frontend, FRONTEND),
        ];
        for (name, image, repository) in images {
            self.validate_image(name, image, repository)?;
        }
        match version {
            1 => self.validate_v1()?,
            2 => self.validate_v2()?,
            _ => {
                self.validate_paths()?;
                for (name, image, _) in images {
                    required_platforms(name, image)?;
                }
            }
        }
        self.validate_channel()?;

        if self.min_upgrade_from.is_empty() {
            fail!("manifest missing min_upgrade_from");
        }
        let min = Version::parse(&self.min_upgrade_from).context(format!(
            "invalid min_upgrade_from version {:?}",
            self.min_upgrade_from
        ))?;
        if min > self.version()? {
            fail!(
                "min_upgrade_from {} cannot be greater than release_version {}",
                self.min_upgrade_from,
                self.release_version
            );
        }
        let mut seen = BTreeSet::new();
        for name in &self.required_env {
            if !ENV_NAME.is_match(name) {
                fail!("invalid required_env variable name {name:?}");
            }
            if !seen.insert(name) {
                fail!("duplicate required_env variable name {name:?}");
            }
        }
        Ok(())
    }

    fn version(&self) -> Result<Version> {
        Version::parse(&self.release_version).context(format!(
            "invalid release_version {:?}",
            self.release_version
        ))
    }

    fn validate_image(&self, name: &str, image: &Image, repository: &str) -> Result {
        if image.repository != repository {
            fail!(
                "{name} image repository not allowed: {:?} (expected {repository:?})",
                image.repository
            );
        }
        if image.tag != self.release_version {
            fail!(
                "{name} image tag {:?} does not match release_version {:?}",
                image.tag,
                self.release_version
            );
        }
        if !is_digest(&image.digest) {
            fail!("invalid digest syntax for {name}: {:?}", image.digest);
        }
        for (platform, spec) in &image.platforms {
            let normal = normalize_platform(platform)
                .context(format!("invalid platform {platform:?} for {name}"))?;
            if normal != platform {
                fail!("platform {platform:?} for {name} must be normalized (expected {normal:?})");
            }
            if !is_digest(&spec.digest) {
                fail!(
                    "invalid platform digest syntax for {name} ({platform}): {:?}",
                    spec.digest
                );
            }
        }
        Ok(())
    }

    fn validate_v1(&self) -> Result {
        if self.rollback_classification != NEUTRAL {
            fail!(
                "unsupported rollback classification {:?} for manifest version 1",
                self.rollback_classification
            );
        }
        if !matches!(self.update_classification.as_str(), "" | NEUTRAL) {
            fail!(
                "unsupported update classification {:?} for manifest version 1",
                self.update_classification
            );
        }
        Ok(())
    }

    fn validate_v2(&self) -> Result {
        let update = self.update_classification.as_str();
        let required = match update {
            FORWARD => RESTORE,
            NEUTRAL => NEUTRAL,
            _ => fail!("unsupported update classification {update:?} for manifest version 2"),
        };
        if self.rollback_classification != required {
            fail!(
                "{update} update requires rollback_classification {required:?}, got {:?}",
                self.rollback_classification
            );
        }
        if update == NEUTRAL {
            return Ok(());
        }
        let (sources, target) = (&self.supported_source_schemas, self.target_schema);
        if sources.is_empty() {
            fail!("schema_forward manifest requires non-empty supported_source_schemas");
        }
        if let Some(source) = sources.iter().find(|s| **s >= target) {
            fail!(
                "supported source schema {source} must be strictly less than target_schema {target}"
            );
        }
        if target != 9 {
            fail!("unsupported target_schema {target} for v0.17 schema_forward (expected 9)");
        }
        if !sources.contains(&8) {
            fail!("supported_source_schemas must contain 8 for v0.17 schema_forward update");
        }
        Ok(())
    }

    fn validate_paths(&self) -> Result {
        if self.upgrade_paths.is_empty() {
            fail!("manifest v3 requires non-empty upgrade_paths");
        }
        let mut seen = BTreeSet::new();
        for path in &self.upgrade_paths {
            let (source, target) = (path.source_schema, path.target_schema);
            let (update, rollback) = (
                path.update_classification.as_str(),
                path.rollback_classification.as_str(),
            );
            if target != self.target_schema {
                fail!(
                    "upgrade path target_schema {target} does not match manifest target_schema {}",
                    self.target_schema
                );
            }
            if source <= 0 {
                fail!("invalid source_schema {source} in upgrade_paths");
            }
            if !seen.insert(source) {
                fail!("duplicate source_schema {source} in upgrade_paths");
            }
            let required = match update {
                FORWARD if source >= target => fail!(
                    "schema_forward source_schema {source} must be strictly less than target_schema {target}"
                ),
                NEUTRAL if source != target => fail!(
                    "schema_neutral path source_schema {source} must equal target_schema {target}"
                ),
                FORWARD => RESTORE,
                NEUTRAL => NEUTRAL,
                _ => fail!("unsupported update classification {update:?} in upgrade_paths"),
            };
            if rollback != required {
                fail!(
                    "{update} path ({source} -> {target}) requires rollback_classification {required:?}, got {rollback:?}"
                );
            }
        }
        Ok(())
    }

    /// A prerelease belongs to the development channel and names its source
    /// commit; a regular version belongs to the stable channel.
    fn validate_channel(&self) -> Result {
        let version = &self.release_version;
        let prerelease = !self.version()?.pre.is_empty();
        if self.manifest_version < 4 {
            if !self.source_commit.is_empty() || !self.channel.is_empty() {
                fail!(
                    "source_commit and channel require manifest version 4 (got {})",
                    self.manifest_version
                );
            }
            if prerelease {
                fail!(
                    "prerelease {version} requires manifest version 4 with source_commit and channel"
                );
            }
            return Ok(());
        }
        if !COMMIT.is_match(&self.source_commit) {
            fail!(
                "manifest v4 requires a full 40 character lowercase source_commit, got {:?}",
                self.source_commit
            );
        }
        let channel = match Channel::parse(&self.channel) {
            Ok(channel) if !self.channel.is_empty() => channel,
            _ => fail!(
                "manifest v4 requires channel \"stable\" or \"development\", got {:?}",
                self.channel
            ),
        };
        let (kind, expected) = if prerelease {
            ("prerelease", Channel::Development)
        } else {
            ("regular release", Channel::Stable)
        };
        if channel != expected {
            fail!("{kind} {version} must be published on the {expected} channel, not {channel}");
        }
        Ok(())
    }

    /// How to get from `source` to the target schema. Versions 1 and 2 name no
    /// paths; theirs follow from the classification.
    pub fn upgrade_path(&self, source: i64) -> Result<UpgradePath> {
        let target = self.target_schema;
        if source <= 0 {
            fail!("source schema must be positive");
        }
        if self.manifest_version >= 3 {
            let matching: Vec<_> = self
                .upgrade_paths
                .iter()
                .filter(|p| p.source_schema == source)
                .collect();
            return match matching[..] {
                [path] => Ok(path.clone()),
                [] => fail!(
                    "incompatible schema: current schema {source} has no upgrade path to target schema {target} in manifest v3"
                ),
                _ => fail!(
                    "ambiguous upgrade paths: current schema {source} matches {} paths in manifest v3",
                    matching.len()
                ),
            };
        }
        let forward =
            self.update_classification == FORWARD || self.rollback_classification == RESTORE;
        if self.manifest_version == 2 && forward {
            if !self.supported_source_schemas.contains(&source) {
                fail!(
                    "incompatible schema: current schema {source} is not in supported source schemas {} for schema_forward update",
                    list(&self.supported_source_schemas)
                );
            }
            return Ok(UpgradePath {
                update_classification: self.update_classification.clone(),
                rollback_classification: self.rollback_classification.clone(),
                ..UpgradePath::new(source, target)
            });
        }
        if target != source {
            fail!(
                "inconsistent manifest: schema_neutral rollback requires target_schema {target} to match current_schema {source}"
            );
        }
        Ok(UpgradePath::new(source, target))
    }

    pub fn check_eligible(&self, current: &str) -> Result {
        let min = &self.min_upgrade_from;
        if min.is_empty() {
            fail!("manifest missing min_upgrade_from");
        }
        let minimum = Version::parse(min).context(format!("invalid min_upgrade_from {min:?}"))?;
        let version =
            Version::parse(current).context(format!("invalid current version {current:?}"))?;
        if version < minimum {
            fail!("current version {current} is below minimum upgrade version {min}");
        }
        Ok(())
    }
}

impl Image {
    /// The digests a pulled image may carry: the index and the platform's own.
    pub fn expected_digests(&self, platform: &str) -> Result<Vec<String>> {
        let mut digests = vec![self.digest.trim().to_lowercase()];
        let platform = normalize_platform(platform)?;
        if self.platforms.is_empty() {
            return Ok(digests);
        }
        let Some(spec) = self.platforms.get(platform) else {
            fail!(
                "platform {platform} is not supported by image {}:{}",
                self.repository,
                self.tag
            );
        };
        digests.push(spec.digest.trim().to_lowercase());
        digests.dedup();
        Ok(digests)
    }
}

fn required_platforms(name: &str, image: &Image) -> Result {
    if image.platforms.is_empty() {
        fail!("manifest v3 requires platforms map for {name}");
    }
    for platform in ["linux/amd64", "linux/arm64"] {
        let Some(spec) = image.platforms.get(platform) else {
            fail!("manifest v3 requires {platform} platform for {name}");
        };
        if spec.digest == image.digest {
            fail!(
                "platform digest for {name} ({platform}) cannot be identical to OCI index digest"
            );
        }
    }
    Ok(())
}

pub fn normalize_platform(raw: &str) -> Result<&'static str> {
    let platform = raw.trim().to_lowercase();
    let (os, arch) = platform.split_once('/').unwrap_or(("linux", &platform));
    if arch.contains('/') {
        fail!("invalid platform {platform:?} (expected os/arch)");
    }
    if os != "linux" {
        fail!("unsupported OS {os:?} (only linux is supported)");
    }
    match arch {
        "amd64" | "x86_64" => Ok("linux/amd64"),
        "arm64" | "aarch64" => Ok("linux/arm64"),
        _ => fail!("unsupported architecture {arch:?} (expected amd64 or arm64)"),
    }
}

/// Everything `manifest-gen` takes; empty values select the defaults.
#[derive(Default)]
pub struct Inputs {
    pub manifest_version: i64,
    pub version: String,
    pub tag: String,
    pub schema: i64,
    pub update_classification: String,
    pub classification: String,
    pub supported_sources: Vec<i64>,
    pub min_upgrade: String,
    pub backend: (String, BTreeMap<String, Platform>),
    pub frontend: (String, BTreeMap<String, Platform>),
    pub required_env: Vec<String>,
    pub source_commit: String,
    pub channel: String,
}

/// The validated manifest as the bytes to publish.
pub fn generate(input: Inputs) -> Result<Vec<u8>> {
    let release_version = input.version.trim().to_owned();
    if release_version.is_empty() {
        fail!("release version is required");
    }
    if input.min_upgrade.trim().is_empty() {
        fail!("min_upgrade_from is required");
    }
    if input.schema <= 0 {
        fail!("target_schema must be greater than 0");
    }
    let mut update = input.update_classification;
    let mut rollback = input.classification;
    let manifest_version = match input.manifest_version {
        0 if !input.backend.1.is_empty() => 3,
        0 if input.schema > 8 || update == FORWARD || rollback == RESTORE => 2,
        0 => 1,
        version => version,
    };
    let mut sources = input.supported_sources;
    let mut paths = vec![];
    if manifest_version < 3 {
        if update.is_empty() && (input.schema > 8 || manifest_version == 2) {
            update = FORWARD.into();
        }
        if rollback.is_empty() {
            rollback = if update == FORWARD { RESTORE } else { NEUTRAL }.into();
        }
        if sources.is_empty() && update == FORWARD && manifest_version == 2 {
            sources = (8..input.schema).collect();
        }
    } else if input.schema >= 9 {
        paths = (8..=input.schema)
            .map(|source| UpgradePath::new(source, input.schema))
            .collect();
    }
    let image = |repository: &str, (digest, platforms): (String, _)| Image {
        repository: repository.into(),
        tag: release_version.clone(),
        digest: digest.trim().into(),
        platforms,
    };
    let v4 = |value: String| {
        if manifest_version >= 4 {
            value
        } else {
            String::new()
        }
    };
    let manifest = Manifest {
        manifest_version,
        release_tag: match input.tag.trim() {
            "" => format!("v{release_version}"),
            tag => tag.into(),
        },
        target_schema: input.schema,
        update_classification: update,
        rollback_classification: rollback,
        supported_source_schemas: sources,
        upgrade_paths: paths,
        min_upgrade_from: input.min_upgrade.trim().into(),
        images: Images {
            backend: image(BACKEND, input.backend),
            frontend: image(FRONTEND, input.frontend),
        },
        required_env: input.required_env,
        source_commit: v4(input.source_commit.trim().to_lowercase()),
        channel: v4(input.channel.trim().into()),
        release_version,
    };
    manifest
        .validate(&manifest.release_tag)
        .context("generated manifest failed validation")?;
    let mut data =
        serde_json::to_vec_pretty(&manifest).context("failed marshaling manifest JSON")?;
    data.push(b'\n');
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(c: char) -> String {
        format!("sha256:{}", c.to_string().repeat(64))
    }
    fn inputs(schema: i64) -> Inputs {
        let platforms = |a, b| {
            [("linux/amd64", a), ("linux/arm64", b)]
                .map(|(p, c)| (p.to_owned(), Platform { digest: digest(c) }))
                .into()
        };
        Inputs {
            version: "1.2.0".into(),
            schema,
            min_upgrade: "0.15.0".into(),
            backend: (digest('a'), platforms('b', 'c')),
            frontend: (digest('d'), platforms('e', 'f')),
            ..Inputs::default()
        }
    }

    #[test]
    fn version_3_names_every_upgrade_path() {
        let manifest = decode(&generate(inputs(29)).unwrap()).unwrap();
        assert_eq!(manifest.manifest_version, 3);
        assert_eq!(manifest.upgrade_paths.len(), 22);
        assert!(manifest.upgrade_path(8).unwrap().is_forward());
        assert!(!manifest.upgrade_path(29).unwrap().is_forward());
        for bad in [0, 7, 30] {
            assert!(manifest.upgrade_path(bad).is_err(), "{bad}");
        }
        assert!(manifest.check_eligible("0.14.9").is_err());
        assert!(manifest.check_eligible("0.15.0").is_ok());
    }

    #[test]
    fn older_versions_keep_their_rules() {
        let old = |schema| Inputs {
            backend: (digest('a'), BTreeMap::new()),
            frontend: (digest('d'), BTreeMap::new()),
            ..inputs(schema)
        };
        let v1 = decode(&generate(old(8)).unwrap()).unwrap();
        assert_eq!((v1.manifest_version, v1.upgrade_path(8).is_ok()), (1, true));
        let v2 = decode(&generate(old(9)).unwrap()).unwrap();
        assert_eq!(v2.manifest_version, 2);
        assert!(v2.upgrade_path(8).unwrap().is_forward() && v2.upgrade_path(9).is_err());
        assert!(generate(old(10)).is_err());
    }

    #[test]
    fn prereleases_need_version_4_and_the_development_channel() {
        let pre = |version, channel: &str| Inputs {
            version: "1.2.0-rc.1".into(),
            manifest_version: version,
            source_commit: "A".repeat(40),
            channel: channel.into(),
            ..inputs(29)
        };
        let manifest = decode(&generate(pre(4, "development")).unwrap()).unwrap();
        assert_eq!(manifest.release_channel(), Some(Channel::Development));
        for (version, channel) in [(4, "stable"), (4, ""), (3, "development")] {
            assert!(
                generate(pre(version, channel)).is_err(),
                "{version} {channel}"
            );
        }
    }

    #[test]
    fn tampered_documents_are_refused() {
        let good = String::from_utf8(generate(inputs(29)).unwrap()).unwrap();
        for bad in [
            good.replace("ytmdl-backend", "evil"),
            good.replacen(&digest('b'), &digest('a'), 1),
            good.replacen("linux/amd64", "LINUX/amd64", 1),
            good.replace("\"required_env\": []", "\"required_env\": [\"a b\"]"),
            good.replace("v1.2.0", "v1.2.1"),
        ] {
            assert_ne!(bad, good);
            assert!(decode(bad.as_bytes()).unwrap().validate("v1.2.0").is_err());
        }
        assert!(
            decode(
                good.replace("\"images\"", "\"extra\": 1, \"images\"")
                    .as_bytes()
            )
            .is_err()
        );
        assert!(decode(format!("{good}{{}}").as_bytes()).is_err());
        assert!(decode(good.as_bytes()).unwrap().validate("v1.2.1").is_err());
        let digests = decode(good.as_bytes())
            .unwrap()
            .images
            .backend
            .expected_digests("arm64");
        assert_eq!(digests.unwrap(), [digest('a'), digest('c')]);
    }
}
