use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tracing::{debug, info, warn};

use super::link::{connect_error_kind, ms};

const DIRECT_TIMEOUT: Duration = Duration::from_secs(6);
const FALLBACK_TIMEOUT: Duration = Duration::from_secs(10);
const DOH_TIMEOUT: Duration = Duration::from_secs(4);
const CANDIDATE_TIMEOUT: Duration = Duration::from_secs(4);

pub(super) const TOTAL_TIMEOUT: Duration = DIRECT_TIMEOUT.saturating_add(FALLBACK_TIMEOUT);

type RelayStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

const DOH_PROVIDERS: [&str; 3] = [
    "https://dns.google/resolve",
    "https://cloudflare-dns.com/dns-query",
    "https://dns.quad9.net:5053/dns-query",
];

#[derive(Deserialize)]
struct DohResponse {
    #[serde(rename = "Answer", default)]
    answer: Vec<DohAnswer>,
}

#[derive(Deserialize)]
struct DohAnswer {
    #[serde(rename = "type", default)]
    kind: u16,
    #[serde(default)]
    data: String,
}

pub(super) async fn connect_with_doh_fallback(
    url: &str,
    config: WebSocketConfig,
    loud: bool,
) -> Result<RelayStream, WsError> {
    let direct = async {
        tokio_tungstenite::connect_async_with_config(url, Some(config), false)
            .await
            .map(|(stream, _)| stream)
    };
    let resolve = |host: String| async move { resolve_doh(&host, &DOH_PROVIDERS, loud).await };
    connect_or_fall_back(url, config, loud, direct, resolve).await
}

async fn connect_or_fall_back<D, R, F>(
    url: &str,
    config: WebSocketConfig,
    loud: bool,
    direct: D,
    resolve: R,
) -> Result<RelayStream, WsError>
where
    D: Future<Output = Result<RelayStream, WsError>>,
    R: FnOnce(String) -> F,
    F: Future<Output = Vec<IpAddr>>,
{
    let Some((host, port)) = parse_wss_host_port(url).filter(|(host, _)| has_dns_name(host)) else {
        return direct.await;
    };
    let started = tokio::time::Instant::now();
    let first_err = match tokio::time::timeout(DIRECT_TIMEOUT, direct).await {
        Ok(Ok(stream)) => return Ok(stream),
        Ok(Err(e)) if is_room_full(&e) => return Err(e),
        Ok(Err(e)) => e,
        Err(_) => WsError::Io(std::io::ErrorKind::TimedOut.into()),
    };

    let (error_kind, status) = connect_error_kind(&first_err);
    if loud {
        info!(host = %host, error_kind, status, elapsed_ms = ms(started.elapsed()), "Party: direct relay connect failed; trying DoH fallback");
    } else {
        debug!(host = %host, error_kind, status, elapsed_ms = ms(started.elapsed()), "Party: direct relay connect failed; trying DoH fallback");
    }

    let mut candidates = 0;
    let fallback = async {
        let ips = resolve(host.clone()).await;
        candidates = ips.len();
        for ip in ips {
            let addr = SocketAddr::new(ip, port);
            let attempt = connect_address(url, addr, config);
            match tokio::time::timeout(CANDIDATE_TIMEOUT, attempt).await {
                Ok(Ok(stream)) => {
                    info!(host = %host, ip = %ip, elapsed_ms = ms(started.elapsed()), "Party: connected to relay via DoH fallback");
                    return Ok(Some(stream));
                }
                Ok(Err(e)) if is_room_full(&e) => return Err(e),
                Ok(Err(e)) => {
                    let (kind, status) = connect_error_kind(&e);
                    debug!(host = %host, ip = %ip, kind, status, error = %e, "Party: DoH candidate address failed");
                }
                Err(_) => {
                    debug!(host = %host, ip = %ip, timeout_ms = ms(CANDIDATE_TIMEOUT), "Party: DoH candidate address timed out");
                }
            }
        }
        Ok(None)
    };
    match tokio::time::timeout(FALLBACK_TIMEOUT, fallback).await {
        Ok(Ok(Some(stream))) => return Ok(stream),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(None)) | Err(_) => {}
    }

    if loud && candidates > 0 {
        warn!(host = %host, candidates, elapsed_ms = ms(started.elapsed()), "Party: DoH fallback exhausted");
    } else {
        debug!(host = %host, candidates, elapsed_ms = ms(started.elapsed()), "Party: DoH fallback exhausted");
    }
    Err(first_err)
}

async fn connect_address(
    url: &str,
    addr: SocketAddr,
    config: WebSocketConfig,
) -> Result<RelayStream, WsError> {
    let tcp = TcpStream::connect(addr).await.map_err(WsError::Io)?;
    let _ = tcp.set_nodelay(true); // ignore-ok: best-effort latency hint
    tokio_tungstenite::client_async_tls_with_config(url, tcp, Some(config), None)
        .await
        .map(|(stream, _)| stream)
}

fn is_room_full(error: &WsError) -> bool {
    matches!(error, WsError::Http(resp) if resp.status().as_u16() == 409)
}

fn has_dns_name(host: &str) -> bool {
    !host.eq_ignore_ascii_case("localhost") && host.parse::<IpAddr>().is_err()
}

