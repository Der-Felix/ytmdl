//! Releases on GitHub: which one a channel offers, and its manifest.
use crate::fail;
use crate::manifest::{self, Manifest};
use crate::process::{Ctx, Get, Response, get};
use crate::util::{Channel, Context, Result, Version, loose_json};
use reqwest::redirect::Policy;
use serde::Deserialize;
use std::time::Duration;
use url::Url;

const REPOSITORY: &str = "Der-Felix/ytmdl";
/// What the release pipeline publishes. A prerelease lacking any of it is
/// incomplete or not from the pipeline, and never offered.
const PRERELEASE_ASSETS: [&str; 6] = [
    "release-manifest.json",
    "SHA256SUMS",
    "ytmdlctl-linux-amd64",
    "ytmdlctl-linux-arm64",
    "ytmdlctl-darwin-amd64",
    "ytmdlctl-darwin-arm64",
];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    pub html_url: String,
    assets: Vec<Asset>,
    /// Normalized from the tag once the release is accepted.
    #[serde(skip)]
    pub version: String,
}

impl Release {
    pub fn has_manifest(&self) -> bool {
        self.assets.iter().any(|a| a.name == PRERELEASE_ASSETS[0])
    }

    /// The version, if the release belongs to `channel`. Flag and version must
    /// agree, so a mislabelled release is offered nowhere.
    fn eligible(&self, channel: Channel) -> Option<Version> {
        let version = Version::parse(&self.tag_name).ok()?;
        let prerelease = !version.pre.is_empty();
        let complete = || {
            PRERELEASE_ASSETS
                .iter()
                .all(|name| self.assets.iter().any(|a| a.name == *name))
        };
        let offered = !self.draft
            && prerelease == self.prerelease
            && match channel {
                Channel::Stable => !prerelease,
                Channel::Development => prerelease && complete(),
            };
        offered.then_some(version)
    }
}

pub struct GitHub {
    base: String,
    user_agent: String,
}

impl GitHub {
    pub fn new() -> GitHub {
        let base = match std::env::var("YTMDL_TEST_GITHUB_URL") {
            Ok(url) if !url.is_empty() => url,
            _ => "https://api.github.com".into(),
        };
        GitHub {
            base: base.trim_end_matches('/').into(),
            user_agent: format!("ytmdlctl/{}", crate::VERSION),
        }
    }

    fn get(&self, ctx: Ctx, url: &str, api: bool, limit: usize) -> Result<Response> {
        let base = self.base.clone();
        let headers: &[_] = if api {
            &[
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
            ]
        } else {
            &[]
        };
        let redirects = Policy::custom(move |attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many redirects fetching release asset");
            }
            match trusted(attempt.url(), &base) {
                Ok(()) => attempt.follow(),
                Err(e) => attempt.error(format!("redirect rejected: {e}")),
            }
        });
        get(
            ctx,
            Get {
                url,
                user_agent: &self.user_agent,
                headers,
                timeout: Duration::from_secs(10),
                redirects,
                limit,
            },
        )
    }

    fn api(&self, ctx: Ctx, path: &str, limit: usize, missing: &str) -> Result<Vec<u8>> {
        let url = format!("{}/repos/{REPOSITORY}/releases{path}", self.base);
        let response = self
            .get(ctx, &url, true, limit)
            .context("release request failed")?;
        match response.status {
            200 => Ok(response.body),
            404 => fail!("{missing}"),
            403 | 429 => fail!("rate limited by GitHub"),
            status => fail!("GitHub release check received non-200 status {status}"),
        }
    }

    /// GitHub's latest regular release.
    pub fn latest(&self, ctx: Ctx) -> Result<Release> {
        let none = "no public releases found on repository";
        let body = self.api(ctx, "/latest", 512 * 1024, none)?;
        let mut release: Release = loose_json(&body).context("invalid release JSON from GitHub")?;
        if release.draft || release.prerelease {
            fail!("latest release is draft or prerelease");
        }
        release.version = Version::parse(&release.tag_name)
            .context(format!(
                "latest release tag {:?} is not valid semver",
                release.tag_name
            ))?
            .to_string();
        Ok(release)
    }

    /// The newest release `channel` offers.
    pub fn newest(&self, ctx: Ctx, channel: Channel) -> Result<Release> {
        if channel == Channel::Stable {
            return self.latest(ctx);
        }
        let none = "no public releases found on repository";
        let body = self.api(ctx, "?per_page=30", 4 * 1024 * 1024, none)?;
        let releases: Vec<Release> =
            loose_json(&body).context("invalid release list JSON from GitHub")?;
        newest_of(releases, channel).ok_or_else(|| {
            crate::util::Error::Message(
                "the development channel offers no qualified prerelease".into(),
            )
        })
    }

    /// One explicitly requested release. Drafts are never installable, and a
    /// prerelease only on the development channel.
    pub fn tagged(&self, ctx: Ctx, tag: &str, channel: Channel) -> Result<Release> {
        let tag = format!("v{}", crate::util::strip_v(tag));
        Version::parse(&tag).context(format!("release tag {tag:?} is not valid semver"))?;
        let path = format!("/tags/{tag}");
        let missing = format!("release {tag:?} not found on repository");
        let body = self.api(ctx, &path, 512 * 1024, &missing)?;
        let mut release: Release = loose_json(&body).context("invalid release JSON from GitHub")?;
        let name = &release.tag_name;
        if release.draft {
            fail!("requested release is a draft");
        }
        let version = if release.prerelease {
            if channel != Channel::Development {
                fail!(
                    "release {name} is a prerelease; select it explicitly with --channel development"
                );
            }
            release.eligible(Channel::Development).ok_or_else(|| {
                format!(
                    "prerelease {name} is not a qualified development release (version, flag or published assets do not match)"
                )
            })?
        } else {
            release.eligible(Channel::Stable).ok_or_else(|| {
                format!(
                    "release {name} is not a regular stable release (version and prerelease flag disagree)"
                )
            })?
        };
        release.version = version.to_string();
        Ok(release)
    }

    pub fn manifest(&self, ctx: Ctx, release: &Release) -> Result<Manifest> {
        let Some(asset) = release
            .assets
            .iter()
            .find(|a| a.name == PRERELEASE_ASSETS[0] && !a.browser_download_url.is_empty())
        else {
            fail!("release does not contain release-manifest.json asset");
        };
        let url = Url::parse(&asset.browser_download_url).context("invalid manifest asset URL")?;
        trusted(&url, &self.base).context("manifest asset URL refused")?;
        let response = self
            .get(ctx, url.as_str(), false, manifest::MAX_BYTES + 1)
            .context("failed downloading manifest")?;
        if response.status != 200 {
            fail!("manifest download returned status {}", response.status);
        }
        let manifest = manifest::decode(&response.body).context("failed decoding manifest")?;
        manifest
            .validate(&release.tag_name)
            .context("manifest validation failed")?;
        // A prerelease can never pose as a stable release, or the other way round.
        let expected = if release.prerelease {
            Channel::Development
        } else {
            Channel::Stable
        };
        if manifest.release_channel() != Some(expected) {
            fail!(
                "manifest channel {:?} does not match the GitHub release ({expected} expected)",
                manifest.channel
            );
        }
        Ok(manifest)
    }
}

