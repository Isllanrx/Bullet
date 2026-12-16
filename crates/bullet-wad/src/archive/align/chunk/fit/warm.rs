use super::Attempt;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tracing::debug;

pub(super) type SlotKey = (usize, usize, u64);

pub(super) const MAX_WARM: usize = 65_536;

#[derive(Default)]
struct Warm {
    levels: HashMap<SlotKey, Attempt>,
    file: Option<PathBuf>,
    save_failed: bool,
}

static WARM: OnceLock<Mutex<Warm>> = OnceLock::new();

fn warm() -> &'static Mutex<Warm> {
    WARM.get_or_init(|| Mutex::new(Warm::default()))
}

fn line(key: SlotKey, attempt: Attempt) -> String {
    format!(
        "{} {} {:016x} {} {}\n",
        key.0, key.1, key.2, attempt.level, attempt.window_log
    )
}

fn parse(line: &str) -> Option<(SlotKey, Attempt)> {
    let mut parts = line.split_ascii_whitespace();
    let csz = parts.next()?.parse().ok()?;
    let usz = parts.next()?.parse().ok()?;
    let checksum = u64::from_str_radix(parts.next()?, 16).ok()?;
    let level: i32 = parts.next()?.parse().ok()?;
    let window_log: u32 = parts.next()?.parse().ok()?;
    let valid = (1..=22).contains(&level) && (window_log == 0 || (10..=31).contains(&window_log));
    (valid && parts.next().is_none())
        .then_some(((csz, usz, checksum), Attempt { level, window_log }))
}

pub(super) fn read_levels(path: &Path) -> HashMap<SlotKey, Attempt> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines = 0usize;
    let mut levels = HashMap::new();
    for row in text.lines().rev() {
        lines += 1;
        if let Some((key, attempt)) = parse(row)
            && levels.len() < MAX_WARM
        {
            levels.entry(key).or_insert(attempt);
        }
    }
    if lines > levels.len().saturating_mul(2) + 64 || lines > MAX_WARM {
        let compact: String = levels.iter().map(|(k, a)| line(*k, *a)).collect();
        let tmp = path.with_extension("tmp");
        let rewritten = std::fs::write(&tmp, compact).and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = rewritten {
            debug!(path = %path.display(), error = %e, "Warm zstd level file not compacted");
        }
    }
    debug!(path = %path.display(), slots = levels.len(), lines, "Warm zstd levels loaded");
    levels
}

pub(super) fn merge_bounded(into: &mut HashMap<SlotKey, Attempt>, from: HashMap<SlotKey, Attempt>) {
    for (key, attempt) in from {
        if into.len() >= MAX_WARM {
            break;
        }
        into.entry(key).or_insert(attempt);
    }
}

pub(in crate::archive::align::chunk) fn load_warm_levels(path: &Path) {
    let levels = read_levels(path);
    if let Ok(mut state) = warm().lock() {
        merge_bounded(&mut state.levels, levels);
        state.file = Some(path.to_path_buf());
    }
}

pub(super) fn warm_attempt(key: SlotKey) -> Option<Attempt> {
    warm().lock().ok()?.levels.get(&key).copied()
}

pub(super) fn remember_warm(key: SlotKey, attempt: Attempt) {
    let Ok(mut state) = warm().lock() else {
        return;
    };
    if state.levels.len() >= MAX_WARM && !state.levels.contains_key(&key) {
        state.levels.clear();
    }
    if state.levels.insert(key, attempt) == Some(attempt) {
        return;
    }
    let Some(file) = state.file.clone() else {
        return;
    };
    drop(state);
    let appended = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut f| f.write_all(line(key, attempt).as_bytes()));
    let was_failing = warm()
        .lock()
        .is_ok_and(|mut state| std::mem::replace(&mut state.save_failed, appended.is_err()));
    if let Err(e) = appended
        && !was_failing
    {
        debug!(path = %file.display(), error = %e, "Warm zstd levels not saved; the next start climbs the ladder for these slots, and later failures are not logged until a save succeeds");
    }
}
