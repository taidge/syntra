#[allow(dead_code)]
mod common;

use common::TestServer;
use diesel::prelude::*;
use serde_json::{Value, json};
use std::time::Duration;
use syntra_collab::{OpType, Operation};
use syntra_doc_engine::writer::writer_content_with_text;
use syntra_server::services::collaboration;
use syntra_server::{
    database::models::NewWebhook,
    database::schema::{versions as v, webhook_deliveries as wd, webhooks},
};
use uuid::Uuid;

async fn subscribe(server: &TestServer, actor: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    let hook = NewWebhook {
        id: Uuid::new_v4().to_string(),
        name: "Local commit observer".into(),
        // Insert the fixture directly. The delivery worker rejects this scheme
        // before DNS or HTTP, after recording the payload in SQLite.
        url: "test://local".into(),
        secret: None,
        events: json!(["document.updated"]).to_string(),
        is_active: true,
        created_by: actor.into(),
        created_at: now.clone(),
        updated_at: now,
    };
    server
        .db
        .run(move |conn| {
            diesel::insert_into(webhooks::table)
                .values(hook)
                .execute(conn)
        })
        .await
        .unwrap();
}

async fn events(server: &TestServer) -> Vec<Value> {
    let rows = server
        .db
        .run(|conn| {
            wd::table
                .filter(wd::event.eq("document.updated"))
                .select(wd::payload)
                .load::<String>(conn)
        })
        .await
        .unwrap();
    let mut payloads: Vec<Value> = rows
        .iter()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    payloads.sort_by_key(|payload| payload["version"].as_u64().unwrap());
    payloads
}

async fn expect_commits(server: &TestServer, expected: &[Value]) {
    // The commit handler queues delivery work asynchronously. Observe each
    // successful write before attempting its conflict or replay.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let actual = events(server).await;
            if actual.len() >= expected.len() {
                assert_eq!(actual, expected);
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("missing document.updated delivery");
}

#[tokio::test]
async fn one_update_per_commit_across_transports_excluding_conflicts_and_replays() {
    let server = TestServer::new().await;
    let (jwt, registration) = server
        .register("observer", "observer@example.org", "Password123!")
        .await;
    let actor = registration["data"]["user"]["id"].as_str().unwrap();
    let (doc, file, initial) = server
        .create_document(&jwt, "Commit events", "writer", None)
        .await;
    assert_eq!(initial["data"]["version"], 1);
    subscribe(&server, actor).await;

    let expected = ["rest", "wopi", "collaboration", "restore"]
        .into_iter().enumerate()
        .map(|(index, source)| {
            json!({"id":doc, "actor_id":actor, "version":index+2, "source":source})
        })
        .collect::<Vec<_>>();
    let rest = writer_content_with_text(&initial["data"]["content"], "REST");
    let doc_url = server.url(&format!("/api/v1/documents/{doc}"));
    for status in [200_u16, 409] {
        // The second request uses the now stale version.
        let response = server
            .client
            .put(&doc_url)
            .bearer_auth(&jwt)
            .json(&json!({"content":rest, "expected_version":1}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        expect_commits(&server, &expected[..1]).await;
    }

    let file_url = server.url(&format!("/api/v1/wopi/files/{file}"));
    let page = server
        .client
        .get(server.url("/api/v1/wopi/host/writer/edit"))
        .query(&[("access_token", &jwt), ("WOPISrc", &file_url)])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    let (_, token) = page.split_once("const wopiSessionToken = ").unwrap();
    let token: String = serde_json::from_str(token.split_once(';').unwrap().0).unwrap();
    let wopi = writer_content_with_text(&rest, "WOPI");
    let response = server
        .client
        .post(format!("{file_url}/contents"))
        .query(&[("access_token", token)])
        .json(&wopi)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["X-WOPI-ItemVersion"], "3");
    expect_commits(&server, &expected[..2]).await;

    let id = Uuid::parse_str(&doc).unwrap();
    let operation = Operation::new(
        Uuid::parse_str(actor).unwrap(),
        Uuid::new_v4(),
        1,
        OpType::Replace {
            path: vec![],
            new_value: writer_content_with_text(&wopi, "Collaboration"),
            old_value: wopi,
        },
    )
    .with_base_version(3);
    // Retrying the same operation returns the persisted receipt.
    for request in [operation.clone(), operation] {
        let result = collaboration::commit_operation(&server.state, id, request)
            .await
            .unwrap();
        assert_eq!(result.version, 4);
        expect_commits(&server, &expected[..3]).await;
    }

    let document = doc.clone();
    let revision = server
        .db
        .run(move |conn| {
            v::table
                .filter(v::document_id.eq(document))
                .filter(v::version_number.eq(2))
                .select(v::id)
                .first::<String>(conn)
        })
        .await
        .unwrap();
    let response = server
        .client
        .post(format!("{doc_url}/restore/{revision}"))
        .bearer_auth(&jwt)
        .json(&json!({"expected_version":4}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let restored = collaboration::snapshot(&server.db, id).await.unwrap();
    assert_eq!(restored.version, 5);
    assert_eq!(restored.content, rest);

    expect_commits(&server, &expected).await;
    // Check for duplicate deliveries queued after the last successful commit.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(events(&server).await, expected);
}
