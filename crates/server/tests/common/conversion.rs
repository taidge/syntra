use super::TestServer;

// Match config/default.toml for queued work. Polling, the two workers and
// asynchronous lease cleanup can all need database admission concurrently.
// database_backpressure_http exercises deliberately saturated small pools.
pub async fn conversion_server() -> TestServer {
    TestServer::new_with_database_capacity(5).await
}

pub async fn converted(server: &TestServer, token: &str, id: &str) -> serde_json::Value {
    let job = finished_job(server, token, id).await;
    assert_eq!(job["status"], "completed", "{job}");
    job
}

pub async fn finished_job(server: &TestServer, token: &str, id: &str) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..100 {
        let response = server
            .client
            .get(server.url(&format!("/api/v1/convert/{id}")))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let raw = response.text().await.unwrap();
        assert_eq!(status, 200, "Polling conversion {id}: {raw:?}");
        let body: serde_json::Value = serde_json::from_str(&raw).unwrap_or_else(|err| {
            panic!("Invalid conversion {id} response ({status}): {err}, {raw:?}")
        });
        let job = &body["data"];
        assert_eq!(job["id"], id, "{body}");
        match job["status"].as_str() {
            Some("completed" | "failed") => return job.clone(),
            Some("pending" | "processing") => last = body,
            _ => panic!("Unexpected status for conversion {id}: {body}"),
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("Conversion {id} did not finish before the next lease poll. Last response: {last}");
}
