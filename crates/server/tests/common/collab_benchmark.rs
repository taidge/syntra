//! Opt-in loopback workload. See tests/benchmark/README.md for the protocol.
use super::{TestServer, connect, rest_save, snapshot};
use futures_util::{FutureExt, future::join_all};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{panic::AssertUnwindSafe, time::Instant};

#[path = "../../../../tests/benchmark/process_metrics.rs"]
mod process_metrics;

fn p95(samples: &mut [f64]) -> Option<f64> {
    samples.sort_by(f64::total_cmp);
    samples
        .get((samples.len() * 95).div_ceil(100).saturating_sub(1))
        .copied()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "opt-in same-document collaboration benchmark"]
async fn same_document_fanout() {
    const FAST: usize = 7;
    const BURST: usize = 5;
    const WARMUP: usize = BURST;
    const SAMPLES: usize = 30;
    let server = TestServer::new().await;
    let (token, _) = server
        .register("bench", "bench@example.org", "Password123!")
        .await;
    let (document, _, _) = server
        .create_document(&token, "Fanout", "writer", None)
        .await;
    let mut slow = connect(&server, &document, &token).await;
    let (initial, mut version) = snapshot(&mut slow).await;
    let mut slow_version = version;
    let mut fast = Vec::new();
    for _ in 0..FAST {
        let mut socket = connect(&server, &document, &token).await;
        assert_eq!(snapshot(&mut socket).await.1, version);
        fast.push(socket);
    }
    let payload = "x".repeat(128 * 1024);
    let mut content = syntra_doc_engine::writer::writer_content_with_text(&initial, &payload);
    let mut fast_ms = Vec::new();
    let mut drain_ms = Vec::new();
    let mut skipped = 0;
    let mut max_lag = 0;
    // Report partial results if an existing transport assertion or timeout fires.
    // Stop on the first failure so later writes never use a stale CAS version.
    let result = AssertUnwindSafe(async {
        for step in 1..=WARMUP + SAMPLES {
            content["body"][0]["runs"][0]["text"] = json!(format!("{payload}{step:04}"));
            let start = Instant::now();
            let written = rest_save(&server, &token, &document, &content, version).await;
            assert_eq!(written, version + 1);
            version = written;
            let received = join_all(fast.iter_mut().map(snapshot)).await;
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            assert!(
                received
                    .iter()
                    .all(|(value, v)| *v == version && value == &content)
            );
            if step.is_multiple_of(BURST) {
                let start = Instant::now();
                while slow_version < version {
                    let (value, observed) = snapshot(&mut slow).await;
                    assert!(observed > slow_version && observed <= version);
                    if step > WARMUP {
                        skipped += observed - slow_version - 1;
                        max_lag = max_lag.max(version - observed);
                    }
                    slow_version = observed;
                    if observed == version {
                        assert!(value == content);
                    }
                }
                if step > WARMUP {
                    drain_ms.push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            if step > WARMUP {
                fast_ms.push(elapsed);
            }
        }
    })
    .catch_unwind()
    .await;
    println!(
        "{}",
        json!({
            "scenario":"same_document_fanout",
            "profile":if cfg!(debug_assertions){"debug"}else{"release"},
            "payload_sha256":format!("{:x}",Sha256::digest(payload.as_bytes())),
            "payload_bytes":payload.len(), "fast_sockets":FAST,"slow_sockets":1,"slow_read_interval":BURST,
            "warmups":WARMUP,"samples":SAMPLES,"succeeded":fast_ms.len(),"failed":usize::from(result.is_err()),
            "p95_ms":p95(&mut fast_ms),"slow_drain_p95_ms":p95(&mut drain_ms),
            "slow_max_lag_versions":max_lag,"slow_skipped_versions":skipped,
            "committed_version":version,"slow_version":slow_version,
            "converged":result.is_ok() && version == slow_version,
            "process_peak_rss_bytes":process_metrics::peak_rss_bytes()
        })
    );
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
    assert_eq!(version, slow_version);
}
