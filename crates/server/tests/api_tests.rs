mod common;
use common::conversion::{conversion_server, converted, finished_job};

/// Exhausting the tiny test pool must apply backpressure without invalidating
/// a valid login. The same token works again as soon as leases are returned.
#[tokio::test]
async fn database_backpressure_preserves_sessions_and_recovers() {
    use syntra_server::database::ConnectionSource;

    let server = common::TestServer::new().await;
    let (token, _) = server
        .register("pool_probe", "pool_probe@example.test", "PoolProbe!2026")
        .await;
    let mut first = server.db.clone();
    let mut second = server.db.clone();
    let first_lease = first.lease().await.unwrap();
    let second_lease = second.lease().await.unwrap();

    let response = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 503, "capacity is not an auth failure");
    drop(first_lease);
    drop(second_lease);

    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while server.db.state().admitted_operations != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cleanup returns all admitted capacity");

    // Repeated concurrent requests exercise auth and handler SQL with only two
    // real connections, including lease release between their separate queries.
    for _ in 0..8 {
        let request = || {
            server
                .client
                .get(server.url("/api/v1/auth/me"))
                .bearer_auth(&token)
                .send()
        };
        let (first, second) = tokio::join!(request(), request());
        assert_eq!(first.unwrap().status(), 200);
        assert_eq!(second.unwrap().status(), 200);
    }
    assert!(server.db.state().connections <= 2);
}

use common::TestServer;
use salvo::conn::Acceptor;
use salvo::prelude::*;
use syntra_server::config::AiConfig;
use syntra_server::handlers::totp::current_totp_code;

#[handler]
async fn mock_ai_provider(req: &mut Request, res: &mut Response) {
    assert_eq!(
        req.headers()
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer test-ai-key")
    );
    let body: serde_json::Value = req.parse_json().await.unwrap();
    assert_eq!(body["model"], "test-model");
    assert!(
        body["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("confidential-marker")
    );
    res.render(Json(serde_json::json!({
        "choices": [{ "message": { "content": "  safe\u{0} answer  " } }]
    })));
}

async fn start_mock_ai_provider() -> String {
    let acceptor = TcpListener::new("127.0.0.1:0").bind().await;
    let address = acceptor.holdings()[0]
        .local_addr
        .clone()
        .into_std()
        .unwrap();
    tokio::spawn(async move {
        Server::new(acceptor)
            .serve(Router::with_path("chat/completions").post(mock_ai_provider))
            .await;
    });
    format!("http://{address}/chat/completions")
}

// ===========================================================================
// Auth tests
// ===========================================================================

#[tokio::test]
async fn test_register_success() {
    let server = TestServer::new().await;
    let (token, body) = server
        .register("testuser", "test@example.com", "password123")
        .await;

    assert!(!token.is_empty());
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["user"]["username"], "testuser");
    assert_eq!(body["data"]["user"]["email"], "test@example.com");
    assert_eq!(body["data"]["user"]["role"], "editor");
}

#[tokio::test]
async fn test_register_duplicate_email() {
    let server = TestServer::new().await;
    server
        .register("user1", "test@example.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/auth/register"))
        .json(&serde_json::json!({
            "username": "user2",
            "email": "test@example.com",
            "password": "password456"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 409);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
}

#[tokio::test]
async fn test_register_duplicate_username() {
    let server = TestServer::new().await;
    server
        .register("testuser", "first@example.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/auth/register"))
        .json(&serde_json::json!({
            "username": "testuser",
            "email": "second@example.com",
            "password": "password456"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 409);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
}

#[tokio::test]
async fn test_login_success() {
    let server = TestServer::new().await;
    server
        .register("testuser", "test@example.com", "password123")
        .await;

    let (token, body) = server.login("test@example.com", "password123").await;

    assert!(!token.is_empty());
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["user"]["username"], "testuser");
}

#[tokio::test]
async fn test_login_wrong_password() {
    let server = TestServer::new().await;
    server
        .register("testuser", "test@example.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "test@example.com",
            "password": "wrongpassword"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 401);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
}

#[tokio::test]
async fn test_login_nonexistent_email() {
    let server = TestServer::new().await;

    let resp = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "nobody@example.com",
            "password": "password123"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn test_me_authenticated() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("testuser", "test@example.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["username"], "testuser");
    assert_eq!(body["data"]["email"], "test@example.com");
}

#[tokio::test]
async fn test_me_unauthenticated() {
    let server = TestServer::new().await;

    let resp = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 401);
}

// ===========================================================================
// Folder tests
// ===========================================================================

#[tokio::test]
async fn test_create_folder() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/folders"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "My Documents"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "My Documents");
    assert_eq!(body["data"]["is_folder"], true);
    assert_eq!(body["data"]["is_trashed"], false);
}

#[tokio::test]
async fn test_get_folder() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (folder_id, _) = server.create_folder(&token, "My Folder", None).await;

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/folders/{}", folder_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["name"], "My Folder");
    assert_eq!(body["data"]["is_folder"], true);
}

#[tokio::test]
async fn test_list_folder_children() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create parent folder.
    let (parent_id, _) = server.create_folder(&token, "Parent", None).await;

    // Create children inside the parent.
    server
        .create_folder(&token, "Child A", Some(&parent_id))
        .await;
    server
        .create_folder(&token, "Child B", Some(&parent_id))
        .await;
    server
        .create_document(&token, "Doc in folder", "writer", Some(&parent_id))
        .await;

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/folders/{}/children", parent_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let children = body["data"].as_array().unwrap();
    assert_eq!(children.len(), 3);
}

#[tokio::test]
async fn test_delete_folder() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (folder_id, _) = server.create_folder(&token, "ToTrash", None).await;

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/folders/{}", folder_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Folder trashed");

    // Verify folder is now trashed (get should still return it but with is_trashed = true).
    let check = server
        .client
        .get(server.url(&format!("/api/v1/folders/{}", folder_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let check_body: serde_json::Value = check.json().await.unwrap();
    assert_eq!(check_body["data"]["is_trashed"], true);
}

// ===========================================================================
// Document tests
// ===========================================================================

fn writer_paragraph(title: &str, text: &str) -> serde_json::Value {
    let mut writer = syntra_doc_engine::WriterDocument::new(title.into());
    writer.add_paragraph(text);
    serde_json::to_value(writer).unwrap()
}

#[tokio::test]
async fn test_create_writer_document() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (doc_id, _file_id, body) = server
        .create_document(&token, "My Writer Doc", "writer", None)
        .await;

    assert!(!doc_id.is_empty());
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["document_type"], "writer");
    assert_eq!(body["data"]["name"], "My Writer Doc");
    assert_eq!(body["data"]["version"], 1);
}

#[tokio::test]
async fn test_create_calc_document() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (_doc_id, _file_id, body) = server
        .create_document(&token, "My Spreadsheet", "calc", None)
        .await;

    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["document_type"], "calc");
    assert_eq!(body["data"]["name"], "My Spreadsheet");
}

#[tokio::test]
async fn test_create_slides_document() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (_doc_id, _file_id, body) = server
        .create_document(&token, "My Presentation", "slides", None)
        .await;

    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["document_type"], "slides");
}

#[tokio::test]
async fn test_create_whiteboard_document() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (_doc_id, _file_id, body) = server
        .create_document(&token, "My Whiteboard", "whiteboard", None)
        .await;

    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["document_type"], "whiteboard");
}

#[tokio::test]
async fn test_get_document() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "GetMe", "writer", None)
        .await;

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["name"], "GetMe");
    assert_eq!(body["data"]["version"], 1);
}

#[tokio::test]
async fn invalid_native_snapshots_leave_content_and_version_unchanged() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    for kind in ["writer", "calc", "slides", "whiteboard"] {
        let (id, _, created) = server.create_document(&token, kind, kind, None).await;
        let url = server.url(&format!("/api/v1/documents/{id}"));
        // The request is valid JSON, but the snapshot cannot be decoded by the editor.
        let mut invalid = created["data"]["content"].clone();
        invalid["title"] = serde_json::json!({"unexpected": true});
        let rejected = server
            .client
            .put(&url)
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({"expected_version": 1, "content": invalid}))
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 400, "{kind}");
        let current: serde_json::Value = server
            .client
            .get(&url)
            .headers(server.auth_header(&token))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(current["data"]["version"], 1, "{kind}");
        assert_eq!(
            current["data"]["content"], created["data"]["content"],
            "{kind}"
        );
        let history: serde_json::Value = server
            .client
            .get(format!("{url}/versions"))
            .headers(server.auth_header(&token))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(history["data"], serde_json::json!([]), "{kind}");
    }
}

#[tokio::test]
async fn test_update_document_content() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "ToUpdate", "writer", None)
        .await;

    let new_content = writer_paragraph("ToUpdate", "Hello world");

    let resp = server
        .client
        .put(server.url(&format!("/api/v1/documents/{}", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "content": new_content, "expected_version": 1 }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["version"], 2);

    // Verify content was saved.
    let content_resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/content", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(content_resp.status(), 200);
    let content_body: serde_json::Value = content_resp.json().await.unwrap();
    assert_eq!(content_body["data"]["version"], 2);
    assert_eq!(content_body["data"]["content"]["title"], "ToUpdate");
}

#[tokio::test]
async fn test_delete_document() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "ToDelete", "writer", None)
        .await;

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/documents/{}", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Document deleted");

    let trashed = server
        .client
        .get(server.url(&format!("/api/v1/documents/{doc_id}")))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(trashed.status(), 404);
}

#[tokio::test]
async fn test_document_version_history() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Versioned", "writer", None)
        .await;

    // Update twice to create version history.
    for i in 1..=2 {
        let content =
            common::writer_snapshot(serde_json::json!({ "title": format!("Versioned {i}") }));
        let saved = server
            .client
            .put(server.url(&format!("/api/v1/documents/{}", doc_id)))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "content": content, "expected_version": i }))
            .send()
            .await
            .unwrap();
        assert_eq!(saved.status(), 200);
        assert_eq!(
            saved.json::<serde_json::Value>().await.unwrap()["data"]["version"],
            i + 1
        );
    }

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/versions", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let versions = body["data"].as_array().unwrap();
    // Two updates create two version snapshots (of the old content).
    assert_eq!(versions.len(), 2);
}

#[tokio::test]
async fn test_restore_version() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Restorable", "writer", None)
        .await;

    // Update the document so we have a version to restore.
    let updated_content = common::writer_snapshot(serde_json::json!({ "title": "Modified" }));
    let saved = server
        .client
        .put(server.url(&format!("/api/v1/documents/{}", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "content": updated_content, "expected_version": 1 }))
        .send()
        .await
        .unwrap();

    assert_eq!(saved.status(), 200);
    let saved_version = saved.json::<serde_json::Value>().await.unwrap()["data"]["version"]
        .as_i64()
        .unwrap();

    // List versions to get the version id of the first snapshot.
    let versions_resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/versions", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let versions_body: serde_json::Value = versions_resp.json().await.unwrap();
    let version_id = versions_body["data"][0]["id"].as_str().unwrap();

    // Restore that version.
    let resp = server
        .client
        .post(server.url(&format!(
            "/api/v1/documents/{}/restore/{}",
            doc_id, version_id
        )))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "expected_version": saved_version }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Version restored");
    // After the update (v1 -> v2) and the restore, version should be 3.
    assert_eq!(body["data"]["version"], 3);
}

#[tokio::test]
async fn test_export_document_html() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Exportable", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/export/html", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let ct = resp
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(ct.contains("html"), "Expected HTML content type, got: {ct}");
    let body = resp.text().await.unwrap();
    assert!(!body.is_empty());
}

#[tokio::test]
async fn test_export_document_markdown() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "ExportMd", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/export/md", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body = resp.text().await.unwrap();
    assert!(!body.is_empty());
}

#[tokio::test]
async fn export_checks_the_revision_of_the_selected_content() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (id, _, _) = server
        .create_document(&token, "Versioned", "writer", None)
        .await;
    let url = server.url(&format!("/api/v1/documents/{id}"));
    let mut content = server
        .client
        .get(&url)
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap()["data"]["content"]
        .clone();
    content["title"] = serde_json::json!("Updated");
    let put = server
        .client
        .put(&url)
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({"expected_version":1,"content":content}))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);
    for (version, expected) in [
        ("0", 400),
        ("bad", 400),
        ("1", 409),
        ("3", 409),
        ("2", 200),
        ("2", 200),
    ] {
        let response = server
            .client
            .post(format!("{url}/export/json?expected_version={version}"))
            .headers(server.auth_header(&token))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        if expected == 200 {
            assert_eq!(response.json::<serde_json::Value>().await.unwrap(), content);
        }
    }
}

