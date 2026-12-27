#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let port: u16 = match std::env::var("PORT") {
        Ok(raw) => raw.parse().unwrap_or_else(|e| {
            warn!(value = %raw, error = %e, "PORT is not a valid port; using 8787");
            8787
        }),
        Err(_) => 8787,
    };

    let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let addr = format!("{host}:{port}");

    let max_per_ip = max_per_ip(std::env::var("MAX_CONNECTIONS_PER_IP").ok().as_deref());

    let listener = TcpListener::bind(&addr).await?;
    info!(
        addr = %addr,
        max_members = bullet_relay::MAX_MEMBERS,
        max_per_ip,
        join_timeout_ms = u64::try_from(bullet_relay::JOIN_TIMEOUT.as_millis()).unwrap_or(u64::MAX),
        "Bullet Party Relay listening (ws://<addr>/room?key=...)"
    );

    let server = Arc::new(bullet_relay::RelayServer::with_limits(
        max_per_ip,
        bullet_relay::JOIN_TIMEOUT,
    ));
    let cancel = CancellationToken::new();

    let cancel_for_signal = cancel.clone();
    tokio::spawn(async move {
        if let Err(e) = tokio::signal::ctrl_c().await {
            warn!(error = %e, "Could not listen for the shutdown signal; stop the relay by killing it");
            return;
        }
        info!("Shutdown signal received, closing relay...");
        cancel_for_signal.cancel();
    });

    server.run(listener, cancel).await;
    info!("Relay server stopped cleanly.");
    Ok(())
}

fn max_per_ip(raw: Option<&str>) -> usize {
    let Some(raw) = raw else {
        return bullet_relay::MAX_CONNECTIONS_PER_IP;
    };
    match raw.parse() {
        Ok(limit) if limit > 0 => limit,
        _ => {
            warn!(value = %raw, default = bullet_relay::MAX_CONNECTIONS_PER_IP, "MAX_CONNECTIONS_PER_IP is not a positive number; using the default");
            bullet_relay::MAX_CONNECTIONS_PER_IP
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_per_ip_limit_keeps_its_default_unless_a_positive_number_is_given() {
        assert_eq!(max_per_ip(Some("500")), 500);
        for ignored in [None, Some("0"), Some("-1"), Some("many")] {
            assert_eq!(max_per_ip(ignored), bullet_relay::MAX_CONNECTIONS_PER_IP);
        }
    }
}
