#[allow(dead_code)]
mod common;

use common::TestServer;
use diesel::prelude::*;
use serde_json::{Value, json};
use syntra_collab::{OpType, Operation};
use syntra_doc_engine::writer::writer_content_with_text;
use syntra_server::services::collaboration;
use syntra_server::state::DbPool;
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
        events: "document.updated".into(),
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

async fn events(observer: &DbPool) -> Vec<Value> {
    let rows = observer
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

async fn expect_commits(observer: &DbPool, expected: &[Value]) {
    // No polling. A separate connection must see every delivery as soon as
    // the write is acknowledged, including after replay or a stale write.
    assert_eq!(events(observer).await, expected);
}

#[tokio::test]
async fn one_update_per_commit_across_transports_excluding_conflicts_and_replays() {
    // Include webhook lookup and persistence errors in libtest's failure output.
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_max_level(tracing::Level::WARN)
        .try_init();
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
    // Observe committed SQLite state without competing with delivery workers
    // for admission to the two-connection application pool.
    let observer = DbPool::connect(&server.state.config.database).unwrap();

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
        expect_commits(&observer, &expected[..1]).await;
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
    expect_commits(&observer, &expected[..2]).await;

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
        expect_commits(&observer, &expected[..3]).await;
    }

    let document = doc.clone();
    let revision = observer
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
    let restored = collaboration::snapshot(&observer, id).await.unwrap();
    assert_eq!(restored.version, 5);
    assert_eq!(restored.content, rest);

    expect_commits(&observer, &expected).await;
}

#[tokio::test]
async fn delivery_failure_rolls_back_document_and_retry_records_one_event() {
    let server = TestServer::new().await;
    let (jwt, registration) = server
        .register("atomic", "atomic@example.org", "Password123!")
        .await;
    let actor = registration["data"]["user"]["id"].as_str().unwrap();
    let (doc, _, initial) = server
        .create_document(&jwt, "Atomic event", "writer", None)
        .await;
    subscribe(&server, actor).await;
    let observer = DbPool::connect(&server.state.config.database).unwrap();
    observer
        .run(|conn| {
            diesel::sql_query(
                "CREATE TRIGGER fail_delivery BEFORE INSERT ON webhook_deliveries
            WHEN NEW.event = 'document.updated'
            BEGIN SELECT RAISE(ABORT, 'delivery failed'); END",
            )
            .execute(conn)
        })
        .await
        .unwrap();
    let id = Uuid::parse_str(&doc).unwrap();
    let original = &initial["data"]["content"];
    let changed = writer_content_with_text(original, "Retry");
    let save = || {
        server
            .client
            .put(server.url(&format!("/api/v1/documents/{doc}")))
            .bearer_auth(&jwt)
            .json(&json!({"content":changed, "expected_version":1}))
            .send()
    };
    let failed = save().await.unwrap();
    assert!(failed.status().is_server_error(), "{:?}", failed.status());
    let snapshot = collaboration::snapshot(&observer, id).await.unwrap();
    assert_eq!(snapshot.version, 1);
    assert_eq!(&snapshot.content, original);
    expect_commits(&observer, &[]).await;
    observer
        .run(|conn| diesel::sql_query("DROP TRIGGER fail_delivery").execute(conn))
        .await
        .unwrap();
    assert_eq!(save().await.unwrap().status(), 200);
    let snapshot = collaboration::snapshot(&observer, id).await.unwrap();
    assert_eq!(snapshot.version, 2);
    assert_eq!(snapshot.content, changed);
    expect_commits(
        &observer,
        &[json!({"id":doc, "actor_id":actor, "version":2, "source":"rest"})],
    )
    .await;
}