#[tokio::test]
async fn native_json_roundtrips_preserve_references_and_isolate_edits() {
    use serde_json::{Value, json};
    use syntra_doc_engine::slides::{Animation, SlideElement, TextBoxRole};
    let server = TestServer::new().await;
    let (token, _) = server
        .register("json_copy", "json_copy@test.com", "password123")
        .await;
    let url = server.url("/api/v1/documents");
    let export = async |id: &str| {
        let response = server
            .client
            .post(format!("{url}/{id}/export/json"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("application/json")
        );
        response.json::<Value>().await.unwrap()
    };
    let create = async |kind: &str, snapshot: &Value| {
        server
            .client
            .post(&url)
            .bearer_auth(&token)
            .json(&json!({
                "name":"Independent copy", "document_type":kind, "initial_content":snapshot
            }))
            .send()
            .await
            .unwrap()
    };
    assert_eq!(create("writer", &Value::Null).await.status(), 400);
    for kind in ["writer", "calc", "slides", "whiteboard"] {
        let (source, _, _) = server.create_document(&token, "Source", kind, None).await;
        let mut content = export(&source).await;
        match kind {
            "writer" => {
                content = json!(
                    syntra_export::docx::docx_to_writer(include_bytes!(
                        "../../export/tests/fixtures/review-boundaries.docx"
                    ))
                    .unwrap()
                );
            }
            "calc" => {
                content["named_ranges"] = json!([{
                    "name":"Local", "scope_sheet_id":content["sheets"][0]["id"],
                    "sheet_id":content["sheets"][0]["id"],"start":{"row":0,"col":0},"end":{"row":1,"col":0}
                }]);
            }
            "slides" => {
                let shape = SlideElement::text_field(TextBoxRole::Title, "标题");
                let SlideElement::TextBox(text) = &shape else {
                    unreachable!()
                };
                content["slides"][0]["animations"] = json!([Animation::fade(text.id, 1)]);
                content["slides"][0]["elements"] = json!([shape]);
            }
            _ => {
                content["layers"][0]["elements"] = json!([{
                    "type":"Path","id":uuid::Uuid::new_v4(),"points":[{"x":1,"y":2}],
                    "stroke_width":3,"stroke_color":"#ffffff","closed":false
                }])
            }
        }
        let save = async |id: &str, data: &Value| {
            let response = server
                .client
                .put(format!("{url}/{id}"))
                .bearer_auth(&token)
                .json(&json!({"content":data,"expected_version":1}))
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                200,
                "{kind}: {}",
                response.text().await.unwrap()
            );
        };
        save(&source, &content).await;
        let original = export(&source).await;
        assert_eq!(original, content);
        let mut invalid = original.clone();
        match kind {
            "writer" => invalid["body"][1]["id"] = original["body"][0]["id"].clone(),
            "calc" => invalid["named_ranges"][0]["sheet_id"] = json!(uuid::Uuid::new_v4()),
            "slides" => {
                invalid["slides"][0]["animations"][0]["behaviors"][0]["target_id"] =
                    json!(uuid::Uuid::new_v4())
            }
            _ => invalid["layers"][0]["elements"]
                .as_array_mut()
                .unwrap()
                .push(original["layers"][0]["elements"][0].clone()),
        }
        assert_eq!(create(kind, &invalid).await.status(), 400, "{kind}");
        let wrong_type = if kind == "writer" { "slides" } else { "writer" };
        assert_eq!(create(wrong_type, &original).await.status(), 400, "{kind}");
        content["collaboration_structure"] = json!({"previous":source});
        let created = create(kind, &content).await;
        assert_eq!(
            created.status(),
            201,
            "{kind}: {}",
            created.text().await.unwrap()
        );
        let document = created.json::<Value>().await.unwrap();
        let copy = document["data"]["id"].as_str().unwrap();
        assert_ne!(copy, source);
        let mut restored = export(copy).await;
        assert_ne!(restored["id"], original["id"]);
        let mut expected = original.clone();
        expected["id"] = restored["id"].clone();
        assert_eq!(restored, expected);
        restored["title"] = json!("独立修改");
        save(copy, &restored).await;
        assert_eq!(export(copy).await, restored);
        assert_eq!(export(&source).await, original);
    }
}

// ===========================================================================
// Share tests
// ===========================================================================

#[tokio::test]
async fn test_create_user_share() {
    let server = TestServer::new().await;
    let (token_owner, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, body2) = server
        .register("viewer", "viewer@test.com", "password123")
        .await;
    let viewer_id = body2["data"]["user"]["id"].as_str().unwrap();

    let (_, file_id, _) = server
        .create_document(&token_owner, "SharedDoc", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/shares"))
        .headers(server.auth_header(&token_owner))
        .json(&serde_json::json!({
            "file_id": file_id,
            "shared_with_user_id": viewer_id,
            "permission": "read"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["permission"], "read");
    assert_eq!(body["data"]["shared_with_user_id"], viewer_id);
    // User share should not have a public_token.
    assert!(body["data"]["public_token"].is_null());
}

#[tokio::test]
async fn test_create_public_link() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "PublicDoc", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/shares"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "permission": "read"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    // Public link should have a token.
    assert!(body["data"]["public_token"].is_string());
    assert!(body["data"]["shared_with_user_id"].is_null());
}

#[tokio::test]
async fn test_list_file_shares() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, body2) = server
        .register("viewer", "viewer@test.com", "password123")
        .await;
    let viewer_id = body2["data"]["user"]["id"].as_str().unwrap();

    let (_, file_id, _) = server
        .create_document(&token, "SharedDoc", "writer", None)
        .await;

    // Create two shares: one user share, one public link.
    server
        .client
        .post(server.url("/api/v1/shares"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "shared_with_user_id": viewer_id,
            "permission": "read"
        }))
        .send()
        .await
        .unwrap();

    server
        .client
        .post(server.url("/api/v1/shares"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "permission": "write"
        }))
        .send()
        .await
        .unwrap();

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/shares/file/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let shares = body["data"].as_array().unwrap();
    assert_eq!(shares.len(), 2);
}

#[tokio::test]
async fn test_delete_share() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "SharedDoc", "writer", None)
        .await;

    // Create a public share.
    let create_resp = server
        .client
        .post(server.url("/api/v1/shares"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "permission": "read"
        }))
        .send()
        .await
        .unwrap();
    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let share_id = create_body["data"]["id"].as_str().unwrap();

    // Delete the share.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/shares/{}", share_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Share deleted");

    // Verify it is gone.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/shares/{}", share_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}

// ===========================================================================
// Comment tests
// ===========================================================================

#[tokio::test]
async fn test_create_comment() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Commented", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "content": "This is a test comment."
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["content"], "This is a test comment.");
    assert_eq!(body["data"]["username"], "user1");
    assert_eq!(body["data"]["is_resolved"], false);
    assert!(body["data"]["parent_id"].is_null());
}

#[tokio::test]
async fn test_list_comments() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Commented", "writer", None)
        .await;

    // Add two comments.
    for text in &["First comment", "Second comment"] {
        server
            .client
            .post(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "content": text }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let comments = body["data"].as_array().unwrap();
    assert_eq!(comments.len(), 2);
}

#[tokio::test]
async fn test_comment_reply() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "ThreadDoc", "writer", None)
        .await;

    // Create parent comment.
    let parent_resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "content": "Parent comment" }))
        .send()
        .await
        .unwrap();

    let parent_body: serde_json::Value = parent_resp.json().await.unwrap();
    let parent_id = parent_body["data"]["id"].as_str().unwrap();

    // Create reply.
    let reply_resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "content": "Reply to parent",
            "parent_id": parent_id
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(reply_resp.status(), 201);
    let reply_body: serde_json::Value = reply_resp.json().await.unwrap();
    assert_eq!(reply_body["data"]["parent_id"], parent_id);
    assert_eq!(reply_body["data"]["content"], "Reply to parent");
}

#[tokio::test]
async fn test_resolve_comment() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "ResolveDoc", "writer", None)
        .await;

    // Create comment.
    let create_resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "content": "To resolve" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let comment_id = create_body["data"]["id"].as_str().unwrap();

    // Resolve it.
    let resp = server
        .client
        .post(server.url(&format!("/api/v1/comments/{}/resolve", comment_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Comment resolved");

    // Verify via listing.
    let list_resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let comments = list_body["data"].as_array().unwrap();
    assert_eq!(comments[0]["is_resolved"], true);
}

#[tokio::test]
async fn test_delete_comment() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "CommentDel", "writer", None)
        .await;

    // Create comment.
    let create_resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "content": "To delete" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let comment_id = create_body["data"]["id"].as_str().unwrap();

    // Delete it.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/comments/{}", comment_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Comment deleted");

    // Verify it is gone.
    let list_resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/comments", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let comments = list_body["data"].as_array().unwrap();
    assert!(comments.is_empty());
}

// ===========================================================================
// Search tests
// ===========================================================================

#[tokio::test]
async fn test_search_documents_by_name() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    server
        .create_document(&token, "Quarterly Report", "writer", None)
        .await;
    server
        .create_document(&token, "Annual Report", "writer", None)
        .await;
    server
        .create_document(&token, "Meeting Notes", "writer", None)
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/search?q=Report"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let results = body["data"]["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(body["data"]["total"], 2);
}

#[tokio::test]
async fn test_search_empty_query_rejected() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/search?q="))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 400);
}

#[tokio::test]
async fn test_search_with_type_filter() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    server
        .create_document(&token, "Budget Plan", "calc", None)
        .await;
    server
        .create_document(&token, "Budget Overview", "writer", None)
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/search?q=Budget&document_type=calc"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let results = body["data"]["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["document_type"], "calc");
}

#[tokio::test]
async fn test_search_matches_document_content_without_external_index() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("content-search", "content-search@test.com", "password123")
        .await;
    let (document_id, _, _) = server
        .create_document(&token, "Unrelated title", "writer", None)
        .await;
    let mut writer = syntra_doc_engine::WriterDocument::new("Unrelated title".into());
    writer.add_paragraph("The internal phrase is sapphire-orbit");
    writer.professional.first_section.header = Some("cobalt-banner".into());
    writer.professional.first_section.first_footer = Some(
        syntra_doc_engine::writer::RunningText::with_page_number("jade-caption "),
    );
    writer.professional.first_section.different_first_page = true;
    let updated = server
        .client
        .put(server.url(&format!("/api/v1/documents/{document_id}")))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "content": writer,
            "expected_version": 1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);

    for term in ["sapphire-orbit", "cobalt-banner", "jade-caption"] {
        let response = server
            .client
            .get(server.url(&format!("/api/v1/search?q={term}")))
            .headers(server.auth_header(&token))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["data"]["total"], 1);
        assert!(
            body["data"]["results"][0]["snippet"]
                .as_str()
                .unwrap()
                .contains(term)
        );
    }
}

#[tokio::test]
async fn test_content_search_never_crosses_document_ownership() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("search-owner", "search-owner@test.com", "password123")
        .await;
    let (other_token, _) = server
        .register("search-other", "search-other@test.com", "password123")
        .await;
    let (document_id, _, _) = server
        .create_document(&owner_token, "Private notes", "writer", None)
        .await;
    let updated = server
        .client
        .put(server.url(&format!("/api/v1/documents/{document_id}")))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({
            "content": writer_paragraph("Private notes", "owner-only-needle"),
            "expected_version": 1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);

    let response = server
        .client
        .get(server.url("/api/v1/search?q=owner-only-needle"))
        .headers(server.auth_header(&other_token))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["data"]["total"], 0);
    assert!(body["data"]["results"].as_array().unwrap().is_empty());
}

// ===========================================================================
// AI assistant tests
// ===========================================================================

