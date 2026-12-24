#[allow(dead_code)]
mod common;

use common::TestServer;
use diesel::{RunQueryDsl, sql_types::Text};
use serde_json::Value;
use serde_json::json;

async fn record_recent(server: &TestServer, token: &str, file: &str) -> reqwest::Response {
    server
        .client
        .post(server.url(&format!("/api/v1/recent/{file}")))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

async fn recent(server: &TestServer, token: &str) -> Vec<Value> {
    let body = server
        .client
        .get(server.url("/api/v1/recent"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    body["data"].as_array().unwrap().clone()
}

#[tokio::test]
async fn personal_collections_follow_current_file_visibility() {
    let server = TestServer::new().await;
    let (owner, _) = server
        .register("owner", "owner@example.org", "Password123!")
        .await;
    let (peer, user) = server
        .register("reader", "reader@example.org", "Password123!")
        .await;
    let (document, file, _) = server
        .create_document(&owner, "Bookmarked", "writer", None)
        .await;
    assert_eq!(record_recent(&server, &peer, &file).await.status(), 404);
    let peer_id = user["data"]["user"]["id"].as_str().unwrap();
    let share: Value = server
        .client
        .post(server.url("/api/v1/shares"))
        .bearer_auth(&owner)
        .json(&json!({"file_id": file, "shared_with_user_id":peer_id,"permission":"read"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    server
        .client
        .post(server.url("/api/v1/favorites"))
        .bearer_auth(&peer)
        .json(&json!({"file_id":file}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(record_recent(&server, &peer, &file).await.status(), 200);
    for granted in [true, false] {
        if !granted {
            let id = share["data"]["id"].as_str().unwrap();
            server
                .client
                .delete(server.url(&format!("/api/v1/shares/{id}")))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            assert_eq!(record_recent(&server, &peer, &file).await.status(), 404);
        }
        for path in ["/api/v1/favorites", "/api/v1/recent", "/api/v1/files"] {
            let body: Value = server
                .client
                .get(server.url(path))
                .bearer_auth(&peer)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let rows = body["data"].as_array().unwrap();
            assert_eq!(rows.len(), usize::from(granted), "{path}");
            if granted {
                assert_eq!(rows[0]["document_id"], document);
            }
        }
    }
}

#[tokio::test]
async fn recent_opens_refresh_order_and_clear_only_the_current_users_history() {
    let server = TestServer::new().await;
    let (owner, account) = server
        .register("visits", "visits@example.org", "Password123!")
        .await;
    let (other, _) = server
        .register("other", "other@example.org", "Password123!")
        .await;
    let (_, first, _) = server
        .create_document(&owner, "First", "writer", None)
        .await;
    let (_, second, _) = server.create_document(&owner, "Second", "calc", None).await;
    let (_, own, _) = server
        .create_document(&other, "Other", "slides", None)
        .await;
    let (folder, _) = server.create_folder(&owner, "Folder", None).await;
    let owner_id = account["data"]["user"]["id"].as_str().unwrap().to_owned();

    assert_eq!(
        server
            .client
            .post(server.url(&format!("/api/v1/recent/{first}")))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(record_recent(&server, &owner, &folder).await.status(), 404);
    assert_eq!(
        record_recent(&server, &owner, &uuid::Uuid::new_v4().to_string())
            .await
            .status(),
        404
    );
    assert!(recent(&server, &owner).await.is_empty());
    assert_eq!(record_recent(&server, &owner, &first).await.status(), 200);
    assert_eq!(record_recent(&server, &owner, &second).await.status(), 200);
    let initial = recent(&server, &owner).await;
    assert_eq!(
        initial.iter().map(|r| &r["id"]).collect::<Vec<_>>(),
        vec![&second, &first]
    );
    let first_open =
        chrono::DateTime::parse_from_rfc3339(initial[1]["accessed_at"].as_str().unwrap()).unwrap();
    let modified = initial[1]["updated_at"].clone();

    // Concurrent tabs opening one file must refresh a single visit for this user.
    let (one, two) = tokio::join!(
        record_recent(&server, &owner, &first),
        record_recent(&server, &owner, &first)
    );
    assert_eq!(one.status(), 200);
    assert_eq!(two.status(), 200);
    let refreshed = recent(&server, &owner).await;
    assert_eq!(
        refreshed.iter().map(|r| &r["id"]).collect::<Vec<_>>(),
        vec![&first, &second]
    );
    let reopened =
        chrono::DateTime::parse_from_rfc3339(refreshed[0]["accessed_at"].as_str().unwrap())
            .unwrap();
    assert!(reopened >= first_open);
    assert_eq!(refreshed[0]["updated_at"], modified);

    // Simulate SQLite's clock returning the same millisecond for both files.
    server
        .db
        .run(move |conn| {
            diesel::sql_query(
                "UPDATE recent_files SET accessed_at='2025-01-01T00:00:00.001Z' WHERE user_id=?",
            )
            .bind::<Text, _>(owner_id)
            .execute(conn)
        })
        .await
        .unwrap();
    let tied = recent(&server, &owner).await;
    assert_eq!(tied[0]["id"], first);
    assert_eq!(tied[0]["accessed_at"], tied[1]["accessed_at"]);
    assert_eq!(record_recent(&server, &owner, &second).await.status(), 200);
    let after_tie = recent(&server, &owner).await;
    assert_eq!(after_tie[0]["id"], second);
    assert_ne!(after_tie[0]["accessed_at"], tied[1]["accessed_at"]);
    assert!(recent(&server, &other).await.is_empty());
    assert_eq!(record_recent(&server, &other, &own).await.status(), 200);
    server
        .client
        .delete(server.url(&format!("/api/v1/files/{first}")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(record_recent(&server, &owner, &first).await.status(), 404);
    let remaining = recent(&server, &owner).await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["id"], second);
    let clear = server
        .client
        .delete(server.url("/api/v1/recent"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(clear["data"]["count"], 2);
    assert!(recent(&server, &owner).await.is_empty());
    assert_eq!(recent(&server, &other).await[0]["id"], own);
}

#[tokio::test]
async fn directory_page_uses_constant_leases_and_reports_metadata_failures() {
    let server = TestServer::new().await;
    let (token, account) = server
        .register("directory", "directory@example.org", "Password123!")
        .await;
    let owner = account["data"]["user"]["id"].as_str().unwrap().to_owned();
    server
        .db
        .run(move |conn| {
            diesel::sql_query(
                "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<100)
            INSERT INTO files(id,name,path,owner_id)
            SELECT printf('00000000-0000-4000-8000-%012d',i), printf('File %03d',i),'',? FROM n",
            )
            .bind::<Text, _>(owner)
            .execute(conn)?;
            Ok::<(), syntra_server::error::AppError>(())
        })
        .await
        .unwrap();
    let mut leases = Vec::new();
    for size in [1, 50, 100] {
        let start = server.db.state().checkouts;
        let response = server
            .client
            .get(server.url(&format!("/api/v1/files?per_page={size}")))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let page: Value = response.json().await.unwrap();
        let rows = page["data"].as_array().unwrap();
        assert_eq!(rows.len(), size);
        assert_eq!(rows[0]["document_id"], Value::Null);
        assert_eq!(rows[0]["shared_with_count"], 0);
        leases.push(server.db.state().checkouts - start);
    }
    assert_eq!(leases[0], leases[1], "{leases:?}");
    assert_eq!(leases[1], leases[2], "{leases:?}");
    eprintln!("Authenticated file list checkouts for 1, 50 and 100 rows: {leases:?}");

    server
        .db
        .run(|conn| {
            diesel::sql_query("ALTER TABLE shares RENAME TO unavailable_shares").execute(conn)?;
            Ok::<(), syntra_server::error::AppError>(())
        })
        .await
        .unwrap();
    let response = server
        .client
        .get(server.url("/api/v1/files"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    assert_eq!(response.json::<Value>().await.unwrap()["success"], false);
}
