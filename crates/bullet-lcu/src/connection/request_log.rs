use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use tracing::{trace, warn};

const SLOW_REQUEST_MS: u64 = 2000;
const ERROR_CODE_CHARS: usize = 64;
const MAX_REPORTED: usize = 256;

static REPORTED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(crate) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn failure_kind(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_decode() || error.is_body() {
        "body"
    } else {
        "request"
    }
}

fn first_in(reported: &mut BTreeSet<String>, key: String) -> bool {
    if reported.len() >= MAX_REPORTED {
        reported.clear();
    }
    reported.insert(key)
}

pub(crate) fn first_failure(path: &str, kind: &str) -> bool {
    let mut reported = REPORTED.lock().unwrap_or_else(PoisonError::into_inner);
    first_in(&mut reported, format!("{path}|{kind}"))
}

fn forget_in(reported: &mut BTreeSet<String>, path: &str) {
    if reported.is_empty() {
        return;
    }
    let prefix = format!("{path}|");
    reported.retain(|key| !key.starts_with(&prefix));
}

pub(crate) fn answered(method: &str, path: &str, status: u16, started: Instant) {
    forget_in(
        &mut REPORTED.lock().unwrap_or_else(PoisonError::into_inner),
        path,
    );
    let elapsed_ms = elapsed_ms(started);
    if elapsed_ms > SLOW_REQUEST_MS {
        warn!(method, path, status, elapsed_ms, "Slow LCU request");
    } else {
        trace!(method, path, status, elapsed_ms, "LCU request answered");
    }
}

pub(crate) struct ErrorBody {
    error_code: Option<String>,
    http_status: Option<u64>,
    len: usize,
    unreadable: Option<&'static str>,
}

impl ErrorBody {
    fn parse(text: &str) -> Self {
        let value = serde_json::from_str::<serde_json::Value>(text).ok();
        let field = |name: &str| value.as_ref().and_then(|value| value.get(name));
        let error_code = field("errorCode")
            .and_then(serde_json::Value::as_str)
            .map(|code| {
                code.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                    .take(ERROR_CODE_CHARS)
                    .collect()
            });
        Self {
            error_code,
            http_status: field("httpStatus").and_then(serde_json::Value::as_u64),
            len: text.len(),
            unreadable: None,
        }
    }
}

impl std::fmt::Display for ErrorBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(kind) = self.unreadable {
            return write!(f, "unreadable={kind}");
        }
        if self.error_code.is_none() && self.http_status.is_none() {
            return write!(f, "body_len={}", self.len);
        }
        if let Some(code) = &self.error_code {
            write!(f, "errorCode={code}")?;
        }
        if let Some(status) = self.http_status {
            let gap = if self.error_code.is_some() { " " } else { "" };
            write!(f, "{gap}httpStatus={status}")?;
        }
        Ok(())
    }
}

pub(crate) async fn error_body(resp: reqwest::Response) -> ErrorBody {
    match resp.text().await {
        Ok(text) => ErrorBody::parse(&text),
        Err(e) => ErrorBody {
            error_code: None,
            http_status: None,
            len: 0,
            unreadable: Some(failure_kind(&e)),
        },
    }
}

macro_rules! warn_first {
    ($path:expr, $kind:expr, $($arg:tt)+) => {
        if crate::connection::request_log::first_failure($path, $kind) {
            ::tracing::warn!($($arg)+)
        } else {
            ::tracing::debug!($($arg)+)
        }
    };
}
pub(crate) use warn_first;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_warns_once_per_path_and_kind_until_the_path_answers() {
        let mut reported = BTreeSet::new();
        assert!(first_in(&mut reported, "/a|timeout".into()));
        assert!(!first_in(&mut reported, "/a|timeout".into()));
        assert!(first_in(&mut reported, "/a|connect".into()));
        assert!(first_in(&mut reported, "/ab|timeout".into()));
        forget_in(&mut reported, "/a");
        assert!(first_in(&mut reported, "/a|timeout".into()));
        assert!(!first_in(&mut reported, "/ab|timeout".into()));
    }

    #[test]
    fn an_error_body_keeps_only_the_code_and_status() {
        let body = ErrorBody::parse(
            r#"{"errorCode":"RPC_ERROR","httpStatus":500,"message":"player Foo#BR1 not found"}"#,
        );
        assert_eq!(body.to_string(), "errorCode=RPC_ERROR httpStatus=500");
        assert_eq!(
            ErrorBody::parse(r#"{"httpStatus":404}"#).to_string(),
            "httpStatus=404"
        );
        assert_eq!(
            ErrorBody::parse("not json at all").to_string(),
            "body_len=15"
        );
    }
}