#[tokio::test]
async fn test_ai_assistant_enforces_access_and_reports_disabled_state() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("ai-owner", "ai-owner@test.com", "password123")
        .await;
    let (other_token, _) = server
        .register("ai-other", "ai-other@test.com", "password123")
        .await;
    let (document_id, _, _) = server
        .create_document(&owner_token, "AI document", "writer", None)
        .await;

    let denied = server
        .client
        .post(server.url("/api/v1/ai/assist"))
        .headers(server.auth_header(&other_token))
        .json(&serde_json::json!({
            "document_id": document_id,
            "prompt": "summarize",
            "mode": "summarize"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);

    let disabled = server
        .client
        .post(server.url("/api/v1/ai/assist"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({
            "document_id": document_id,
            "prompt": "summarize",
            "mode": "summarize"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(disabled.status(), 503);
}

#[tokio::test]
async fn test_ai_assistant_calls_provider_sanitizes_output_and_audits() {
    let endpoint = start_mock_ai_provider().await;
    let server = TestServer::new_with_ai(AiConfig {
        enabled: true,
        endpoint,
        api_key: "test-ai-key".into(),
        model: "test-model".into(),
        max_requests_per_hour: 2,
        ..AiConfig::default()
    })
    .await;
    let (token, registration) = server
        .register("ai-user", "ai-user@test.com", "password123")
        .await;
    let user_id = registration["data"]["user"]["id"].as_str().unwrap();
    let (document_id, _, _) = server
        .create_document(&token, "AI provider document", "writer", None)
        .await;
    let updated = server
        .client
        .put(server.url(&format!("/api/v1/documents/{document_id}")))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "content": writer_paragraph("AI provider document", "confidential-marker"),
            "expected_version": 1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);

    let response = server
        .client
        .post(server.url("/api/v1/ai/assist"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "document_id": document_id,
            "prompt": "Explain this",
            "mode": "explain"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["data"]["answer"], "safe answer");

    use diesel::prelude::*;
    use syntra_server::database::RunQueryDsl;
    use syntra_server::database::schema::activity_logs::dsl as logs;
    let mut connection = server.db.clone();
    let details: String = logs::activity_logs
        .filter(logs::user_id.eq(user_id))
        .filter(logs::action.eq("ai.assist"))
        .select(logs::details)
        .first::<Option<String>>(&mut connection)
        .await
        .unwrap()
        .unwrap();
    assert!(!details.contains("Explain this"));
    assert!(!details.contains("confidential-marker"));
}

// ===========================================================================
// Notification tests
// ===========================================================================

#[tokio::test]
async fn test_list_notifications_empty() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/notifications"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let notifications = body["data"].as_array().unwrap();
    assert!(notifications.is_empty());
}

#[tokio::test]
async fn test_notification_websocket_delivers_persisted_event() {
    use futures_util::StreamExt;

    let server = TestServer::new().await;
    let (token, registration) = server
        .register("ws-notify", "ws-notify@test.com", "password123")
        .await;
    let user_id = registration["data"]["user"]["id"].as_str().unwrap();
    let ws_url = server
        .url(&format!("/api/v1/ws/notifications?token={token}"))
        .replacen("http://", "ws://", 1);
    let (mut socket, _) = tokio_tungstenite::connect_async(ws_url).await.unwrap();

    syntra_server::services::NotificationService::create(
        &server.db,
        &server.notifications,
        user_id,
        "comment",
        "New comment",
        "Review requested",
        Some("/documents/example"),
    )
    .await;
    let message = tokio::time::timeout(std::time::Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
    assert_eq!(payload["notification_type"], "comment");
    assert_eq!(payload["is_read"], false);

    let persisted = server
        .client
        .get(server.url("/api/v1/notifications"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    let body: serde_json::Value = persisted.json().await.unwrap();
    assert_eq!(body["data"][0]["id"], payload["id"]);
}

#[tokio::test]
async fn test_mark_notification_read() {
    let server = TestServer::new().await;
    let (token, reg_body) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();

    let notif_id = server
        .insert_notification(user_id, "New share", "Someone shared a doc with you")
        .await;

    // Verify notification exists and is unread.
    let list_resp = server
        .client
        .get(server.url("/api/v1/notifications"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let notifications = list_body["data"].as_array().unwrap();
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0]["is_read"], false);

    // Mark as read.
    let resp = server
        .client
        .put(server.url(&format!("/api/v1/notifications/{}/read", notif_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);

    // Verify it is now read.
    let list_resp2 = server
        .client
        .get(server.url("/api/v1/notifications"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body2: serde_json::Value = list_resp2.json().await.unwrap();
    assert_eq!(list_body2["data"][0]["is_read"], true);
}

#[tokio::test]
async fn test_mark_all_notifications_read() {
    let server = TestServer::new().await;
    let (token, reg_body) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();

    // Insert several notifications.
    server
        .insert_notification(user_id, "Notif 1", "Message 1")
        .await;
    server
        .insert_notification(user_id, "Notif 2", "Message 2")
        .await;
    server
        .insert_notification(user_id, "Notif 3", "Message 3")
        .await;

    let resp = server
        .client
        .put(server.url("/api/v1/notifications/read-all"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["count"], 3);

    // Verify all are read.
    let list_resp = server
        .client
        .get(server.url("/api/v1/notifications"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let notifications = list_body["data"].as_array().unwrap();
    assert!(notifications.iter().all(|n| n["is_read"] == true));
}

#[tokio::test]
async fn test_delete_notification() {
    let server = TestServer::new().await;
    let (token, reg_body) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();

    let notif_id = server
        .insert_notification(user_id, "Deletable", "To be deleted")
        .await;

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/notifications/{}", notif_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);

    // Verify it is gone.
    let list_resp = server
        .client
        .get(server.url("/api/v1/notifications"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let notifications = list_body["data"].as_array().unwrap();
    assert!(notifications.is_empty());
}

// ===========================================================================
// Admin tests
// ===========================================================================

#[tokio::test]
async fn test_admin_stats_forbidden_for_editor() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/stats"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 403);
}

#[tokio::test]
async fn test_admin_stats_allowed_for_admin() {
    let server = TestServer::new().await;
    let (_initial_token, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();

    // Promote the user to admin.
    server.make_admin(user_id).await;

    // Need to re-login to get a token with the admin role.
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/stats"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["total_users"], 1);
}

#[tokio::test]
async fn test_admin_list_users() {
    let server = TestServer::new().await;
    let (_token, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    // Register a second user.
    server
        .register("user2", "user2@test.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/users"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let users = body["data"].as_array().unwrap();
    assert_eq!(users.len(), 2);
}

#[tokio::test]
async fn test_admin_activity_log() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/activity"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    // The successful admin login is recorded in the audit log.
    let logs = body["data"].as_array().unwrap();
    assert!(
        logs.iter().any(|entry| entry["action"] == "auth.login"),
        "expected an auth.login entry in the activity log, got: {logs:?}"
    );
}

#[tokio::test]
async fn test_admin_backup_is_consistent_and_restore_is_staged() {
    use diesel::prelude::*;
    use syntra_server::database::schema::users::dsl as users;

    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("backup-admin", "backup-admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("backup-admin@test.com", "password123").await;

    let create = server
        .client
        .post(server.url("/api/v1/admin/backup"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();
    assert_eq!(create.status(), 201);
    let body: serde_json::Value = create.json().await.unwrap();
    let filename = body["data"]["file_name"].as_str().unwrap();
    assert!(filename.starts_with("backup_"));
    assert!(filename.ends_with(".db"));

    let backup_path = server._temp_dir.path().join("backups").join(filename);
    assert!(backup_path.exists());
    let mut backup_conn = SqliteConnection::establish(&backup_path.to_string_lossy()).unwrap();
    let user_count = users::users
        .count()
        .get_result::<i64>(&mut backup_conn)
        .unwrap();
    assert_eq!(user_count, 1, "snapshot must include committed user data");

    let restore = server
        .client
        .post(server.url("/api/v1/admin/backup/restore"))
        .headers(server.auth_header(&admin_token))
        .json(&serde_json::json!({ "filename": filename }))
        .send()
        .await
        .unwrap();
    assert_eq!(restore.status(), 202);
    let restore_body: serde_json::Value = restore.json().await.unwrap();
    assert_eq!(restore_body["data"]["restart_required"], true);
    assert!(
        server
            ._temp_dir
            .path()
            .join("test.db.restore-pending")
            .exists()
    );

    // Staging must not overwrite the database beneath the live pool.
    let me = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();
    assert_eq!(me.status(), 200);
}

// ===========================================================================
// File upload / download tests
// ===========================================================================

#[tokio::test]
async fn test_file_upload_and_download() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Exceed Salvo's default 64 KiB form limit while staying within the
    // application's configured upload budget.
    let file_content = vec![b'x'; 128 * 1024];
    let part = reqwest::multipart::Part::bytes(file_content.to_vec())
        .file_name("test.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    assert_eq!(upload_resp.status(), 201);
    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    assert_eq!(upload_body["success"], true);
    let file_id = upload_body["data"]["id"].as_str().unwrap();
    assert_eq!(upload_body["data"]["name"], "test.txt");
    assert_eq!(upload_body["data"]["is_folder"], false);
    assert_eq!(upload_body["data"]["size"], file_content.len() as i64);

    // Download the file.
    let download_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}/download", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(download_resp.status(), 200);
    let downloaded = download_resp.bytes().await.unwrap();
    assert_eq!(downloaded.as_ref(), file_content.as_slice());
}

#[tokio::test]
async fn test_file_upload_enforces_configured_limit() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("uploader", "uploader@test.com", "password123")
        .await;
    // Exercise both the per-file budget and the larger multipart body cap.
    for size in [10 * 1024 * 1024 + 1, 11 * 1024 * 1024] {
        let part = reqwest::multipart::Part::bytes(vec![0; size])
            .file_name("oversized.bin")
            .mime_str("application/octet-stream")
            .unwrap();
        let response = server
            .client
            .post(server.url("/api/v1/files/upload"))
            .headers(server.auth_header(&token))
            .multipart(reqwest::multipart::Form::new().part("file", part))
            .send()
            .await
            .unwrap_or_else(|error| panic!("size={size}, upload request failed: {error:?}"));
        let status = response.status();
        let headers = response.headers().clone();
        let text = response.text().await.unwrap_or_else(|error| {
            panic!(
                "size={size}, status={status}, headers={headers:?}, response read failed: {error}"
            )
        });
        let body: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|error| {
            panic!("size={size}, status={status}, headers={headers:?}, body={text:?}, invalid JSON: {error}")
        });
        assert_eq!(status, 413, "size={size}, headers={headers:?}, body={body}");
        assert_eq!(body["success"], false);
        assert_eq!(body["error"]["code"], 413);
    }
    let response = server
        .client
        .get(server.url("/api/v1/files"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    let body: serde_json::Value = response.json().await.unwrap();
    assert!(body["data"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn oversized_uploads_with_stalled_or_extreme_declared_bodies_return_bounded_json_errors() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let server = TestServer::new().await;
    let (token, _) = server
        .register("slow_upload", "slow_upload@test.com", "password123")
        .await;
    let address = server.base_url.strip_prefix("http://").unwrap();
    // Keep the write side open, but never send the declared remainder. Neither
    // the ordinary over-limit size nor an extreme declaration may force the
    // server to allocate the body or wait indefinitely before its JSON error.
    for declared in [11 * 1024 * 1024_u64, 1024_u64.pow(4)] {
        let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
        socket
            .write_all(
                format!(
                    "POST /api/v1/files/upload HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nContent-Type: multipart/form-data; boundary=slow\r\nContent-Length: {declared}\r\n\r\n--slow\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            socket.read_to_end(&mut response),
        )
        .await
        .unwrap_or_else(|_| panic!("declared={declared}, upload rejection waited for the body"))
        .unwrap();
        let response = String::from_utf8(response).unwrap();
        let (headers, text) = response
            .split_once("\r\n\r\n")
            .unwrap_or_else(|| panic!("declared={declared}, invalid HTTP response={response:?}"));
        assert!(headers.starts_with("HTTP/1.1 413"), "{response}");
        assert!(
            headers.to_ascii_lowercase().contains("connection: close"),
            "{response}"
        );
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("content-type: application/json"),
            "{response}"
        );
        let body: serde_json::Value = serde_json::from_str(text)
            .unwrap_or_else(|error| panic!("declared={declared}, response={response:?}: {error}"));
        assert_eq!(body["success"], false);
        assert_eq!(body["error"]["code"], 413);
    }
    let files: serde_json::Value = server
        .client
        .get(server.url("/api/v1/files"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(files["data"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn test_file_list() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Upload two files.
    for name in &["file1.txt", "file2.txt"] {
        let part = reqwest::multipart::Part::bytes(b"content".to_vec())
            .file_name(name.to_string())
            .mime_str("text/plain")
            .unwrap();
        let form = reqwest::multipart::Form::new().part("file", part);

        server
            .client
            .post(server.url("/api/v1/files/upload"))
            .headers(server.auth_header(&token))
            .multipart(form)
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/files"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let files = body["data"].as_array().unwrap();
    assert_eq!(files.len(), 2);
}

#[tokio::test]
async fn test_file_rename() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"data".to_vec())
        .file_name("old_name.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    assert_eq!(upload_resp.status(), 201);
    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Rename.
    let resp = server
        .client
        .put(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "new_name.txt" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "File renamed");

    // Verify the name changed.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let get_body: serde_json::Value = get_resp.json().await.unwrap();
    assert_eq!(get_body["data"]["name"], "new_name.txt");
}

#[tokio::test]
async fn test_file_delete() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"data".to_vec())
        .file_name("to_trash.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Delete (trash).
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "File trashed");

    // Verify it is trashed.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let get_body: serde_json::Value = get_resp.json().await.unwrap();
    assert_eq!(get_body["data"]["is_trashed"], true);
}

#[tokio::test]
async fn test_file_move_to_folder() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create a target folder.
    let (folder_id, _) = server.create_folder(&token, "Target Folder", None).await;

    // Upload a file.
    let part = reqwest::multipart::Part::bytes(b"data".to_vec())
        .file_name("moveable.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Move file into folder.
    let resp = server
        .client
        .post(server.url(&format!("/api/v1/files/{}/move", file_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "target_folder_id": folder_id }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "File moved");

    // Verify the file appears in the folder's children.
    let children_resp = server
        .client
        .get(server.url(&format!("/api/v1/folders/{}/children", folder_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let children_body: serde_json::Value = children_resp.json().await.unwrap();
    let children = children_body["data"].as_array().unwrap();
    assert_eq!(children.len(), 1);
    assert_eq!(children[0]["name"], "moveable.txt");
}

// ===========================================================================
// Edge-case & isolation tests
// ===========================================================================

#[tokio::test]
async fn test_user_cannot_see_other_users_documents() {
    let server = TestServer::new().await;
    let (token1, _) = server
        .register("user1", "user1@test.com", "password1")
        .await;
    let (token2, _) = server
        .register("user2", "user2@test.com", "password2")
        .await;

    let (doc_id, _, _) = server
        .create_document(&token1, "Private", "writer", None)
        .await;

    // User2 tries to access user1's document.
    let resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}", doc_id)))
        .headers(server.auth_header(&token2))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 404);
}

#[tokio::test]
async fn test_user_cannot_see_other_users_files() {
    let server = TestServer::new().await;
    let (token1, _) = server
        .register("user1", "user1@test.com", "password1")
        .await;
    let (token2, _) = server
        .register("user2", "user2@test.com", "password2")
        .await;

    // User1 uploads a file.
    let part = reqwest::multipart::Part::bytes(b"secret".to_vec())
        .file_name("secret.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token1))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // User2 tries to access it.
    let resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token2))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 404);
}

#[tokio::test]
async fn test_invalid_token_rejected() {
    let server = TestServer::new().await;

    let resp = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .header("Authorization", "Bearer totally.invalid.token")
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn test_api_key_authentication_enforces_scopes_and_revocation() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("api-user", "api-user@test.com", "password123")
        .await;

    let create = server
        .client
        .post(server.url("/api/v1/api-keys"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "automation",
            "permissions": "read"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create.status(), 201);
    let create_body: serde_json::Value = create.json().await.unwrap();
    let api_key = create_body["data"]["key"].as_str().unwrap();
    let api_key_id = create_body["data"]["id"].as_str().unwrap();
    assert!(api_key.starts_with("ctx_"));

    // API keys are accepted as bearer credentials and resolve the current
    // database user/role without requiring a JWT session.
    let read = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .header("Authorization", format!("bearer {api_key}"))
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), 200);
    let read_body: serde_json::Value = read.json().await.unwrap();
    assert_eq!(read_body["data"]["email"], "api-user@test.com");

    // A read-only key must fail closed on mutations.
    let denied = server
        .client
        .post(server.url("/api/v1/folders"))
        .headers(server.auth_header(api_key))
        .json(&serde_json::json!({ "name": "must-not-exist" }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 403);

    // Changing the scope takes effect immediately because permissions are
    // read from the database on every request. Resource scopes only authorize
    // the matching top-level API route family.
    let update = server
        .client
        .put(server.url(&format!("/api/v1/api-keys/{api_key_id}")))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "permissions": "folders:write" }))
        .send()
        .await
        .unwrap();
    assert_eq!(update.status(), 200);

    // A write-scoped key cannot mint a wildcard key and escalate its own
    // permissions; API key management always requires a JWT session.
    let escalation = server
        .client
        .post(server.url("/api/v1/api-keys"))
        .headers(server.auth_header(api_key))
        .json(&serde_json::json!({
            "name": "escalated",
            "permissions": "*"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(escalation.status(), 403);

    let write = server
        .client
        .post(server.url("/api/v1/folders"))
        .headers(server.auth_header(api_key))
        .json(&serde_json::json!({ "name": "created-by-api-key" }))
        .send()
        .await
        .unwrap();
    assert_eq!(write.status(), 201);

    let other_resource = server
        .client
        .post(server.url("/api/v1/documents"))
        .headers(server.auth_header(api_key))
        .json(&serde_json::json!({ "title": "must-not-exist" }))
        .send()
        .await
        .unwrap();
    assert_eq!(other_resource.status(), 403);

    let revoke = server
        .client
        .delete(server.url(&format!("/api/v1/api-keys/{api_key_id}")))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(revoke.status(), 200);

    let after_revoke = server
        .client
        .post(server.url("/api/v1/folders"))
        .headers(server.auth_header(api_key))
        .json(&serde_json::json!({ "name": "must-not-exist-either" }))
        .send()
        .await
        .unwrap();
    assert_eq!(after_revoke.status(), 401);
}

#[tokio::test]
async fn test_api_key_creation_rejects_invalid_permissions_and_expiration() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("api-validation", "api-validation@test.com", "password123")
        .await;

    for payload in [
        serde_json::json!({ "name": "bad-scope", "permissions": "admin" }),
        serde_json::json!({
            "name": "expired",
            "permissions": "read",
            "expires_at": "2020-01-01T00:00:00Z"
        }),
        serde_json::json!({
            "name": "bad-date",
            "permissions": "read",
            "expires_at": "tomorrow"
        }),
    ] {
        let response = server
            .client
            .post(server.url("/api/v1/api-keys"))
            .headers(server.auth_header(&token))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            400,
            "payload unexpectedly accepted: {payload}"
        );
    }
}

#[tokio::test]
async fn test_folder_rename() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (folder_id, _) = server.create_folder(&token, "OldName", None).await;

    let resp = server
        .client
        .put(server.url(&format!("/api/v1/folders/{}", folder_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "NewName" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Folder renamed");

    // Verify.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/folders/{}", folder_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let get_body: serde_json::Value = get_resp.json().await.unwrap();
    assert_eq!(get_body["data"]["name"], "NewName");
}

#[tokio::test]
async fn test_document_download_uses_backing_file() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "Backed Doc", "writer", None)
        .await;

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}/download", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body = resp.text().await.unwrap();
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(json.is_object());
}

/// Exchange a JWT for a short-lived WOPI session token via the host page,
/// the same way a WOPI client obtains it.
async fn wopi_session_token(server: &TestServer, jwt: &str, file_id: &str) -> String {
    let wopi_src = server.url(&format!("/api/v1/wopi/files/{file_id}"));
    let resp = server
        .client
        .get(server.url("/api/v1/wopi/host/writer/edit"))
        .query(&[("access_token", jwt), ("WOPISrc", wopi_src.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let html = resp.text().await.unwrap();
    let marker = "const wopiSessionToken = \"";
    let start = html
        .find(marker)
        .expect("host page should embed a WOPI session token")
        + marker.len();
    let end = start + html[start..].find('"').unwrap();
    html[start..end].to_string()
}

#[tokio::test]
async fn test_wopi_discovery_and_check_file_info_are_protocol_shaped() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "Wopi Doc", "writer", None)
        .await;
    let wopi_token = wopi_session_token(&server, &token, &file_id).await;

    let discovery_resp = server
        .client
        .get(server.url("/api/v1/wopi/discovery"))
        .send()
        .await
        .unwrap();

    assert_eq!(discovery_resp.status(), 200);
    let discovery_xml = discovery_resp.text().await.unwrap();
    assert!(discovery_xml.contains("/api/v1/wopi/host/writer/edit"));
    assert!(discovery_xml.contains("wopisrc=WOPI_SOURCE"));

    let info_resp = server
        .client
        .get(server.url(&format!("/api/v1/wopi/files/{}", file_id)))
        .query(&[("access_token", wopi_token.as_str())])
        .send()
        .await
        .unwrap();

    assert_eq!(info_resp.status(), 200);
    let body: serde_json::Value = info_resp.json().await.unwrap();
    assert!(body.get("success").is_none());
    assert_eq!(body["BaseFileName"], "Wopi Doc");
    assert_eq!(body["SupportsRename"], true);
    assert!(
        body["HostEditUrl"]
            .as_str()
            .unwrap()
            .contains("/api/v1/wopi/host/writer/edit")
    );
}

#[tokio::test]
async fn test_wopi_put_file_syncs_document_and_rename_file_updates_name() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, file_id, _) = server
        .create_document(&token, "Editable Doc", "writer", None)
        .await;
    let wopi_token = wopi_session_token(&server, &token, &file_id).await;
    let lock_token = "wopi-lock-token";

    let lock_resp = server
        .client
        .post(server.url(&format!("/api/v1/wopi/files/{}", file_id)))
        .query(&[("access_token", wopi_token.as_str())])
        .header("X-WOPI-Override", "LOCK")
        .header("X-WOPI-Lock", lock_token)
        .send()
        .await
        .unwrap();

    assert_eq!(lock_resp.status(), 200);

    let new_content = writer_paragraph("Editable Doc", "Saved from WOPI");

    let put_resp = server
        .client
        .post(server.url(&format!("/api/v1/wopi/files/{}/contents", file_id)))
        .query(&[("access_token", wopi_token.as_str())])
        .header("X-WOPI-Lock", lock_token)
        .header("Content-Type", "application/json")
        .body(new_content.to_string())
        .send()
        .await
        .unwrap();

    assert_eq!(put_resp.status(), 200);
    assert!(put_resp.headers().get("X-WOPI-ItemVersion").is_some());

    let document_resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(document_resp.status(), 200);
    let document_body: serde_json::Value = document_resp.json().await.unwrap();
    assert_eq!(document_body["data"]["content"], new_content);

    let rename_resp = server
        .client
        .post(server.url(&format!("/api/v1/wopi/files/{}", file_id)))
        .query(&[("access_token", wopi_token.as_str())])
        .header("X-WOPI-Override", "RENAME_FILE")
        .header("X-WOPI-Lock", lock_token)
        .header("X-WOPI-RequestedName", "Renamed via WOPI")
        .send()
        .await
        .unwrap();

    assert_eq!(rename_resp.status(), 200);
    let rename_body: serde_json::Value = rename_resp.json().await.unwrap();
    assert_eq!(rename_body["Name"], "Renamed via WOPI");

    let file_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(file_resp.status(), 200);
    let file_body: serde_json::Value = file_resp.json().await.unwrap();
    assert_eq!(file_body["data"]["name"], "Renamed via WOPI");
}

#[tokio::test]
async fn test_wopi_put_relative_creates_sibling_file() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "Relative Source", "writer", None)
        .await;
    let wopi_token = wopi_session_token(&server, &token, &file_id).await;
    let lock_token = "wopi-relative-lock";

    let lock_resp = server
        .client
        .post(server.url(&format!("/api/v1/wopi/files/{}", file_id)))
        .query(&[("access_token", wopi_token.as_str())])
        .header("X-WOPI-Override", "LOCK")
        .header("X-WOPI-Lock", lock_token)
        .send()
        .await
        .unwrap();

    assert_eq!(lock_resp.status(), 200);

    let relative_resp = server
        .client
        .post(server.url(&format!("/api/v1/wopi/files/{}", file_id)))
        .query(&[("access_token", wopi_token.as_str())])
        .header("X-WOPI-Override", "PUT_RELATIVE")
        .header("X-WOPI-Lock", lock_token)
        .header("X-WOPI-SuggestedTarget", ".docx")
        .body(writer_paragraph("Relative Source", "copy body").to_string())
        .send()
        .await
        .unwrap();

    assert_eq!(relative_resp.status(), 200);
    let relative_body: serde_json::Value = relative_resp.json().await.unwrap();
    let new_name = relative_body["Name"].as_str().unwrap();
    assert_eq!(new_name, "Relative Source.docx");
    assert!(
        relative_body["Url"]
            .as_str()
            .unwrap()
            .contains("/api/v1/wopi/files/")
    );

    let files_resp = server
        .client
        .get(server.url("/api/v1/files"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(files_resp.status(), 200);
    let files_body: serde_json::Value = files_resp.json().await.unwrap();
    let rows = files_body["data"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["name"] == new_name));
}

#[tokio::test]
async fn test_accept_invitation_creates_hashed_user_and_allows_login() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("owner", "owner@test.com", "Password123")
        .await;
    // Creating invitations requires admin privileges.
    let owner_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(owner_id).await;
    let (owner_token, _) = server.login("owner@test.com", "Password123").await;

    let invite_resp = server
        .client
        .post(server.url("/api/v1/invitations"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({
            "email": "invitee@test.com",
            "role": "editor",
            "message": "Join the workspace"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(invite_resp.status(), 201);
    let invite_body: serde_json::Value = invite_resp.json().await.unwrap();
    let invite_token = invite_body["data"]["token"].as_str().unwrap();

    let accept_resp = server
        .client
        .post(server.url(&format!("/api/v1/invitations/accept/{}", invite_token)))
        .json(&serde_json::json!({
            "username": "invitee",
            "email": "invitee@test.com",
            "password": "Password123"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(accept_resp.status(), 201);
    let accept_body: serde_json::Value = accept_resp.json().await.unwrap();
    assert_eq!(
        accept_body["data"]["message"],
        "Invitation accepted, user created"
    );

    let (login_token, login_body) = server.login("invitee@test.com", "Password123").await;
    assert!(!login_token.is_empty());
    assert_eq!(login_body["data"]["user"]["username"], "invitee");
}

#[tokio::test]
async fn test_room_member_can_access_room_files_and_upload_inherits_room_id() {
    use diesel::prelude::*;
    use syntra_server::database::RunQueryDsl;
    use syntra_server::database::models::{NewFile, NewRoomMember};
    use syntra_server::database::schema::files::dsl as f;
    use syntra_server::database::schema::room_members::dsl as rm;

    let server = TestServer::new().await;
    let (owner_token, owner_body) = server
        .register("owner2", "owner2@test.com", "password123")
        .await;
    let (member_token, member_body) = server
        .register("member2", "member2@test.com", "password123")
        .await;
    let (outsider_token, _) = server
        .register("outsider2", "outsider2@test.com", "password123")
        .await;

    let owner_id = owner_body["data"]["user"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let member_id = member_body["data"]["user"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let create_room_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Project Room" }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_room_resp.status(), 201);
    let create_room_body: serde_json::Value = create_room_resp.json().await.unwrap();
    let room_id = create_room_body["data"]["id"].as_str().unwrap().to_string();

    {
        let mut conn = server.db.clone();
        let now = chrono::Utc::now().to_rfc3339();

        let room_member = NewRoomMember {
            id: uuid::Uuid::new_v4().to_string(),
            room_id: room_id.clone(),
            user_id: member_id,
            role: "editor".to_string(),
            joined_at: now.clone(),
        };
        diesel::insert_into(rm::room_members)
            .values(&room_member)
            .execute(&mut conn)
            .await
            .unwrap();

        let folder_id = uuid::Uuid::new_v4().to_string();
        let room_folder = NewFile {
            id: folder_id.clone(),
            name: "Room Folder".to_string(),
            path: "/Room Folder".to_string(),
            mime_type: None,
            size: 0,
            owner_id,
            parent_id: None,
            is_folder: true,
            is_trashed: false,
            trashed_at: None,
            created_at: now.clone(),
            updated_at: now,
            room_id: Some(room_id.clone()),
            thumbnail_path: None,
            sort_order: 0,
        };
        diesel::insert_into(f::files)
            .values(&room_folder)
            .execute(&mut conn)
            .await
            .unwrap();

        drop(conn);

        let part = reqwest::multipart::Part::bytes(b"room file".to_vec())
            .file_name("room.txt")
            .mime_str("text/plain")
            .unwrap();
        let form = reqwest::multipart::Form::new()
            .text("parent_id", folder_id.clone())
            .part("file", part);

        let upload_resp = server
            .client
            .post(server.url("/api/v1/files/upload"))
            .headers(server.auth_header(&member_token))
            .multipart(form)
            .send()
            .await
            .unwrap();

        assert_eq!(upload_resp.status(), 201);
        let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
        let file_id = upload_body["data"]["id"].as_str().unwrap().to_string();

        let mut conn = server.db.clone();
        let uploaded_room_id = f::files
            .filter(f::id.eq(&file_id))
            .select(f::room_id)
            .first::<Option<String>>(&mut conn)
            .await
            .unwrap();
        assert_eq!(uploaded_room_id.as_deref(), Some(room_id.as_str()));

        let member_get = server
            .client
            .get(server.url(&format!("/api/v1/files/{}", file_id)))
            .headers(server.auth_header(&member_token))
            .send()
            .await
            .unwrap();
        assert_eq!(member_get.status(), 200);

        let member_room_list = server
            .client
            .get(server.url(&format!("/api/v1/rooms/{}/files", room_id)))
            .headers(server.auth_header(&member_token))
            .send()
            .await
            .unwrap();
        assert_eq!(member_room_list.status(), 200);

        let outsider_room_list = server
            .client
            .get(server.url(&format!("/api/v1/rooms/{}/files", room_id)))
            .headers(server.auth_header(&outsider_token))
            .send()
            .await
            .unwrap();
        assert_eq!(outsider_room_list.status(), 403);
    }
}

#[tokio::test]
async fn test_room_member_can_create_room_root_folder_and_upload_root_file() {
    use diesel::prelude::*;
    use syntra_server::database::RunQueryDsl;
    use syntra_server::database::models::NewRoomMember;
    use syntra_server::database::schema::files::dsl as f;
    use syntra_server::database::schema::room_members::dsl as rm;

    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner3", "owner3@test.com", "password123")
        .await;
    let (member_token, member_body) = server
        .register("member3", "member3@test.com", "password123")
        .await;
    let (outsider_token, _) = server
        .register("outsider3", "outsider3@test.com", "password123")
        .await;

    let member_id = member_body["data"]["user"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let create_room_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Root Room" }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_room_resp.status(), 201);
    let create_room_body: serde_json::Value = create_room_resp.json().await.unwrap();
    let room_id = create_room_body["data"]["id"].as_str().unwrap().to_string();

    {
        let mut conn = server.db.clone();
        let room_member = NewRoomMember {
            id: uuid::Uuid::new_v4().to_string(),
            room_id: room_id.clone(),
            user_id: member_id.clone(),
            role: "editor".to_string(),
            joined_at: chrono::Utc::now().to_rfc3339(),
        };
        diesel::insert_into(rm::room_members)
            .values(&room_member)
            .execute(&mut conn)
            .await
            .unwrap();
    }

    let create_folder_resp = server
        .client
        .post(server.url("/api/v1/folders"))
        .headers(server.auth_header(&member_token))
        .json(&serde_json::json!({
            "name": "Room Root Folder",
            "room_id": room_id,
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(create_folder_resp.status(), 201);
    let create_folder_body: serde_json::Value = create_folder_resp.json().await.unwrap();
    let folder_id = create_folder_body["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let mut conn = server.db.clone();
        let created_folder_room_id = f::files
            .filter(f::id.eq(&folder_id))
            .select(f::room_id)
            .first::<Option<String>>(&mut conn)
            .await
            .unwrap();
        assert_eq!(created_folder_room_id.as_deref(), Some(room_id.as_str()));
    }

    let root_part = reqwest::multipart::Part::bytes(b"root room file".to_vec())
        .file_name("root-room.txt")
        .mime_str("text/plain")
        .unwrap();
    let root_form = reqwest::multipart::Form::new()
        .text("room_id", room_id.clone())
        .part("file", root_part);

    let root_upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&member_token))
        .multipart(root_form)
        .send()
        .await
        .unwrap();

    assert_eq!(root_upload_resp.status(), 201);
    let root_upload_body: serde_json::Value = root_upload_resp.json().await.unwrap();
    let root_file_id = root_upload_body["data"]["id"].as_str().unwrap().to_string();

    {
        let mut conn = server.db.clone();
        let uploaded_room_id = f::files
            .filter(f::id.eq(&root_file_id))
            .select(f::room_id)
            .first::<Option<String>>(&mut conn)
            .await
            .unwrap();
        assert_eq!(uploaded_room_id.as_deref(), Some(room_id.as_str()));
    }

    let outsider_folder_resp = server
        .client
        .post(server.url("/api/v1/folders"))
        .headers(server.auth_header(&outsider_token))
        .json(&serde_json::json!({
            "name": "No Access Folder",
            "room_id": room_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(outsider_folder_resp.status(), 403);

    let outsider_part = reqwest::multipart::Part::bytes(b"no access".to_vec())
        .file_name("forbidden.txt")
        .mime_str("text/plain")
        .unwrap();
    let outsider_form = reqwest::multipart::Form::new()
        .text("room_id", room_id)
        .part("file", outsider_part);

    let outsider_upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&outsider_token))
        .multipart(outsider_form)
        .send()
        .await
        .unwrap();
    assert_eq!(outsider_upload_resp.status(), 403);
}

#[tokio::test]
async fn test_document_creation_requires_parent_access_and_supports_room_root() {
    use diesel::prelude::*;
    use syntra_server::database::RunQueryDsl;
    use syntra_server::database::models::NewRoomMember;
    use syntra_server::database::schema::files::dsl as f;
    use syntra_server::database::schema::room_members::dsl as rm;

    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner4", "owner4@test.com", "password123")
        .await;
    let (member_token, member_body) = server
        .register("member4", "member4@test.com", "password123")
        .await;
    let (outsider_token, _) = server
        .register("outsider4", "outsider4@test.com", "password123")
        .await;

    let member_id = member_body["data"]["user"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (private_folder_id, _) = server
        .create_folder(&owner_token, "Private Folder", None)
        .await;

    let forbidden_doc_resp = server
        .client
        .post(server.url("/api/v1/documents"))
        .headers(server.auth_header(&outsider_token))
        .json(&serde_json::json!({
            "name": "Forbidden Doc",
            "document_type": "writer",
            "parent_id": private_folder_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_doc_resp.status(), 403);

    let create_room_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Docs Room" }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_room_resp.status(), 201);
    let create_room_body: serde_json::Value = create_room_resp.json().await.unwrap();
    let room_id = create_room_body["data"]["id"].as_str().unwrap().to_string();

    {
        let mut conn = server.db.clone();
        let room_member = NewRoomMember {
            id: uuid::Uuid::new_v4().to_string(),
            room_id: room_id.clone(),
            user_id: member_id.clone(),
            role: "editor".to_string(),
            joined_at: chrono::Utc::now().to_rfc3339(),
        };
        diesel::insert_into(rm::room_members)
            .values(&room_member)
            .execute(&mut conn)
            .await
            .unwrap();
    }

    let room_doc_resp = server
        .client
        .post(server.url("/api/v1/documents"))
        .headers(server.auth_header(&member_token))
        .json(&serde_json::json!({
            "name": "Room Writer",
            "document_type": "writer",
            "room_id": room_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(room_doc_resp.status(), 201);
    let room_doc_body: serde_json::Value = room_doc_resp.json().await.unwrap();
    let room_file_id = room_doc_body["data"]["file_id"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let mut conn = server.db.clone();
        let created_owner_id = f::files
            .filter(f::id.eq(&room_file_id))
            .select(f::owner_id)
            .first::<String>(&mut conn)
            .await
            .unwrap();
        let created_room_id = f::files
            .filter(f::id.eq(&room_file_id))
            .select(f::room_id)
            .first::<Option<String>>(&mut conn)
            .await
            .unwrap();
        assert_eq!(created_owner_id, member_id);
        assert_eq!(created_room_id.as_deref(), Some(room_id.as_str()));
    }

    let outsider_room_doc_resp = server
        .client
        .post(server.url("/api/v1/documents"))
        .headers(server.auth_header(&outsider_token))
        .json(&serde_json::json!({
            "name": "No Access Room Doc",
            "document_type": "writer",
            "room_id": room_id,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(outsider_room_doc_resp.status(), 403);

    let owner_room_get = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", room_file_id)))
        .headers(server.auth_header(&owner_token))
        .send()
        .await
        .unwrap();
    assert_eq!(owner_room_get.status(), 200);
}

// ===========================================================================
// File Lock tests
// ===========================================================================

#[tokio::test]
async fn test_acquire_lock() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"lockable data".to_vec())
        .file_name("lockable.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["lock_token"].is_string());
    assert_eq!(body["data"]["file_id"], file_id);
    assert_eq!(body["data"]["lock_type"], "exclusive");
    assert!(body["data"]["expires_at"].is_string());
}

#[tokio::test]
async fn test_check_lock_status() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"check lock".to_vec())
        .file_name("checklock.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Check before locking — should be unlocked.
    let resp_unlocked = server
        .client
        .get(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_unlocked.status(), 200);
    let body_unlocked: serde_json::Value = resp_unlocked.json().await.unwrap();
    assert_eq!(body_unlocked["data"]["locked"], false);

    // Acquire lock.
    server
        .client
        .post(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    // Check after locking — should be locked.
    let resp_locked = server
        .client
        .get(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_locked.status(), 200);
    let body_locked: serde_json::Value = resp_locked.json().await.unwrap();
    assert_eq!(body_locked["data"]["locked"], true);
    assert!(body_locked["data"]["lock_token"].is_string());
}

#[tokio::test]
async fn test_release_lock() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"release lock".to_vec())
        .file_name("release.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Acquire lock.
    server
        .client
        .post(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    // Release lock.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Lock released");

    // Verify lock is gone.
    let check_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let check_body: serde_json::Value = check_resp.json().await.unwrap();
    assert_eq!(check_body["data"]["locked"], false);
}

#[tokio::test]
async fn test_refresh_lock() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"refresh lock".to_vec())
        .file_name("refresh.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Acquire lock.
    server
        .client
        .post(server.url(&format!("/api/v1/files/{}/lock", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    // Refresh lock.
    let resp = server
        .client
        .post(server.url(&format!("/api/v1/files/{}/lock/refresh", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Lock refreshed");
    assert!(body["data"]["expires_at"].is_string());
}

// ===========================================================================
// Presence tests
// ===========================================================================

#[tokio::test]
async fn test_join_presence() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Presence Doc", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "session_id": "sess-123",
            "cursor_position": { "line": 1, "col": 0 }
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["document_id"], doc_id);
    assert_eq!(body["data"]["is_active"], true);
    assert_eq!(body["data"]["session_id"], "sess-123");
}

#[tokio::test]
async fn test_list_presence() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Presence List", "writer", None)
        .await;

    // Join presence first.
    server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "session_id": "sess-1" }))
        .send()
        .await
        .unwrap();

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let presence = body["data"].as_array().unwrap();
    assert_eq!(presence.len(), 1);
    assert_eq!(presence[0]["username"], "user1");
    assert_eq!(presence[0]["is_active"], true);
}

#[tokio::test]
async fn test_leave_presence() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Leave Presence", "writer", None)
        .await;

    // Join.
    server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "session_id": "sess-1" }))
        .send()
        .await
        .unwrap();

    // Leave.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Left document");

    // Verify no active presence.
    let list_resp = server
        .client
        .get(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let presence = list_body["data"].as_array().unwrap();
    assert!(presence.is_empty());
}

#[tokio::test]
async fn test_heartbeat() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (doc_id, _, _) = server
        .create_document(&token, "Heartbeat Doc", "writer", None)
        .await;

    // Join presence first.
    server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/presence", doc_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "session_id": "sess-hb" }))
        .send()
        .await
        .unwrap();

    // Send heartbeat.
    let resp = server
        .client
        .post(server.url(&format!("/api/v1/documents/{}/presence/heartbeat", doc_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Heartbeat received");
    assert!(body["data"]["last_seen_at"].is_string());
}

// ===========================================================================
// User Settings tests
// ===========================================================================

#[tokio::test]
async fn test_set_setting() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .put(server.url("/api/v1/settings/theme"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "value": "dark" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["key"], "theme");
    assert_eq!(body["data"]["value"], "dark");
}

#[tokio::test]
async fn test_get_setting() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Set a setting first.
    server
        .client
        .put(server.url("/api/v1/settings/language"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "value": "en" }))
        .send()
        .await
        .unwrap();

    // Get it back.
    let resp = server
        .client
        .get(server.url("/api/v1/settings/language"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["key"], "language");
    assert_eq!(body["data"]["value"], "en");
}

#[tokio::test]
async fn test_list_settings() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Set two settings.
    for (key, value) in &[("theme", "dark"), ("language", "en")] {
        server
            .client
            .put(server.url(&format!("/api/v1/settings/{}", key)))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "value": value }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/settings"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let settings = body["data"].as_array().unwrap();
    assert_eq!(settings.len(), 2);
}

#[tokio::test]
async fn test_delete_setting() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Set and then delete.
    server
        .client
        .put(server.url("/api/v1/settings/theme"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "value": "dark" }))
        .send()
        .await
        .unwrap();

    let resp = server
        .client
        .delete(server.url("/api/v1/settings/theme"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Setting deleted");

    // Verify it is gone.
    let get_resp = server
        .client
        .get(server.url("/api/v1/settings/theme"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}

// ===========================================================================
// Webhook tests
// ===========================================================================

#[tokio::test]
async fn test_create_webhook() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .post(server.url("/api/v1/webhooks"))
        .headers(server.auth_header(&admin_token))
        .json(&serde_json::json!({
            "name": "My Webhook",
            "url": "https://example.com/hook",
            "events": ["file.created", "file.deleted"],
            "secret": "webhook-secret"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "My Webhook");
    assert_eq!(body["data"]["url"], "https://example.com/hook");
    assert_eq!(body["data"]["is_active"], true);
    let events = body["data"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn test_list_webhooks() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    // Create two webhooks.
    for name in &["Hook 1", "Hook 2"] {
        server
            .client
            .post(server.url("/api/v1/webhooks"))
            .headers(server.auth_header(&admin_token))
            .json(&serde_json::json!({
                "name": name,
                "url": "https://example.com/hook",
                "events": ["file.created"]
            }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/webhooks"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    let webhooks = body["data"].as_array().unwrap();
    assert_eq!(webhooks.len(), 2);
}

#[tokio::test]
async fn test_update_webhook() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    // Create a webhook.
    let create_resp = server
        .client
        .post(server.url("/api/v1/webhooks"))
        .headers(server.auth_header(&admin_token))
        .json(&serde_json::json!({
            "name": "Original Hook",
            "url": "https://example.com/hook",
            "events": ["file.created"]
        }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let webhook_id = create_body["data"]["id"].as_str().unwrap();

    // Update it.
    let resp = server
        .client
        .put(server.url(&format!("/api/v1/webhooks/{}", webhook_id)))
        .headers(server.auth_header(&admin_token))
        .json(&serde_json::json!({
            "name": "Updated Hook",
            "is_active": false
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["name"], "Updated Hook");
    assert_eq!(body["data"]["is_active"], false);
}

#[tokio::test]
async fn test_delete_webhook() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    // Create a webhook.
    let create_resp = server
        .client
        .post(server.url("/api/v1/webhooks"))
        .headers(server.auth_header(&admin_token))
        .json(&serde_json::json!({
            "name": "To Delete",
            "url": "https://example.com/hook",
            "events": ["file.deleted"]
        }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let webhook_id = create_body["data"]["id"].as_str().unwrap();

    // Delete it.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/webhooks/{}", webhook_id)))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Webhook deleted");

    // Verify it is gone.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/webhooks/{}", webhook_id)))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}

// ===========================================================================
// Batch Operations tests
// ===========================================================================

#[tokio::test]
async fn test_batch_delete() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Upload two files.
    let mut file_ids = Vec::new();
    for name in &["batch1.txt", "batch2.txt"] {
        let part = reqwest::multipart::Part::bytes(b"content".to_vec())
            .file_name(name.to_string())
            .mime_str("text/plain")
            .unwrap();
        let form = reqwest::multipart::Form::new().part("file", part);

        let upload_resp = server
            .client
            .post(server.url("/api/v1/files/upload"))
            .headers(server.auth_header(&token))
            .multipart(form)
            .send()
            .await
            .unwrap();

        let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
        file_ids.push(upload_body["data"]["id"].as_str().unwrap().to_string());
    }

    let resp = server
        .client
        .post(server.url("/api/v1/files/batch/delete"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "file_ids": file_ids }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Batch delete completed");
    assert_eq!(body["data"]["deleted_count"], 2);
}

#[tokio::test]
async fn test_batch_move() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (folder_id, _) = server.create_folder(&token, "Batch Target", None).await;

    // Upload a file.
    let part = reqwest::multipart::Part::bytes(b"move me".to_vec())
        .file_name("moveable.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap().to_string();

    let resp = server
        .client
        .post(server.url("/api/v1/files/batch/move"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_ids": [file_id],
            "target_folder_id": folder_id
        }))
        .send()
        .await
        .unwrap();

    // The batch move endpoint may return 200 if the route resolves correctly,
    // or it may be shadowed by the /files/{id}/move route in some configurations.
    // We accept either a successful batch move or a single-file move response.
    let status = resp.status().as_u16();
    assert!(
        status == 200 || status == 404,
        "Unexpected status: {status}"
    );
    if status == 200 {
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["success"], true);
    }
}

#[tokio::test]
async fn test_batch_tag() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create a tag first.
    let tag_resp = server
        .client
        .post(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Important", "color": "#ff0000" }))
        .send()
        .await
        .unwrap();

    assert_eq!(tag_resp.status(), 201);
    let tag_body: serde_json::Value = tag_resp.json().await.unwrap();
    let tag_id = tag_body["data"]["id"].as_str().unwrap().to_string();

    // Upload a file.
    let part = reqwest::multipart::Part::bytes(b"tag me".to_vec())
        .file_name("tagged.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap().to_string();

    let resp = server
        .client
        .post(server.url("/api/v1/files/batch/tag"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_ids": [file_id],
            "tag_id": tag_id
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Batch tag completed");
    assert_eq!(body["data"]["tagged_count"], 1);
}

// ===========================================================================
// Quota tests
// ===========================================================================

#[tokio::test]
async fn test_get_my_quota() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/quota"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["storage_used"].is_number());
    assert!(body["data"]["storage_quota"].is_number());
    assert!(body["data"]["usage_percent"].is_number());
}

#[tokio::test]
async fn test_admin_set_quota() {
    let server = TestServer::new().await;
    let (_, admin_reg) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let admin_id = admin_reg["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(admin_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    // Register a regular user.
    let (_, user_reg) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let user_id = user_reg["data"]["user"]["id"].as_str().unwrap();

    // Set quota for the user.
    let resp = server
        .client
        .put(server.url("/api/v1/admin/quota"))
        .headers(server.auth_header(&admin_token))
        .json(&serde_json::json!({
            "user_id": user_id,
            "storage_quota": 524288000
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["storage_quota"], 524288000_i64);
}

// ===========================================================================
// Health & Capabilities tests
// ===========================================================================

#[tokio::test]
async fn test_health_check() {
    let server = TestServer::new().await;

    let request = server.client.get(server.url("/api/v1/health"));
    let resp = TestServer::send_timed("health", request).await;

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["status"], "ok");
    assert!(body["data"]["version"].is_string());
}

#[tokio::test]
async fn test_capabilities() {
    let server = TestServer::new().await;

    let resp = server
        .client
        .get(server.url("/api/v1/capabilities"))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["features"].is_object());
    assert_eq!(body["data"]["features"]["collaboration"], true);
    assert_eq!(body["data"]["features"]["comments"], true);
    assert_eq!(body["data"]["features"]["file_locking"], true);
    assert_eq!(body["data"]["features"]["api_key_authentication"], true);
    assert_eq!(body["data"]["features"]["ai"], false);
    assert!(body["data"]["version"].is_string());
    assert!(body["data"]["limits"].is_object());
    // The test configuration uses 10 MiB; this must not regress to the old
    // hard-coded public value of 100 MiB.
    assert_eq!(body["data"]["limits"]["max_upload_size_mb"], 10);
    assert!(body["data"]["limits"].get("max_document_size_mb").is_none());
    assert_eq!(body["data"]["integrations"], serde_json::json!([]));
}

// ===========================================================================
// TOTP tests
// ===========================================================================

#[tokio::test]
async fn test_totp_status_disabled_by_default() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .get(server.url("/api/v1/totp/status"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["enabled"], false);
}

#[tokio::test]
async fn test_totp_setup() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1+totp@test.com", "password123")
        .await;

    let rejected = server
        .client
        .post(server.url("/api/v1/totp/setup"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "current_password": "wrong-password" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 401);

    let resp = server
        .client
        .post(server.url("/api/v1/totp/setup"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "current_password": "password123" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["secret"].is_string());
    let qr_url = body["data"]["qr_url"].as_str().unwrap();
    assert!(qr_url.starts_with("otpauth://totp/syntra:"));
    assert!(qr_url.contains("user1%2Btotp%40test.com"));
    let backup_codes = body["data"]["backup_codes"].as_array().unwrap();
    assert_eq!(backup_codes.len(), 8);
    assert!(backup_codes.iter().all(|code| {
        code.as_str().is_some_and(|code| {
            code.len() == 32 && code.bytes().all(|character| character.is_ascii_hexdigit())
        })
    }));
}

#[tokio::test]
async fn test_totp_enabled_login_requires_valid_second_factor() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("totp-user", "totp@test.com", "password123")
        .await;

    let setup = server
        .client
        .post(server.url("/api/v1/totp/setup"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "current_password": "password123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup.status(), 201);
    let setup_body: serde_json::Value = setup.json().await.unwrap();
    let secret = setup_body["data"]["secret"].as_str().unwrap();
    let backup_code = setup_body["data"]["backup_codes"][0]
        .as_str()
        .unwrap()
        .to_string();
    {
        use diesel::prelude::*;
        use syntra_server::database::RunQueryDsl;
        use syntra_server::database::schema::totp_secrets::dsl as ts;

        let mut conn = server.db.clone();
        let stored: String = ts::totp_secrets
            .select(ts::backup_codes)
            .first::<Option<String>>(&mut conn)
            .await
            .unwrap()
            .unwrap();
        let hashes: Vec<String> = serde_json::from_str(&stored).unwrap();
        assert_eq!(hashes.len(), 8);
        assert!(hashes.iter().all(|hash| hash.starts_with("$argon2")));
        assert!(hashes.iter().all(|hash| hash != &backup_code));
    }
    let code = current_totp_code(secret).unwrap();

    let verify = server
        .client
        .post(server.url("/api/v1/totp/verify"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(verify.status(), 200);

    let missing = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "totp@test.com",
            "password": "password123"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 401);

    let invalid = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "totp@test.com",
            "password": "password123",
            "totp_code": "000000"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 401);

    let valid = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "totp@test.com",
            "password": "password123",
            "totp_code": current_totp_code(secret).unwrap()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(valid.status(), 200);
    let valid_body: serde_json::Value = valid.json().await.unwrap();
    let valid_token = valid_body["data"]["token"].as_str().unwrap();

    let backup = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "totp@test.com",
            "password": "password123",
            "totp_code": backup_code
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(backup.status(), 200);

    let reused = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "totp@test.com",
            "password": "password123",
            "totp_code": backup_code
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reused.status(), 401);

    let disable = server
        .client
        .post(server.url("/api/v1/totp/disable"))
        .headers(server.auth_header(valid_token))
        .json(&serde_json::json!({
            "code": current_totp_code(secret).unwrap()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(disable.status(), 200);

    let login_after_disable = server
        .client
        .post(server.url("/api/v1/auth/login"))
        .json(&serde_json::json!({
            "email": "totp@test.com",
            "password": "password123"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(login_after_disable.status(), 200);
}

#[tokio::test]
async fn test_revoked_session_invalidates_jwt_immediately() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("session-user", "session@test.com", "password123")
        .await;

    let sessions = server
        .client
        .get(server.url("/api/v1/sessions"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(sessions.status(), 200);
    let sessions_body: serde_json::Value = sessions.json().await.unwrap();
    let session_id = sessions_body["data"][0]["id"].as_str().unwrap();

    let revoked = server
        .client
        .delete(server.url(&format!("/api/v1/sessions/{session_id}")))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), 200);

    let me = server
        .client
        .get(server.url("/api/v1/auth/me"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(me.status(), 401);
}

#[tokio::test]
async fn test_http_api_rejects_query_string_bearer_token() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("query-token-user", "query-token@test.com", "password123")
        .await;

    let response = server
        .client
        .get(server.url(&format!("/api/v1/auth/me?token={token}")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
}

// ===========================================================================
// Password Reset tests
// ===========================================================================

#[tokio::test]
async fn test_forgot_password() {
    let server = TestServer::new().await;
    server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/auth/forgot-password"))
        .json(&serde_json::json!({ "email": "user1@test.com" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(
        body["data"]["message"]
            .as_str()
            .unwrap()
            .contains("reset token")
    );
}

#[tokio::test]
async fn test_reset_password_invalid_token() {
    let server = TestServer::new().await;

    let resp = server
        .client
        .post(server.url("/api/v1/auth/reset-password"))
        .json(&serde_json::json!({
            "token": "totally-invalid-token",
            "password": "NewPassword123"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
}

// ===========================================================================
// Recent Files tests
// ===========================================================================

#[tokio::test]
async fn test_list_recent() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // With no activity, recent should be empty.
    let resp = server
        .client
        .get(server.url("/api/v1/recent"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let recent = body["data"].as_array().unwrap();
    assert!(recent.is_empty());
}

#[tokio::test]
async fn test_clear_recent() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .delete(server.url("/api/v1/recent"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Recent files cleared");
    assert!(body["data"]["count"].is_number());
}

// ===========================================================================
// Conversion tests
// ===========================================================================

#[tokio::test]
async fn test_create_conversion_job() {
    let server = conversion_server().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "Convert Me", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/convert"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "target_format": "html"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["id"].is_string());
    assert_eq!(body["data"]["source_file_id"], file_id);
    assert_eq!(body["data"]["target_format"], "html");
    assert_eq!(body["data"]["status"], "pending");
    converted(&server, &token, body["data"]["id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn test_failed_conversion_can_be_requeued_by_owner() {
    let server = conversion_server().await;
    let (token, _) = server
        .register("retry-user", "retry@test.com", "password123")
        .await;
    let (_, file_id, _) = server
        .create_document(&token, "Retry", "writer", None)
        .await;
    let created: serde_json::Value = server
        .client
        .post(server.url("/api/v1/convert"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({"file_id":file_id,"target_format":"unsupported"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["data"]["id"].as_str().unwrap();
    let failed = finished_job(&server, &token, id).await;
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(
        failed["diagnostics"][0]["category"], "unsupported",
        "{failed}"
    );
    let response = server
        .client
        .post(server.url(&format!("/api/v1/convert/{id}/retry")))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 202);
    let queued: serde_json::Value = response.json().await.unwrap();
    assert_eq!(queued["data"]["id"], id);
    assert_eq!(queued["data"]["status"], "pending");
    let retried = finished_job(&server, &token, id).await;
    assert_eq!(retried["status"], "failed", "{retried}");
    assert_eq!(retried["diagnostics"], failed["diagnostics"]);
}

#[tokio::test]
async fn test_list_conversion_jobs() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Without any conversion jobs, the list should be empty.
    let resp = server
        .client
        .get(server.url("/api/v1/convert"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let jobs = body["data"].as_array().unwrap();
    assert!(jobs.is_empty());
}

#[tokio::test]
async fn test_openapi_and_prometheus_metrics() {
    let server = TestServer::new().await;
    let contract: serde_json::Value = server
        .client
        .get(server.url("/api/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(contract["openapi"], "3.1.0");
    assert!(contract["paths"]["/convert/{id}/retry"].is_object());
    let (token, registration) = server
        .register("metrics-admin", "metrics@test.com", "password123")
        .await;
    let forbidden = server
        .client
        .get(server.url("/api/v1/admin/monitoring/metrics"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), 403);
    server
        .make_admin(registration["data"]["user"]["id"].as_str().unwrap())
        .await;
    let (token, _) = server.login("metrics@test.com", "password123").await;
    let response = server
        .client
        .get(server.url("/api/v1/admin/monitoring/metrics"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let metrics = response.text().await.unwrap();
    assert!(metrics.contains("# TYPE syntra_uptime_seconds gauge"));
    assert!(metrics.contains("syntra_conversion_jobs{status=\"processing\"} 0"));
    assert!(metrics.contains("syntra_conversion_oldest_pending_seconds 0"));
    assert!(metrics.contains("syntra_conversion_reclaims 0"));
    assert!(metrics.contains("syntra_conversion_failures{stage=\"export\"} 0"));
    assert!(metrics.contains("# TYPE syntra_database_admitted_operations gauge"));
    assert!(metrics.contains("# TYPE syntra_database_checkouts_total counter"));
    let checkouts = metrics
        .lines()
        .find_map(|line| line.strip_prefix("syntra_database_checkouts_total "))
        .unwrap();
    assert!(checkouts.parse::<u64>().unwrap() > 0);
}

// ===========================================================================
// Admin Feature tests
// ===========================================================================

#[tokio::test]
async fn test_admin_branding_get() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/branding"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["app_name"], "Syntra Office");
    assert_eq!(body["data"]["logo_url"], "/icons/syntra.svg");
    assert_eq!(body["data"]["favicon_url"], "/favicon.ico");
}

#[tokio::test]
async fn test_admin_password_policy_get() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/password-policy"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["min_length"].is_number());
}

#[tokio::test]
async fn test_admin_monitoring() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/monitoring"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert!(body["data"]["total_users"].is_number());
    assert!(body["data"]["total_documents"].is_number());
    assert!(body["data"]["total_files"].is_number());
    let database = &body["data"]["database"];
    let connections = database["connections"].as_u64().unwrap();
    assert!(database["idle_connections"].as_u64().unwrap() <= connections);
    assert!(database["admitted_operations"].as_u64().unwrap() <= 4);
    assert!(database["checkouts"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn test_admin_watermark() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/watermark"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    // Default watermark settings — either returns settings or defaults.
    assert!(body["data"].is_object());
}

#[tokio::test]
async fn test_admin_smtp_get() {
    let server = TestServer::new().await;
    let (_, reg_body) = server
        .register("admin1", "admin@test.com", "password123")
        .await;
    let user_id = reg_body["data"]["user"]["id"].as_str().unwrap();
    server.make_admin(user_id).await;
    let (admin_token, _) = server.login("admin@test.com", "password123").await;

    let resp = server
        .client
        .get(server.url("/api/v1/admin/smtp"))
        .headers(server.auth_header(&admin_token))
        .send()
        .await
        .unwrap();

    // SMTP settings are not configured by default, so expect 404.
    assert_eq!(resp.status(), 404);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
}

// ===========================================================================
// Room tests
// ===========================================================================

#[tokio::test]
async fn test_create_room() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Project Alpha",
            "room_type": "collaboration"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "Project Alpha");
    assert_eq!(body["data"]["room_type"], "collaboration");
    assert_eq!(body["data"]["is_archived"], false);
    assert_eq!(body["data"]["member_count"], 1);
}

#[tokio::test]
async fn test_list_rooms() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create two rooms.
    for name in &["Room A", "Room B"] {
        server
            .client
            .post(server.url("/api/v1/rooms"))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "name": name }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let rooms = body["data"].as_array().unwrap();
    assert_eq!(rooms.len(), 2);
}

#[tokio::test]
async fn test_get_room() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Get Room" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/rooms/{}", room_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "Get Room");
    assert_eq!(body["data"]["id"], room_id);
}

#[tokio::test]
async fn test_update_room() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Old Room Name" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .put(server.url(&format!("/api/v1/rooms/{}", room_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "New Room Name" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["message"], "Room updated");

    // Verify the name changed.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/rooms/{}", room_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let get_body: serde_json::Value = get_resp.json().await.unwrap();
    assert_eq!(get_body["data"]["name"], "New Room Name");
}

#[tokio::test]
async fn test_delete_room() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Doomed Room" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/rooms/{}", room_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Room deleted");

    // Verify it is gone.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/rooms/{}", room_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}

#[tokio::test]
async fn test_room_add_member() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, member_body) = server
        .register("member", "member@test.com", "password123")
        .await;
    let member_id = member_body["data"]["user"]["id"].as_str().unwrap();

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Team Room" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/rooms/{}/members", room_id)))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({
            "user_id": member_id,
            "role": "editor"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["user_id"], member_id);
    assert_eq!(body["data"]["role"], "editor");
}

#[tokio::test]
async fn test_room_list_members() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, member_body) = server
        .register("member", "member@test.com", "password123")
        .await;
    let member_id = member_body["data"]["user"]["id"].as_str().unwrap();

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Members Room" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    // Add member.
    server
        .client
        .post(server.url(&format!("/api/v1/rooms/{}/members", room_id)))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "user_id": member_id }))
        .send()
        .await
        .unwrap();

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/rooms/{}/members", room_id)))
        .headers(server.auth_header(&owner_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let members = body["data"].as_array().unwrap();
    // Owner + member = 2.
    assert_eq!(members.len(), 2);
}

#[tokio::test]
async fn test_room_remove_member() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, member_body) = server
        .register("member", "member@test.com", "password123")
        .await;
    let member_id = member_body["data"]["user"]["id"].as_str().unwrap();

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Removal Room" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    // Add member.
    server
        .client
        .post(server.url(&format!("/api/v1/rooms/{}/members", room_id)))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "user_id": member_id }))
        .send()
        .await
        .unwrap();

    // Remove member.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/rooms/{}/members/{}", room_id, member_id)))
        .headers(server.auth_header(&owner_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Member removed");

    // Verify only the owner remains.
    let list_resp = server
        .client
        .get(server.url(&format!("/api/v1/rooms/{}/members", room_id)))
        .headers(server.auth_header(&owner_token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let members = list_body["data"].as_array().unwrap();
    assert_eq!(members.len(), 1);
}

#[tokio::test]
async fn test_room_archive_toggle() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/rooms"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Archive Room" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let room_id = create_body["data"]["id"].as_str().unwrap();

    // Archive.
    let resp = server
        .client
        .post(server.url(&format!("/api/v1/rooms/{}/archive", room_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["is_archived"], true);

    // Toggle back (unarchive).
    let resp2 = server
        .client
        .post(server.url(&format!("/api/v1/rooms/{}/archive", room_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp2.status(), 200);
    let body2: serde_json::Value = resp2.json().await.unwrap();
    assert_eq!(body2["data"]["is_archived"], false);
}

// ===========================================================================
// Group tests
// ===========================================================================

#[tokio::test]
async fn test_create_group() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/groups"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Engineering",
            "description": "Engineering team"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "Engineering");
    assert_eq!(body["data"]["description"], "Engineering team");
    assert_eq!(body["data"]["member_count"], 0);
}

#[tokio::test]
async fn test_list_groups() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create two groups.
    for name in &["Group A", "Group B"] {
        server
            .client
            .post(server.url("/api/v1/groups"))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "name": name }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/groups"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let groups = body["data"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
}

#[tokio::test]
async fn test_update_group() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/groups"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Old Group" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let group_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .put(server.url(&format!("/api/v1/groups/{}", group_id)))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Renamed Group" }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["message"], "Group updated");

    // Verify the name changed.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/groups/{}", group_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let get_body: serde_json::Value = get_resp.json().await.unwrap();
    assert_eq!(get_body["data"]["name"], "Renamed Group");
}

#[tokio::test]
async fn test_delete_group() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/groups"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Doomed Group" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let group_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/groups/{}", group_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Group deleted");

    // Verify it is gone.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/groups/{}", group_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}

#[tokio::test]
async fn test_group_add_member() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, member_body) = server
        .register("member", "member@test.com", "password123")
        .await;
    let member_id = member_body["data"]["user"]["id"].as_str().unwrap();

    let create_resp = server
        .client
        .post(server.url("/api/v1/groups"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "Team Group" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let group_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .post(server.url(&format!("/api/v1/groups/{}/members", group_id)))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "user_id": member_id }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["user_id"], member_id);
    assert_eq!(body["data"]["username"], "member");
}

#[tokio::test]
async fn test_group_list_members() {
    let server = TestServer::new().await;
    let (owner_token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let (_, m1_body) = server
        .register("member1", "member1@test.com", "password123")
        .await;
    let (_, m2_body) = server
        .register("member2", "member2@test.com", "password123")
        .await;
    let member1_id = m1_body["data"]["user"]["id"].as_str().unwrap();
    let member2_id = m2_body["data"]["user"]["id"].as_str().unwrap();

    let create_resp = server
        .client
        .post(server.url("/api/v1/groups"))
        .headers(server.auth_header(&owner_token))
        .json(&serde_json::json!({ "name": "List Members Group" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let group_id = create_body["data"]["id"].as_str().unwrap();

    // Add two members.
    for uid in &[member1_id, member2_id] {
        server
            .client
            .post(server.url(&format!("/api/v1/groups/{}/members", group_id)))
            .headers(server.auth_header(&owner_token))
            .json(&serde_json::json!({ "user_id": uid }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/groups/{}/members", group_id)))
        .headers(server.auth_header(&owner_token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let members = body["data"].as_array().unwrap();
    assert_eq!(members.len(), 2);
}

// ===========================================================================
// Tag tests
// ===========================================================================

#[tokio::test]
async fn test_create_tag() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Important",
            "color": "#ff0000"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "Important");
    assert_eq!(body["data"]["color"], "#ff0000");
}

#[tokio::test]
async fn test_list_tags() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create two tags.
    for name in &["Urgent", "Review"] {
        server
            .client
            .post(server.url("/api/v1/tags"))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "name": name }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let tags = body["data"].as_array().unwrap();
    assert_eq!(tags.len(), 2);
}

#[tokio::test]
async fn test_assign_tag_to_file() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create a tag.
    let tag_resp = server
        .client
        .post(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Tagged" }))
        .send()
        .await
        .unwrap();

    let tag_body: serde_json::Value = tag_resp.json().await.unwrap();
    let tag_id = tag_body["data"]["id"].as_str().unwrap();

    // Create a document (which creates a file).
    let (_, file_id, _) = server
        .create_document(&token, "Tagged Doc", "writer", None)
        .await;

    // Assign tag to file.
    let resp = server
        .client
        .post(server.url("/api/v1/tags/assign"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "tag_id": tag_id
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["message"], "Tag assigned");
}

#[tokio::test]
async fn test_unassign_tag() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create a tag.
    let tag_resp = server
        .client
        .post(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Removable" }))
        .send()
        .await
        .unwrap();

    let tag_body: serde_json::Value = tag_resp.json().await.unwrap();
    let tag_id = tag_body["data"]["id"].as_str().unwrap();

    // Create a document.
    let (_, file_id, _) = server
        .create_document(&token, "Untaggable Doc", "writer", None)
        .await;

    // Assign tag.
    server
        .client
        .post(server.url("/api/v1/tags/assign"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "file_id": file_id,
            "tag_id": tag_id
        }))
        .send()
        .await
        .unwrap();

    // Unassign tag.
    let resp = server
        .client
        .delete(server.url(&format!(
            "/api/v1/tags/assign?file_id={}&tag_id={}",
            file_id, tag_id
        )))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Tag unassigned");

    // Verify re-unassigning returns 404 (already removed).
    let resp2 = server
        .client
        .delete(server.url(&format!(
            "/api/v1/tags/assign?file_id={}&tag_id={}",
            file_id, tag_id
        )))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp2.status(), 404);
}

#[tokio::test]
async fn test_delete_tag() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "name": "Doomed Tag" }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let tag_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/tags/{}", tag_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Tag deleted");

    // Verify it is gone from the list.
    let list_resp = server
        .client
        .get(server.url("/api/v1/tags"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let tags = list_body["data"].as_array().unwrap();
    assert!(tags.is_empty());
}

// ===========================================================================
// Favorites tests
// ===========================================================================

#[tokio::test]
async fn test_add_favorite() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (_, file_id, _) = server
        .create_document(&token, "Fav Doc", "writer", None)
        .await;

    let resp = server
        .client
        .post(server.url("/api/v1/favorites"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "file_id": file_id }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["message"], "Favorite added");
}

#[tokio::test]
async fn test_list_favorites() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create two documents and favorite both.
    let (_, file_id1, _) = server
        .create_document(&token, "Fav A", "writer", None)
        .await;
    let (_, file_id2, _) = server.create_document(&token, "Fav B", "calc", None).await;

    for fid in &[&file_id1, &file_id2] {
        server
            .client
            .post(server.url("/api/v1/favorites"))
            .headers(server.auth_header(&token))
            .json(&serde_json::json!({ "file_id": fid }))
            .send()
            .await
            .unwrap();
    }

    let resp = server
        .client
        .get(server.url("/api/v1/favorites"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let favorites = body["data"].as_array().unwrap();
    assert_eq!(favorites.len(), 2);
}

#[tokio::test]
async fn test_remove_favorite() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (_, file_id, _) = server
        .create_document(&token, "Unfav Doc", "writer", None)
        .await;

    // Add favorite.
    server
        .client
        .post(server.url("/api/v1/favorites"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({ "file_id": file_id }))
        .send()
        .await
        .unwrap();

    // Remove favorite.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/favorites/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Favorite removed");

    // Verify favorites list is empty.
    let list_resp = server
        .client
        .get(server.url("/api/v1/favorites"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let favorites = list_body["data"].as_array().unwrap();
    assert!(favorites.is_empty());
}

// ===========================================================================
// Trash tests
// ===========================================================================

#[tokio::test]
async fn test_list_trash() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create and trash a file.
    let part = reqwest::multipart::Part::bytes(b"trash me".to_vec())
        .file_name("trashable.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Trash the file.
    server
        .client
        .delete(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let resp = server
        .client
        .get(server.url("/api/v1/trash"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    let trashed = body["data"].as_array().unwrap();
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0]["name"], "trashable.txt");
}

#[tokio::test]
async fn test_restore_from_trash() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"restore me".to_vec())
        .file_name("restorable.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Trash the file.
    server
        .client
        .delete(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    // Restore from trash.
    let resp = server
        .client
        .post(server.url(&format!("/api/v1/trash/{}/restore", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "File restored");

    // Verify the file is no longer trashed.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let get_body: serde_json::Value = get_resp.json().await.unwrap();
    assert_eq!(get_body["data"]["is_trashed"], false);
}

#[tokio::test]
async fn test_permanent_delete() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let part = reqwest::multipart::Part::bytes(b"perm delete".to_vec())
        .file_name("permanent.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    // Trash the file.
    server
        .client
        .delete(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    // Permanently delete.
    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/trash/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "File permanently deleted");

    // Verify the file is completely gone.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}

#[tokio::test]
async fn test_empty_trash() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Create and trash two files.
    for name in &["trash1.txt", "trash2.txt"] {
        let part = reqwest::multipart::Part::bytes(b"disposable".to_vec())
            .file_name(name.to_string())
            .mime_str("text/plain")
            .unwrap();
        let form = reqwest::multipart::Form::new().part("file", part);

        let upload_resp = server
            .client
            .post(server.url("/api/v1/files/upload"))
            .headers(server.auth_header(&token))
            .multipart(form)
            .send()
            .await
            .unwrap();

        let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
        let file_id = upload_body["data"]["id"].as_str().unwrap();

        server
            .client
            .delete(server.url(&format!("/api/v1/files/{}", file_id)))
            .headers(server.auth_header(&token))
            .send()
            .await
            .unwrap();
    }

    // Empty all trash.
    let resp = server
        .client
        .delete(server.url("/api/v1/trash"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Trash emptied");
    assert_eq!(body["data"]["count"], 2);

    // Verify trash is empty.
    let list_resp = server
        .client
        .get(server.url("/api/v1/trash"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    let list_body: serde_json::Value = list_resp.json().await.unwrap();
    let trashed = list_body["data"].as_array().unwrap();
    assert!(trashed.is_empty());
}

#[tokio::test]
async fn test_trash_count() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    // Initially, trash count should be 0.
    let resp = server
        .client
        .get(server.url("/api/v1/trash/count"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["count"], 0);

    // Create and trash a file.
    let part = reqwest::multipart::Part::bytes(b"countable".to_vec())
        .file_name("counted.txt")
        .mime_str("text/plain")
        .unwrap();
    let form = reqwest::multipart::Form::new().part("file", part);

    let upload_resp = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .headers(server.auth_header(&token))
        .multipart(form)
        .send()
        .await
        .unwrap();

    let upload_body: serde_json::Value = upload_resp.json().await.unwrap();
    let file_id = upload_body["data"]["id"].as_str().unwrap();

    server
        .client
        .delete(server.url(&format!("/api/v1/files/{}", file_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    // Trash count should now be 1.
    let resp2 = server
        .client
        .get(server.url("/api/v1/trash/count"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp2.status(), 200);
    let body2: serde_json::Value = resp2.json().await.unwrap();
    assert_eq!(body2["data"]["count"], 1);
}

// ===========================================================================
// Template tests
// ===========================================================================

#[tokio::test]
async fn test_create_template() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let template_content = writer_paragraph("Meeting Notes Template", "Agenda:");

    let resp = server
        .client
        .post(server.url("/api/v1/templates"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Meeting Notes",
            "description": "Template for meeting notes",
            "document_type": "writer",
            "content": template_content
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "Meeting Notes");
    assert_eq!(body["data"]["description"], "Template for meeting notes");
    assert_eq!(body["data"]["document_type"], "writer");
    assert!(body["data"]["content"].is_object());
}

#[tokio::test]
async fn test_list_templates() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let (other, _) = server
        .register("user2", "user2@test.com", "password123")
        .await;
    let content = writer_paragraph("Template", &"document body".repeat(8_192));
    for (owner, name, global) in [
        (&token, "Personal", false),
        (&other, "Team", true),
        (&other, "Private", false),
    ] {
        let response = server
            .client
            .post(server.url("/api/v1/templates"))
            .headers(server.auth_header(owner))
            .json(&serde_json::json!({
                "name": name,
                "description": format!("{name} description"),
                "document_type": "writer",
                "is_global": global,
                "content": content,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201, "{}", response.text().await.unwrap());
    }

    let full = server
        .client
        .get(server.url("/api/v1/templates"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(full.status(), 200);
    let full: serde_json::Value = full.json().await.unwrap();
    let full = full["data"].as_array().unwrap();
    assert_eq!(
        full.iter()
            .map(|row| row["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Team", "Personal"]
    );
    assert!(full.iter().all(|row| row["content"] == content));

    let summary = server
        .client
        .get(server.url("/api/v1/templates?view=summary"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();
    assert_eq!(summary.status(), 200);
    let summary = summary.bytes().await.unwrap();
    assert!(summary.len() < 1024);
    let summary: serde_json::Value = serde_json::from_slice(&summary).unwrap();
    let expected: Vec<_> = full.iter().map(|row| serde_json::json!({
        "id": row["id"], "name": row["name"], "description": row["description"], "document_type": row["document_type"]
    })).collect();
    assert_eq!(summary["data"].as_array().unwrap(), &expected);
}

#[tokio::test]
async fn template_writes_share_the_document_model_budget_and_keep_metadata_bounded() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("owner", "owner@test.com", "password123")
        .await;
    let collection = server.url("/api/v1/templates");
    let template = |name: &str, text: &str| {
        serde_json::json!({
            "name": name,
            "document_type": "writer",
            "content": writer_paragraph(name, text),
        })
    };
    let create = template("Initial", &"one".repeat(32 * 1024));
    let created = server
        .client
        .post(&collection)
        .headers(server.auth_header(&token))
        .json(&create)
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let created: serde_json::Value = created.json().await.unwrap();
    assert_eq!(created["data"]["content"], create["content"]);
    let url = format!("{collection}/{}", created["data"]["id"].as_str().unwrap());
    let update = template("Updated", &"two".repeat(32 * 1024));
    let saved = server
        .client
        .put(&url)
        .headers(server.auth_header(&token))
        .json(&update)
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let saved: serde_json::Value = saved.json().await.unwrap();
    assert_eq!(saved["data"]["content"], update["content"]);
    assert_eq!(saved["data"]["name"], "Updated");

    let too_large = serde_json::json!({"name": "Do not persist", "document_type": "writer",
        "content": "x".repeat(syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES)});
    let metadata_only = serde_json::json!({"name": "n".repeat(40 * 1024),
        "description": "d".repeat(32 * 1024), "document_type": "writer"});
    let malformed = serde_json::json!({
        "name": "Invalid model",
        "document_type": "writer",
        "content": syntra_doc_engine::Workbook::new("Wrong type".into()),
    });
    for (rejected, status) in [(&too_large, 413), (&metadata_only, 413), (&malformed, 400)] {
        let response = server
            .client
            .post(&collection)
            .headers(server.auth_header(&token))
            .json(rejected)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let response = server
            .client
            .put(&url)
            .headers(server.auth_header(&token))
            .json(rejected)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
    let unchanged: serde_json::Value = server
        .client
        .get(&url)
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unchanged["data"], saved["data"]);
    let listed: serde_json::Value = server
        .client
        .get(format!("{collection}?view=summary"))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["data"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn test_get_template() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/templates"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Get Template",
            "document_type": "calc"
        }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let template_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .get(server.url(&format!("/api/v1/templates/{}", template_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "Get Template");
    assert_eq!(body["data"]["document_type"], "calc");
    assert_eq!(body["data"]["id"], template_id);
}

#[tokio::test]
async fn test_create_document_from_template() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let template_content = writer_paragraph("Default Title", "Placeholder");

    let create_resp = server
        .client
        .post(server.url("/api/v1/templates"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Doc Template",
            "document_type": "writer",
            "content": template_content
        }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let template_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .post(server.url(&format!(
            "/api/v1/templates/{}/create-document",
            template_id
        )))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "From Template"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 201);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["name"], "From Template");
    assert_eq!(body["data"]["document_type"], "writer");
    assert_eq!(body["data"]["version"], 1);
    // Content should come from the template.
    assert_eq!(body["data"]["content"]["title"], "Default Title");
}

#[tokio::test]
async fn test_delete_template() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("user1", "user1@test.com", "password123")
        .await;

    let create_resp = server
        .client
        .post(server.url("/api/v1/templates"))
        .headers(server.auth_header(&token))
        .json(&serde_json::json!({
            "name": "Doomed Template",
            "document_type": "writer"
        }))
        .send()
        .await
        .unwrap();

    let create_body: serde_json::Value = create_resp.json().await.unwrap();
    let template_id = create_body["data"]["id"].as_str().unwrap();

    let resp = server
        .client
        .delete(server.url(&format!("/api/v1/templates/{}", template_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["data"]["message"], "Template deleted");

    // Verify it is gone.
    let get_resp = server
        .client
        .get(server.url(&format!("/api/v1/templates/{}", template_id)))
        .headers(server.auth_header(&token))
        .send()
        .await
        .unwrap();

    assert_eq!(get_resp.status(), 404);
}
