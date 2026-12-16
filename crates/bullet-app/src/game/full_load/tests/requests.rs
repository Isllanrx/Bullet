use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::super::serve_requests;

struct Server {
    token: CancellationToken,
    requests: Arc<Notify>,
    on: Arc<AtomicBool>,
    runs: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

fn serve(on: bool) -> Server {
    let token = CancellationToken::new();
    let requests = Arc::new(Notify::new());
    let on = Arc::new(AtomicBool::new(on));
    let runs = Arc::new(AtomicUsize::new(0));
    let (t, q, o, r) = (
        token.clone(),
        Arc::clone(&requests),
        Arc::clone(&on),
        Arc::clone(&runs),
    );
    let task = tokio::spawn(async move {
        let enabled = move || o.load(Ordering::SeqCst);
        serve_requests(&t, &q, enabled, || {
            let r = Arc::clone(&r);
            async move {
                r.fetch_add(1, Ordering::SeqCst);
            }
        })
        .await;
    });
    Server {
        token,
        requests,
        on,
        runs,
        task,
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

async fn runs_reach(server: &Server, want: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while server.runs.load(Ordering::SeqCst) < want && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(server.runs.load(Ordering::SeqCst), want);
}

#[tokio::test]
async fn turning_full_loading_on_runs_the_warm_up_right_away() {
    let server = serve(true);
    settle().await;
    assert_eq!(server.runs.load(Ordering::SeqCst), 0);
    server.requests.notify_one();
    runs_reach(&server, 1).await;
    server.requests.notify_one();
    runs_reach(&server, 2).await;
    server.token.cancel();
    tokio::time::timeout(Duration::from_secs(1), server.task)
        .await
        .expect("the request loop stops when Bullet shuts down")
        .expect("the request loop does not panic");
}

#[tokio::test]
async fn a_request_after_the_option_was_turned_off_again_reads_nothing() {
    let server = serve(false);
    server.requests.notify_one();
    settle().await;
    assert_eq!(server.runs.load(Ordering::SeqCst), 0);
    server.on.store(true, Ordering::SeqCst);
    server.requests.notify_one();
    runs_reach(&server, 1).await;
    server.token.cancel();
    tokio::time::timeout(Duration::from_secs(1), server.task)
        .await
        .expect("the request loop stops when Bullet shuts down")
        .expect("the request loop does not panic");
}
