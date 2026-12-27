pub mod budget;

#[cfg(test)]
mod tests;

use budget::{PrefetchEntry, budget_bytes, reverse_for_standby_fifo, select_within_budget};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tracing::{debug, info};

const READ_CHUNK_BYTES: usize = 512 * 1024;
const SMALL_READ_CHUNK_BYTES: usize = 256 * 1024;
const SMALL_BUDGET_THRESHOLD: u64 = 1024 * 1024 * 1024;
const IO_YIELD_BETWEEN_CHUNKS: std::time::Duration = std::time::Duration::from_millis(16);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrefetchTarget {
    pub map_id: Option<u32>,
    pub champion_alias: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefetchReport {
    pub files: usize,
    pub bytes: u64,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub failed_files: usize,
}

pub struct WadPrefetcher {
    cancel: Arc<AtomicBool>,
    last_key: Option<(PathBuf, PrefetchTarget)>,
    last_pick: Option<(u32, Option<u32>)>,
}

impl Default for WadPrefetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WadPrefetcher {
    #[must_use]
    pub fn new() -> Self {
        Self {
            cancel: Arc::new(AtomicBool::new(false)),
            last_key: None,
            last_pick: None,
        }
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.last_key = None;
        self.last_pick = None;
    }

    #[must_use]
    pub fn follows(&self, champion_id: u32, map_id: Option<u32>) -> bool {
        self.last_pick == Some((champion_id, map_id))
    }

    pub fn followed(&mut self, champion_id: u32, map_id: Option<u32>) {
        self.last_pick = Some((champion_id, map_id));
    }

    pub fn warm_for(&mut self, game_dir: &Path, target: PrefetchTarget) {
        if !game_dir.is_dir() {
            return;
        }
        let key = (game_dir.to_path_buf(), target.clone());
        if self.last_key.as_ref() == Some(&key) {
            return;
        }
        self.cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        self.last_key = Some(key);

        let dir = game_dir.to_path_buf();
        let spawn = std::thread::Builder::new()
            .name("bullet-wad-prefetch".to_owned())
            .spawn(move || {
                let _background = bullet_platform::process::BackgroundThread::enter();
                let Some(mem) = bullet_platform::memory::system_memory() else {
                    info!("System memory unavailable; skipping WAD pre-warming");
                    return;
                };
                let budget = budget_bytes(mem.total_gb(), mem.avail_gb());
                if budget == 0 {
                    info!(
                        total_gb = format_args!("{:.1}", mem.total_gb()),
                        avail_gb = format_args!("{:.1}", mem.avail_gb()),
                        "Available RAM below safety reserve; skipping WAD pre-warming"
                    );
                    return;
                }
                let planned = uncovered(plan_files(&dir, &target));
                let selected = select_within_budget(planned, budget);
                let ordered = reverse_for_standby_fifo(selected);
                if ordered.is_empty() {
                    info!(map_id = ?target.map_id, "No game file to pre-warm; skipping WAD pre-warming");
                    return;
                }
                info!(
                    planned_files = ordered.len(),
                    mib = ordered.iter().map(|e| e.size).sum::<u64>() / (1024 * 1024),
                    budget_mib = budget / (1024 * 1024),
                    avail_gb = format_args!("{:.1}", mem.avail_gb()),
                    map_id = ?target.map_id,
                    "WAD pre-warming started"
                );
                let chunk_size = if budget < SMALL_BUDGET_THRESHOLD {
                    SMALL_READ_CHUNK_BYTES
                } else {
                    READ_CHUNK_BYTES
                };
                let report = warm_entries(&ordered, chunk_size, &cancel);
                info!(
                    files = report.files,
                    mib = report.bytes / (1024 * 1024),
                    elapsed_ms = report.elapsed_ms,
                    cancelled = report.cancelled,
                    failed_files = report.failed_files,
                    map_id = ?target.map_id,
                    champion = ?target.champion_alias,
                    "OS page-cache WAD pre-warming finished"
                );
            });
        if let Err(e) = spawn {
            debug!(error = %e, "Could not spawn WAD pre-warming thread");
        }
    }
}

impl Drop for WadPrefetcher {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

fn push_file(out: &mut Vec<PrefetchEntry>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if !path.is_file() || !seen.insert(path.clone()) {
        return;
    }
    if let Ok(meta) = std::fs::metadata(&path)
        && meta.len() > 0
    {
        out.push(PrefetchEntry {
            path,
            size: meta.len(),
        });
    }
}

fn push_matching_in_dir(
    out: &mut Vec<PrefetchEntry>,
    seen: &mut HashSet<PathBuf>,
    dir: &Path,
    predicate: impl Fn(&str) -> bool,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(&predicate)
        })
        .collect();
    paths.sort();
    for path in paths {
        push_file(out, seen, path);
    }
}

