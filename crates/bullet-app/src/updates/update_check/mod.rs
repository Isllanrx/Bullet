use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;

use bullet_core::phase::GamePhase;
use bullet_core::state::StateReceiver;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::self_update::{Offer, ReleaseAsset};

pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

const USER_AGENT: &str = concat!("Bullet/", env!("CARGO_PKG_VERSION"), " (update check)");
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(15);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const NETWORK_RETRY: Duration = Duration::from_secs(15 * 60);
const BUSY_RETRY: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const NOTIFIED_FILE: &str = "update_notified.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    #[must_use]
    pub fn parse(tag: &str) -> Option<Self> {
        let raw = tag.trim();
        let raw = raw
            .strip_prefix('v')
            .or_else(|| raw.strip_prefix('V'))
            .unwrap_or(raw);
        let mut parts = raw.split('.');
        let mut next = |required: bool| match parts.next() {
            Some(part) if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) => {
                part.parse::<u64>().ok()
            }
            None if !required => Some(0),
            _ => None,
        };
        let major = next(true)?;
        let minor = next(true)?;
        let patch = next(false)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    #[must_use]
    pub fn current() -> Option<Self> {
        Self::parse(env!("CARGO_PKG_VERSION"))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.patch == 0 {
            write!(f, "{}.{}", self.major, self.minor)
        } else {
            write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
        }
    }
}

#[derive(Debug, Deserialize)]
struct LatestRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

pub fn newer_release(current: Version, body: &str) -> Result<Option<Offer>, String> {
    let release: LatestRelease =
        serde_json::from_str(body).map_err(|e| format!("unreadable release data: {e}"))?;
    if release.draft || release.prerelease {
        debug!(tag = %release.tag_name, draft = release.draft, prerelease = release.prerelease, "The latest release is a draft or pre-release; not offered");
        return Ok(None);
    }
    let latest = Version::parse(&release.tag_name)
        .ok_or_else(|| format!("release tag '{}' is not a version", release.tag_name))?;
    Ok((latest > current).then_some(Offer {
        version: latest,
        assets: release.assets,
    }))
}

#[must_use]
pub fn latest_release_api() -> String {
    let repo = REPOSITORY.trim_end_matches('/');
    let path = repo.strip_prefix("https://github.com/").unwrap_or(repo);
    format!("https://api.github.com/repos/{path}/releases/latest")
}

#[must_use]
pub fn release_page() -> String {
    format!("{}/releases/latest", REPOSITORY.trim_end_matches('/'))
}

#[must_use]
pub fn is_enabled(env_value: Option<&str>) -> bool {
    !matches!(
        env_value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

#[must_use]
pub fn is_busy(phase: GamePhase) -> bool {
    matches!(
        phase,
        GamePhase::ReadyCheck
            | GamePhase::ChampSelect
            | GamePhase::Finalization
            | GamePhase::GameStart
            | GamePhase::InProgress
            | GamePhase::Reconnect
    )
}

#[derive(Debug, Clone, Default)]
pub struct UpdateNotice(Arc<Mutex<Option<Version>>>);

impl UpdateNotice {
    #[must_use]
    pub fn available(&self) -> Option<Version> {
        self.0.lock().map(|slot| *slot).unwrap_or_else(|e| {
            debug!(error = %e, "Update notice lock poisoned; no update is shown");
            None
        })
    }

    fn set(&self, version: Version) {
        match self.0.lock() {
            Ok(mut slot) => *slot = Some(version),
            Err(e) => {
                warn!(error = %e, version = %version, "Update notice lock poisoned; the update is not shown")
            }
        }
    }
}

#[must_use]
pub fn already_notified(state_dir: &Path, version: Version) -> bool {
    match std::fs::read_to_string(state_dir.join(NOTIFIED_FILE)) {
        Ok(saved) => saved.trim() == version.to_string(),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                warn!(error = %e, "Could not read the update notice record; the notice may repeat");
            }
            false
        }
    }
}

pub fn remember_notified(state_dir: &Path, version: Version) {
    if let Err(e) = bullet_platform::fs::atomic_write(
        &state_dir.join(NOTIFIED_FILE),
        version.to_string().as_bytes(),
        false,
    ) {
        warn!(error = %e, version = %version, "Could not record the update notice; it may be shown again next launch");
    }
}

pub struct UpdateCheck {
    pub state_dir: PathBuf,
    pub notice: UpdateNotice,
    pub notify: Box<dyn Fn(Offer) -> BoxFuture<'static, ()> + Send>,
}

enum CheckError {
    Network(String),
    Format(String),
}

async fn fetch_latest(
    client: &reqwest::Client,
    current: Version,
) -> Result<Option<Offer>, CheckError> {
    let response = client
        .get(latest_release_api())
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| CheckError::Network(e.to_string()))?;
    if !response.status().is_success() {
        return Err(CheckError::Network(format!(
            "GitHub answered HTTP {} for {}",
            response.status(),
            latest_release_api()
        )));
    }
    let body = response
        .text()
        .await
        .map_err(|e| CheckError::Network(e.to_string()))?;
    newer_release(current, &body).map_err(CheckError::Format)
}

async fn pause(token: &CancellationToken, duration: Duration) -> bool {
    tokio::select! {
        _ = token.cancelled() => false,
        () = tokio::time::sleep(duration) => true,
    }
}

pub async fn run(check: UpdateCheck, state_rx: StateReceiver, token: CancellationToken) {
    let Some(current) = Version::current() else {
        warn!("Update check off: the running version could not be read");
        return;
    };
    let client = match reqwest::Client::builder().timeout(REQUEST_TIMEOUT).build() {
        Ok(client) => client,
        Err(e) => {
            warn!(error = %e, "Update check off: the HTTP client could not be created");
            return;
        }
    };
    if !pause(&token, FIRST_CHECK_DELAY).await {
        return;
    }
    crate::self_update::clear_staging(&check.state_dir);
    let mut format_warned: Option<String> = None;
    let mut network_failing = false;
    loop {
        let mut wait = CHECK_INTERVAL;
        match fetch_latest(&client, current).await {
            Ok(Some(offer)) => {
                network_failing = false;
                let latest = offer.version;
                if check.notice.available() != Some(latest) {
                    info!(current = %current, latest = %latest, "A newer Bullet release is available");
                    check.notice.set(latest);
                }
                if !already_notified(&check.state_dir, latest) {
                    while is_busy(state_rx.borrow().phase) {
                        if !pause(&token, BUSY_RETRY).await {
                            return;
                        }
                    }
                    (check.notify)(offer).await;
                    if token.is_cancelled() {
                        return;
                    }
                }
            }
            Ok(None) => {
                network_failing = false;
                debug!(current = %current, "Bullet is up to date");
            }
            Err(CheckError::Network(e)) => {
                if network_failing {
                    debug!(error = %e, "Update check still cannot reach GitHub");
                } else {
                    warn!(error = %e, retry_min = NETWORK_RETRY.as_secs() / 60, "Update check cannot reach GitHub; trying again soon");
                    network_failing = true;
                }
                wait = NETWORK_RETRY;
            }
            Err(CheckError::Format(e)) => {
                if format_warned.as_deref() != Some(e.as_str()) {
                    warn!(error = %e, "Update check cannot read GitHub's latest release; updates will not be offered until this changes");
                    format_warned = Some(e);
                }
            }
        }
        if !pause(&token, wait).await {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
