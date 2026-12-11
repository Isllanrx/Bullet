use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use bullet_platform::fs::{ExtractLimits, atomic_write, validate_archive_path};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{info, warn};

mod download;
mod manifest;

use download::{TodoFile, download_missing};
use manifest::{MANIFEST_COPY, Manifest, compute_blob_sha, fetch_manifest};

pub(crate) const APP_USER_AGENT: &str = concat!(
    "Bullet/",
    env!("CARGO_PKG_VERSION"),
    " (League of Legends skin manager)"
);

pub const VERSION_FILE_NAME: &str = ".skin_version";
pub const STATE_FILE_NAME: &str = ".skin_sync_state.json";
const VERIFY_WORKERS: usize = 8;

#[derive(Debug, Error)]
pub enum SkinSyncError {
    #[error("Network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Zip extraction error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("Platform filesystem error: {0}")]
    Platform(#[from] bullet_platform::error::PlatformError),

    #[error("Invalid repository response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkinSyncResult {
    UpToDate { sha: String },
    Updated { sha: String, files_extracted: usize },
    Skipped { reason: String },
}

#[derive(Debug, Clone)]
pub struct SkinSyncConfig {
    pub api_base: String,
    pub zip_url: String,
    pub manifest_url: String,
    pub raw_base: String,
    pub tree_url: String,
    pub timeout: Duration,
}

impl SkinSyncConfig {
    #[must_use]
    pub fn from_env_value(value: Option<&str>) -> Option<Self> {
        let (owner, repo) = value?.trim().split_once('/')?;
        let valid = |part: &str| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        if !valid(owner) || !valid(repo) {
            return None;
        }
        Some(Self {
            api_base: format!("https://api.github.com/repos/{owner}/{repo}"),
            zip_url: format!("https://github.com/{owner}/{repo}/archive/refs/heads/main.zip"),
            manifest_url: format!(
                "https://raw.githubusercontent.com/{owner}/{repo}/manifest/manifest.json"
            ),
            raw_base: format!("https://raw.githubusercontent.com/{owner}/{repo}"),
            tree_url: format!(
                "https://api.github.com/repos/{owner}/{repo}/git/trees/main?recursive=1"
            ),
            timeout: Duration::from_secs(30),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct FileRecord(pub String, pub u64, pub u128);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct SyncState {
    #[serde(default)]
    pub files: BTreeMap<String, FileRecord>,
    #[serde(default)]
    pub completed_files: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub complete: Option<bool>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub manifest_etag: Option<String>,
}

pub(super) fn file_mtime_ns(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn load_sync_state(path: &Path) -> SyncState {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<SyncState>(&s).ok())
        .unwrap_or_default()
}

pub(super) fn save_sync_state(path: &Path, state: &SyncState) {
    if let Ok(bytes) = serde_json::to_vec(state)
        && let Err(e) = atomic_write(path, &bytes, false)
    {
        warn!(error = %e, "Could not save the skin sync state");
    }
}

pub fn dir_has_skins(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    std::fs::read_dir(dir)
        .map(|mut entries| {
            entries.any(|e| {
                e.ok()
                    .is_some_and(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            })
        })
        .unwrap_or(false)
}

#[must_use]
pub fn get_local_sha(library_dir: &Path) -> Option<String> {
    let version_file = library_dir.join(VERSION_FILE_NAME);
    std::fs::read_to_string(version_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn save_local_sha(library_dir: &Path, sha: &str) -> Result<(), SkinSyncError> {
    let version_file = library_dir.join(VERSION_FILE_NAME);
    atomic_write(&version_file, sha.as_bytes(), false)?;
    Ok(())
}

fn resolve_repo_path(library_dir: &Path, repo_path: &str) -> Option<PathBuf> {
    let rel = repo_path.strip_prefix("skins/")?;
    let validated = validate_archive_path(Path::new(rel)).ok()?;
    Some(library_dir.join(validated))
}

struct DiskScan {
    files: HashMap<String, (u64, u128)>,
    empty_dirs: Vec<PathBuf>,
}

fn norm_key(path: &Path) -> String {
    path.to_string_lossy().to_ascii_lowercase()
}

fn scan_disk(root: &Path) -> DiskScan {
    let mut files = HashMap::new();
    let mut empty_dirs = Vec::new();
    if !root.is_dir() {
        return DiskScan { files, empty_dirs };
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&folder) else {
            continue;
        };
        let entries: Vec<_> = rd.flatten().collect();
        let mut non_temp = 0usize;
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".tmp-") {
                let _ = std::fs::remove_file(&path); // ignore-ok: sweep partial temporary download left by a killed sync
                continue;
            }
            if folder == root && name.starts_with('.') {
                continue;
            }
            non_temp += 1;
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                files.insert(norm_key(&path), (meta.len(), file_mtime_ns(&meta)));
            }
        }
        if non_temp == 0 && folder != root {
            empty_dirs.push(folder);
        }
    }
    DiskScan { files, empty_dirs }
}

fn plan_downloads(
    library_dir: &Path,
    manifest: &Manifest,
    state: &mut SyncState,
    on_disk: &HashMap<String, (u64, u128)>,
) -> Vec<TodoFile> {
    let mut todo = Vec::new();
    let mut to_hash = Vec::new();

    for (repo_path, (sha, size)) in &manifest.files {
        let Some(local_path) = resolve_repo_path(library_dir, repo_path) else {
            continue;
        };
        let key = norm_key(&local_path);
        let Some(&(disk_size, disk_mtime)) = on_disk.get(&key) else {
            todo.push(TodoFile {
                repo_path: repo_path.clone(),
                local_path,
                sha: sha.clone(),
                size: *size,
            });
            continue;
        };
        if let Some(rec) = state.files.get(repo_path)
            && rec.0 == *sha
            && rec.1 == disk_size
            && rec.2 == disk_mtime
        {
            continue;
        }
        if disk_size != *size {
            todo.push(TodoFile {
                repo_path: repo_path.clone(),
                local_path,
                sha: sha.clone(),
                size: *size,
            });
        } else {
            to_hash.push((
                repo_path.clone(),
                local_path,
                sha.clone(),
                *size,
                disk_mtime,
            ));
        }
    }

    if !to_hash.is_empty() {
        let total = to_hash.len();
        let workers = VERIFY_WORKERS.min(total);
        let chunk_size = total.div_ceil(workers);
        let mut results = Vec::with_capacity(total);
        std::thread::scope(|s| {
            let handles: Vec<_> = to_hash
                .chunks(chunk_size)
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|(repo_path, local_path, sha, size, mtime)| {
                                let matched =
                                    compute_blob_sha(local_path).is_ok_and(|got| got == *sha);
                                (
                                    repo_path.clone(),
                                    local_path.clone(),
                                    sha.clone(),
                                    *size,
                                    *mtime,
                                    matched,
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            for handle in handles {
                if let Ok(part) = handle.join() {
                    results.extend(part);
                }
            }
        });
        for (repo_path, local_path, sha, size, mtime, matched) in results {
            if matched {
                state.files.insert(repo_path, FileRecord(sha, size, mtime));
            } else {
                todo.push(TodoFile {
                    repo_path,
                    local_path,
                    sha,
                    size,
                });
            }
        }
    }
    todo
}

fn finish_sync(
    library_dir: &Path,
    manifest: &Manifest,
    state: &mut SyncState,
    empty_dirs: Vec<PathBuf>,
) -> usize {
    let expected: HashSet<String> = manifest
        .files
        .keys()
        .map(|p| p.to_ascii_lowercase())
        .collect();
    let mut completed: BTreeMap<String, String> = manifest
        .files
        .iter()
        .map(|(p, (sha, _))| (p.clone(), sha.clone()))
        .collect();

    let mut candidates: BTreeMap<String, String> = state
        .files
        .iter()
        .map(|(p, rec)| (p.clone(), rec.0.clone()))
        .collect();
    if let Some(prev_completed) = state.completed_files.as_ref() {
        for (p, sha) in prev_completed {
            candidates.insert(p.clone(), sha.clone());
        }
    } else if state.complete == Some(true) {
        for (p, rec) in &state.files {
            candidates.insert(p.clone(), rec.0.clone());
        }
    }

    let mut removed = 0usize;
    for (repo_path, sha) in candidates {
        if expected.contains(&repo_path.to_ascii_lowercase()) {
            continue;
        }
        let Some(local) = resolve_repo_path(library_dir, &repo_path) else {
            continue;
        };
        if let Ok(meta) = std::fs::symlink_metadata(&local)
            && meta.file_type().is_symlink()
        {
            continue;
        }
        if !local.is_file() || compute_blob_sha(&local).ok().as_deref() != Some(sha.as_str()) {
            continue;
        }
        if std::fs::remove_file(&local).is_err() {
            completed.insert(repo_path, sha);
            continue;
        }
        removed += 1;
        let mut cursor = local.parent();
        while let Some(folder) = cursor {
            if folder == library_dir || std::fs::remove_dir(folder).is_err() {
                break;
            }
            cursor = folder.parent();
        }
    }

    for mut folder in empty_dirs {
        while folder != library_dir && std::fs::remove_dir(&folder).is_ok() {
            let Some(parent) = folder.parent() else {
                break;
            };
            folder = parent.to_path_buf();
        }
    }

    state
        .files
        .retain(|p, _| expected.contains(&p.to_ascii_lowercase()));
    state.completed_files = Some(completed);
    state.complete = Some(true);
    state.commit = manifest.commit.clone();
    state.manifest_etag = manifest.etag.clone();
    removed
}

pub async fn sync_skin_library(
    library_dir: &Path,
    config: &SkinSyncConfig,
    force: bool,
) -> Result<SkinSyncResult, SkinSyncError> {
    let client = reqwest::Client::builder().timeout(config.timeout).build()?;
    let has_skins = dir_has_skins(library_dir);
    let local_sha = get_local_sha(library_dir);
    let state_path = library_dir.join(STATE_FILE_NAME);
    let manifest_copy_path = library_dir.join(MANIFEST_COPY);
    let mut state = load_sync_state(&state_path);

    let etag_for_req = (!force).then(|| state.manifest_etag.clone()).flatten();
    let Some(manifest) = fetch_manifest(
        &client,
        config,
        etag_for_req.as_deref(),
        &manifest_copy_path,
    )
    .await
    else {
        if has_skins {
            return Ok(SkinSyncResult::Skipped {
                reason: "manifest unavailable; keeping existing library".to_owned(),
            });
        }
        return Err(SkinSyncError::InvalidResponse(
            "skin manifest and repository listing unavailable".to_owned(),
        ));
    };

    let sha_label = manifest
        .commit
        .clone()
        .unwrap_or_else(|| "tree-main".to_owned());

    if !force
        && has_skins
        && state.complete == Some(true)
        && local_sha.as_deref() == Some(sha_label.as_str())
    {
        return Ok(SkinSyncResult::UpToDate { sha: sha_label });
    }

    let lib_for_scan = library_dir.to_path_buf();
    let manifest_for_plan = manifest.clone();
    let mut state_for_plan = state.clone();
    let (todo, empty_dirs, state_after_plan) = tokio::task::spawn_blocking(move || {
        let scan = scan_disk(&lib_for_scan);
        let todo = plan_downloads(
            &lib_for_scan,
            &manifest_for_plan,
            &mut state_for_plan,
            &scan.files,
        );
        (todo, scan.empty_dirs, state_for_plan)
    })
    .await
    .map_err(|e| SkinSyncError::Io(std::io::Error::other(e)))?;
    state = state_after_plan;

    let report = download_missing(
        &client,
        &config.raw_base,
        &manifest,
        &mut state,
        &state_path,
        todo,
    )
    .await;

    if report.complete {
        let lib_for_finish = library_dir.to_path_buf();
        let manifest_for_finish = manifest.clone();
        let mut state_for_finish = state.clone();
        let (removed, finished_state) = tokio::task::spawn_blocking(move || {
            let removed = finish_sync(
                &lib_for_finish,
                &manifest_for_finish,
                &mut state_for_finish,
                empty_dirs,
            );
            (removed, state_for_finish)
        })
        .await
        .map_err(|e| SkinSyncError::Io(std::io::Error::other(e)))?;
        state = finished_state;
        save_sync_state(&state_path, &state);
        if let Err(e) = save_local_sha(library_dir, &sha_label) {
            warn!(error = %e, "The skin library version could not be saved");
        }
        info!(
            downloaded = report.downloaded,
            removed,
            sha = %sha_label,
            "Skin library sync complete"
        );
        Ok(SkinSyncResult::Updated {
            sha: sha_label,
            files_extracted: report.downloaded,
        })
    } else {
        state.complete = Some(false);
        save_sync_state(&state_path, &state);
        if has_skins {
            Ok(SkinSyncResult::Skipped {
                reason: format!(
                    "incomplete sync ({} pending, {} failed); existing library retained",
                    report.pending.len(),
                    report.failed
                ),
            })
        } else {
            Err(SkinSyncError::InvalidResponse(format!(
                "skin sync incomplete ({} pending, {} failed)",
                report.pending.len(),
                report.failed
            )))
        }
    }
}

pub fn check_extract_limits_stub() -> ExtractLimits {
    ExtractLimits::default()
}

#[cfg(test)]
mod tests;