fn map_wad_stem(map_id: Option<u32>) -> &'static str {
    match map_id {
        Some(12) => "map12",
        Some(21) => "map21",
        Some(22) => "map22",
        Some(30) => "map30",
        Some(33) => "map33",
        Some(35) => "map35",
        Some(453) => "map453",
        _ => "map11",
    }
}

#[must_use]
pub fn uncovered(entries: Vec<PrefetchEntry>) -> Vec<PrefetchEntry> {
    entries
        .into_iter()
        .filter(|entry| !crate::full_load::covered(&entry.path, entry.size))
        .collect()
}

#[must_use]
pub fn plan_files(game_dir: &Path, target: &PrefetchTarget) -> Vec<PrefetchEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let final_dir = game_dir.join("DATA").join("FINAL");

    push_matching_in_dir(&mut out, &mut seen, &final_dir, |name| {
        let lower = name.to_ascii_lowercase();
        lower.starts_with("shader") && lower.ends_with(".wad.client")
    });
    push_matching_in_dir(&mut out, &mut seen, &final_dir.join("Shaders"), |_| true);

    push_file(&mut out, &mut seen, game_dir.join("League of Legends.exe"));
    push_matching_in_dir(&mut out, &mut seen, game_dir, |name| {
        name.to_ascii_lowercase().ends_with(".dll")
    });

    push_file(
        &mut out,
        &mut seen,
        final_dir.join("Bootstrap.windows.wad.client"),
    );
    push_file(&mut out, &mut seen, final_dir.join("DATA.wad.client"));
    push_file(&mut out, &mut seen, final_dir.join("Scripts.wad.client"));
    push_file(&mut out, &mut seen, final_dir.join("UI.wad.client"));
    push_matching_in_dir(&mut out, &mut seen, &final_dir.join("Localized"), |name| {
        let lower = name.to_ascii_lowercase();
        lower.starts_with("global.") && lower.ends_with(".wad.client")
    });

    let shipping = final_dir.join("Maps").join("Shipping");
    push_file(&mut out, &mut seen, shipping.join("Common.wad.client"));
    let stem = map_wad_stem(target.map_id);
    push_matching_in_dir(&mut out, &mut seen, &shipping, |name| {
        let lower = name.to_ascii_lowercase();
        (lower == format!("{stem}.wad.client") || lower.starts_with(&format!("{stem}.")))
            && lower.ends_with(".wad.client")
    });
    if target.map_id == Some(22) {
        push_file(&mut out, &mut seen, final_dir.join("Companions.wad.client"));
        push_file(&mut out, &mut seen, final_dir.join("TFTCommon.wad.client"));
    }

    push_file(&mut out, &mut seen, final_dir.join("Global.wad.client"));

    if let Some(alias) = target.champion_alias.as_deref().filter(|s| !s.is_empty()) {
        let prefix = alias.to_ascii_lowercase();
        push_matching_in_dir(&mut out, &mut seen, &final_dir.join("Champions"), |name| {
            let lower = name.to_ascii_lowercase();
            (lower == format!("{prefix}.wad.client") || lower.starts_with(&format!("{prefix}.")))
                && lower.ends_with(".wad.client")
        });
    }

    out
}

pub fn warm_entries(
    entries: &[PrefetchEntry],
    chunk_size: usize,
    cancel: &AtomicBool,
) -> PrefetchReport {
    let started = Instant::now();
    let buf_len = chunk_size.max(64 * 1024);
    let mut buf = vec![0u8; buf_len];
    let mut files = 0usize;
    let mut bytes = 0u64;
    let mut cancelled = false;
    let mut failed_files = 0usize;

    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let Ok(mut file) = File::open(&entry.path) else {
            failed_files += 1;
            continue;
        };
        let mut read_any = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    read_any = true;
                    bytes = bytes.saturating_add(n as u64);
                    if !cancel.load(Ordering::Relaxed) {
                        std::thread::sleep(IO_YIELD_BETWEEN_CHUNKS);
                    }
                }
                Err(_) => {
                    failed_files += 1;
                    break;
                }
            }
        }
        if read_any {
            files += 1;
        }
        if cancelled {
            break;
        }
    }

    PrefetchReport {
        files,
        bytes,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        cancelled,
        failed_files,
    }
}
