use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use bullet_platform::authenticode::SignatureError;
use tracing::{debug, warn};

use crate::error::InjectError;

pub const NATIVE_PUBLISHER: Option<&str> = option_env!("BULLET_NATIVE_PUBLISHER");

static UNPINNED_WARNED: AtomicBool = AtomicBool::new(false);

pub fn verify_native_file(path: &Path) -> Result<(), InjectError> {
    let Some(expected) = NATIVE_PUBLISHER.filter(|p| !p.is_empty()) else {
        if UNPINNED_WARNED.swap(true, Ordering::Relaxed) {
            debug!(path = %path.display(), "Native engine signature not checked: no publisher pinned");
        } else {
            warn!(path = %path.display(), "This build pins no publisher for the native engine; its signature is not checked");
        }
        return Ok(());
    };
    let started = std::time::Instant::now();
    let verdict = judge_native(expected, bullet_platform::authenticode::signer(path));
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match &verdict {
        Ok(()) => debug!(path = %path.display(), elapsed_ms, "Native engine signature verified"),
        Err(reason) => {
            warn!(path = %path.display(), reason = %reason, elapsed_ms, "Native engine file is not trusted")
        }
    }
    verdict.map_err(|reason| InjectError::UntrustedInjector {
        path: path.display().to_string(),
        reason,
    })
}

fn judge_native(expected: &str, signature: Result<String, SignatureError>) -> Result<(), String> {
    match signature {
        Ok(publisher) if publisher == expected => Ok(()),
        Ok(publisher) => Err(format!("signed by {publisher}, not by {expected}")),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests;
