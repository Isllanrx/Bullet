use super::*;

pub(super) fn log_end(key: ArmKey, end: &WarmEnd, elapsed: Duration) {
    let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let (champ_id, entry_id) = (key.champ_id, key.entry_id);
    match end {
        WarmEnd::Done(report) => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            entries = report.entries,
            placed = report.placed,
            hits = report.hits,
            misses = report.misses,
            own_ms = report.own_ms,
            reused = report.reused,
            kept = report.kept,
            staged = report.staged,
            learned = report.learned,
            outcome = "done",
            "Pick warm-up finished; the arm for this skin reuses its plan and its prepared game files"
        ),
        WarmEnd::Cancelled { started: true } => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            outcome = "cancelled",
            "Pick warm-up stopped: the selection changed or the real arm started"
        ),
        WarmEnd::Cancelled { started: false } => debug!(
            champ_id,
            entry_id = ?entry_id,
            "Pick warm-up dropped during its debounce"
        ),
        WarmEnd::Skipped(reason @ "already_warmed") => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            reason,
            outcome = "skipped",
            "Pick warm-up skipped"
        ),
        WarmEnd::Skipped(reason) => debug!(
            champ_id,
            entry_id = ?entry_id,
            reason,
            "Pick warm-up not needed"
        ),
        WarmEnd::Failed(error) => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            error = %error,
            outcome = "failed",
            "Pick warm-up failed; the arm computes the payloads itself"
        ),
    }
}