fn parse_wss_host_port(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("wss://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, tail) = bracketed.split_once(']')?;
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(443);
        return (!host.is_empty()).then(|| (host.to_owned(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port_str)) if !host.is_empty() => {
            let port = port_str.parse::<u16>().ok()?;
            Some((host.to_owned(), port))
        }
        _ => Some((authority.to_owned(), 443)),
    }
}

fn parse_doh_answers(body: &str) -> Vec<IpAddr> {
    let parsed = match serde_json::from_str::<DohResponse>(body) {
        Ok(parsed) => parsed,
        Err(e) => {
            debug!(body_len = body.len(), category = ?e.classify(), "Party: DoH answer is not valid JSON");
            return Vec::new();
        }
    };
    parsed
        .answer
        .into_iter()
        .filter(|a| matches!(a.kind, 1 | 28))
        .filter_map(|a| a.data.trim().parse::<IpAddr>().ok())
        .collect()
}

async fn resolve_doh(host: &str, providers: &[&str], loud: bool) -> Vec<IpAddr> {
    let client = match reqwest::Client::builder().timeout(DOH_TIMEOUT).build() {
        Ok(client) => client,
        Err(e) => {
            warn!(error = %e, "Party: could not build the DoH client");
            return Vec::new();
        }
    };
    let mut answers: FuturesUnordered<_> = providers
        .iter()
        .map(|provider| ask_provider(&client, provider, host))
        .collect();
    while let Some(ips) = answers.next().await {
        if !ips.is_empty() {
            return ips;
        }
    }
    if loud {
        warn!(host = %host, providers = providers.len(), "Party: DoH returned no addresses for the relay");
    } else {
        debug!(host = %host, providers = providers.len(), "Party: DoH returned no addresses for the relay");
    }
    Vec::new()
}

async fn ask_provider(client: &reqwest::Client, provider: &str, host: &str) -> Vec<IpAddr> {
    let (mut ips, v6) = tokio::join!(
        query_doh(client, provider, host, "A"),
        query_doh(client, provider, host, "AAAA")
    );
    ips.extend(v6);
    ips.sort_by_key(IpAddr::is_ipv6);
    ips.dedup();
    ips
}

async fn query_doh(
    client: &reqwest::Client,
    provider: &str,
    host: &str,
    qtype: &str,
) -> Vec<IpAddr> {
    let url = format!("{provider}?name={host}&type={qtype}");
    let resp = match client
        .get(&url)
        .header("accept", "application/dns-json")
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(e) => {
            debug!(
                provider,
                qtype,
                timeout = e.is_timeout(),
                connect = e.is_connect(),
                "Party: DoH provider request failed"
            );
            return Vec::new();
        }
    };
    if !resp.status().is_success() {
        debug!(
            provider,
            qtype,
            status = resp.status().as_u16(),
            "Party: DoH provider refused the query"
        );
        return Vec::new();
    }
    match resp.text().await {
        Ok(body) => parse_doh_answers(&body),
        Err(e) => {
            debug!(provider, qtype, error = %e, "Party: DoH answer could not be read");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wss_host_and_port_only() {
        assert_eq!(
            parse_wss_host_port("wss://relay.example.workers.dev/room?key=abc"),
            Some(("relay.example.workers.dev".into(), 443))
        );
        assert_eq!(
            parse_wss_host_port("wss://relay.example.com:8443/room"),
            Some(("relay.example.com".into(), 8443))
        );
        assert_eq!(parse_wss_host_port("ws://127.0.0.1:8787/room"), None);
        assert_eq!(parse_wss_host_port("https://example.com"), None);
    }

    #[test]
    fn parses_doh_json_answers_filtering_only_a_and_aaaa() {
        let json = r#"{
            "Answer": [
                {"name": "x.dev", "type": 5, "data": "alias.dev."},
                {"name": "x.dev", "type": 1, "data": "104.21.1.2"},
                {"name": "x.dev", "type": 28, "data": "2606:4700:3030::6815:102"},
                {"name": "x.dev", "type": 1, "data": "not-an-ip"}
            ]
        }"#;
        let ips = parse_doh_answers(json);
        assert_eq!(ips.len(), 2);
        assert_eq!(ips[0].to_string(), "104.21.1.2");
        assert_eq!(ips[1].to_string(), "2606:4700:3030::6815:102");
    }

    #[tokio::test]
    async fn a_direct_attempt_that_never_answers_still_reaches_the_fallback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let url = format!("wss://relay.test:{port}/room");
        let reached = tokio::spawn(async move { listener.accept().await.is_ok() });
        let resolve = |_| async { vec![IpAddr::from([127, 0, 0, 1])] };
        let connect = connect_or_fall_back(
            &url,
            WebSocketConfig::default(),
            false,
            std::future::pending(),
            resolve,
        );
        let outcome = tokio::time::timeout(TOTAL_TIMEOUT, connect).await;
        assert!(outcome.expect("bounded in total").is_err());
        assert!(reached.is_finished() && reached.await.expect("accept"));
    }

    async fn fake_resolver() -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0u8; 1024];
                let read = stream.read(&mut request).await.expect("request");
                let body = if String::from_utf8_lossy(&request[..read]).contains("type=AAAA") {
                    r#"{"Answer":[{"type":28,"data":"2001:db8::1"}]}"#
                } else {
                    r#"{"Answer":[{"type":1,"data":"192.0.2.1"}]}"#
                };
                let length = body.len();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                );
                stream.write_all(reply.as_bytes()).await.expect("reply");
            }
        });
        format!("http://{addr}/resolve")
    }

    #[tokio::test]
    async fn a_silent_resolver_does_not_delay_the_others_and_ipv4_comes_first() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let silent_url = format!("http://{}/resolve", silent.local_addr().expect("addr"));
        let answering = fake_resolver().await;
        let providers = [silent_url.as_str(), answering.as_str()];
        let ips = tokio::time::timeout(
            Duration::from_secs(2),
            resolve_doh("relay.test", &providers, false),
        )
        .await
        .expect("the silent resolver is not waited for");
        let ips: Vec<String> = ips.iter().map(ToString::to_string).collect();
        assert_eq!(ips, ["192.0.2.1", "2001:db8::1"]);
    }
}