fn newest_of(releases: Vec<Release>, channel: Channel) -> Option<Release> {
    let (version, mut release) = releases
        .into_iter()
        .filter_map(|r| Some((r.eligible(channel)?, r)))
        .reduce(|best, next| if next.0 > best.0 { next } else { best })?;
    release.version = version.to_string();
    Some(release)
}

/// HTTPS to GitHub. Loopback addresses count only while a test server is configured.
fn trusted(url: &Url, base: &str) -> Result {
    let host = url.host_str().unwrap_or("").to_lowercase();
    let local = host == "127.0.0.1" || host == "localhost";
    if url.scheme() != "https" && !local {
        fail!("only https is allowed (got {:?})", url.scheme());
    }
    let configured = Url::parse(base)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .unwrap_or_default();
    let test_server = configured != "api.github.com" && (host == configured || local);
    let github = host == "github.com"
        || host.ends_with(".github.com")
        || host.ends_with(".githubusercontent.com");
    if !github && !test_server {
        fail!("untrusted host {host:?}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool, assets: usize) -> Release {
        Release {
            tag_name: tag.into(),
            prerelease,
            assets: PRERELEASE_ASSETS[..assets]
                .iter()
                .map(|name| Asset {
                    name: (*name).into(),
                    ..Asset::default()
                })
                .collect(),
            ..Release::default()
        }
    }

    #[test]
    fn channels_offer_only_their_own_complete_releases() {
        let all = || {
            vec![
                release("v1.1.0", false, 6),
                release("v1.2.0-rc.2", true, 6),
                release("v1.2.0-rc.10", true, 6),
                release("v1.2.0-rc.11", true, 5),
                release("v1.3.0-rc.1", false, 6),
                release("v1.4.0", true, 6),
                Release {
                    draft: true,
                    ..release("v1.5.0-rc.1", true, 6)
                },
                release("apple-v0.7.0-48", false, 6),
            ]
        };
        let newest = |channel| newest_of(all(), channel).unwrap().version;
        assert_eq!(newest(Channel::Development), "1.2.0-rc.10");
        assert_eq!(newest(Channel::Stable), "1.1.0");
        assert!(newest_of(vec![], Channel::Development).is_none());
    }

    #[test]
    fn downloads_stay_on_github() {
        let check = |url: &str, base: &str| trusted(&Url::parse(url).unwrap(), base).is_ok();
        let github = "https://api.github.com";
        assert!(check("https://github.com/x", github));
        assert!(check("https://objects.githubusercontent.com/x", github));
        for bad in [
            "http://github.com/x",
            "https://evilgithub.com/x",
            "https://github.com.evil.test/x",
            "http://127.0.0.1/x",
        ] {
            assert!(!check(bad, github), "{bad}");
        }
        assert!(check("http://127.0.0.1:9/x", "http://127.0.0.1:8"));
        assert!(!check("https://evil.test/x", "http://127.0.0.1:8"));
    }
}
