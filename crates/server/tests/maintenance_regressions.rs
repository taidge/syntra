//! Real S3 acceptance is opt-in and uses the isolated test service supplied by CI.
#[allow(dead_code)]
mod common;
use common::{
    TestServer,
    conversion::{conversion_server, converted, finished_job},
};
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text};
use std::collections::HashSet;
use syntra_export::ExportFormat;
use syntra_server::config::MaintenanceConfig;
use syntra_server::services::{StorageBackend, maintenance, persistence, s3_storage::S3Storage};
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires the isolated SYNTRA_S3_* S3-compatible acceptance service"]
async fn live_s3_maintenance() {
    let required = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
    let storage = StorageBackend::S3(S3Storage::new(
        &required("SYNTRA_S3_BUCKET"),
        &required("SYNTRA_S3_REGION"),
        &required("SYNTRA_S3_ACCESS_KEY"),
        &required("SYNTRA_S3_SECRET_KEY"),
        &required("SYNTRA_S3_ENDPOINT"),
    ));
    let server = TestServer::new().await;
    storage.attach_database(server.db.clone()).unwrap();
    let (token, user) = server
        .register("maintenance", "maintenance@s3.test", "Password!12345")
        .await;
    let owner = user["data"]["user"]["id"].as_str().unwrap().to_owned();
    let (_, file, _) = server
        .create_document(&token, "protected", "writer", None)
        .await;
    let mut paths = Vec::new();
    for index in 0..24 {
        paths.push(
            storage
                .save_file(
                    &owner.parse().unwrap(),
                    "live object 世界",
                    format!("blob-{index}").as_bytes(),
                )
                .await
                .unwrap(),
        );
    }
    // Reproduce a crash after S3 PUT and before any database registration.
    let crash = format!("{owner}/{}/crash-before-sql", Uuid::new_v4());
    if let StorageBackend::S3(s3) = &storage {
        s3.put_object(&crash, b"crash-window", "text/plain")
            .await
            .unwrap();
    }
    paths.push(crash.clone());
    let own: HashSet<_> = paths.iter().cloned().collect();
    let mut listed = HashSet::new();
    let mut cursor = storage.begin_scan().await.unwrap();
    let mut pages = 0;
    while !cursor.finished() {
        let page = storage.scan_page(&mut cursor, 2).await.unwrap();
        assert!(page.len() <= 2);
        pages += 1;
        assert!(pages < 2000);
        for entry in page {
            if own.contains(&entry.path) {
                listed.insert(entry.path);
            }
        }
    }
    assert!(pages > 1);
    assert_eq!(listed, own);
    let (objects, actor, file_id) = (paths.clone(), owner.clone(), file.clone());
    server.db.run(move|conn|conn.immediate_transaction::<_,syntra_server::error::AppError,_>(|conn|{
        diesel::sql_query("UPDATE files SET path=?,thumbnail_path=? WHERE id=?").bind::<Text,_>(&objects[0]).bind::<Text,_>(&objects[5]).bind::<Text,_>(&file_id).execute(conn)?;
        diesel::sql_query("INSERT INTO file_versions(id,file_id,version_number,path,size,created_by,created_at) VALUES ('original',?,0,?,6,?,'2000-01-01T00:00:00Z')")
            .bind::<Text,_>(&file_id).bind::<Text,_>(&objects[1]).bind::<Text,_>(&actor).execute(conn)?;
        diesel::sql_query("INSERT INTO upload_chunks(session_id,chunk_index,path,size,digest) VALUES ('active-upload',1,?,6,'test')").bind::<Text,_>(&objects[2]).execute(conn)?;
        diesel::sql_query("INSERT INTO conversion_jobs(id,user_id,source_file_id,target_format,status,output_path,created_at) VALUES ('output',?,?,'pdf','completed',?,'2000-01-01T00:00:00Z')")
            .bind::<Text,_>(&actor).bind::<Text,_>(&file_id).bind::<Text,_>(&objects[3]).execute(conn)?;
        diesel::sql_query("INSERT INTO retained_blobs(owner_id,path,size) VALUES (?,?,6)").bind::<Text,_>(&actor).bind::<Text,_>(&objects[4]).execute(conn)?;
        Ok(())
    })).await.unwrap();
    let config = MaintenanceConfig {
        orphan_grace_seconds: 300,
        reconcile_legacy_dedicated_namespace: true,
        scan_page_size: 2,
        ..Default::default()
    };
    let now = chrono::Utc::now().timestamp();
    for clock in [now, now + 301] {
        let mut cursor = storage.begin_scan().await.unwrap();
        let mut pages = 0;
        while !cursor.finished() {
            maintenance::reconcile_page(&server.db, &storage, &mut cursor, &config, clock)
                .await
                .unwrap();
            pages += 1;
            assert!(pages < 2000);
        }
        if clock == now {
            assert_eq!(storage.read_file(&crash).await.unwrap(), b"crash-window");
        }
    }
    persistence::drain_storage_gc(&server.db, &storage)
        .await
        .unwrap();
    for (index, path) in paths.iter().enumerate() {
        if index < 6 {
            assert_eq!(
                storage.read_file(path).await.unwrap(),
                format!("blob-{index}").as_bytes()
            );
        } else {
            assert!(
                storage.read_file(path).await.is_err(),
                "unreferenced S3 key survived reconciliation"
            );
        }
    }
    assert!(
        storage
            .write_file(&crash, b"stale writer", "text/plain")
            .await
            .is_err()
    );
    #[derive(QueryableByName)]
    struct Tombstone {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let deleted = server
        .db
        .run(move |conn| {
            Ok::<_, syntra_server::error::AppError>(
                diesel::sql_query(
                    "SELECT COUNT(*) AS value FROM blob_inventory WHERE path=? AND state='deleted'",
                )
                .bind::<Text, _>(crash)
                .get_result::<Tombstone>(conn)?
                .value,
            )
        })
        .await
        .unwrap();
    assert_eq!(deleted, 1);
}

#[tokio::test]
async fn independent_conversion_queues_wake_even_during_a_burst() {
    // More isolated queues than process-wide export permits. Each must make
    // progress before the 10-second lease recovery scan, even on first use.
    let ready = tokio::sync::Barrier::new(4);
    let clients = (0..4).map(|_| async {
        let server = conversion_server().await;
        let (token, _) = server
            .register("parallel", "parallel@queue.test", "Password!12345")
            .await;
        let (_, file, _) = server
            .create_document(&token, "Burst", "writer", None)
            .await;
        ready.wait().await;
        let body = serde_json::json!({"file_id":file,"target_format":"html"});
        let requests = (0..3).map(|_| queue(&server, &token, body.clone()));
        for job in futures_util::future::join_all(requests).await {
            assert_eq!(job["status"], "completed", "{job}");
        }
    });
    futures_util::future::join_all(clients).await;
}

#[tokio::test]
async fn repeated_exports_and_retry_publish_distinct_immutable_objects() {
    let server = conversion_server().await;
    let (token, _) = server
        .register("exporter", "exporter@maintenance.test", "Password!12345")
        .await;
    let (document, file, created) = server
        .create_document(&token, "Original export", "writer", None)
        .await;
    let mut jobs = Vec::new();
    for _ in 0..2 {
        let response = server
            .client
            .post(server.url("/api/v1/convert"))
            .bearer_auth(&token)
            .json(&serde_json::json!({"file_id":file,"target_format":"html"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
        let body: serde_json::Value = response.json().await.unwrap();
        let id = body["data"]["id"].as_str().unwrap().to_owned();
        let result = converted(&server, &token, &id).await;
        jobs.push((id, result["output_path"].as_str().unwrap().to_owned()));
    }
    assert_ne!(jobs[0].1, jobs[1].1);
    let root = server._temp_dir.path().join("files");
    let storage = StorageBackend::Local(syntra_server::services::StorageService::new(
        root.to_str().unwrap(),
    ));
    storage.attach_database(server.db.clone()).unwrap();
    let original = storage.read_file(&jobs[0].1).await.unwrap();
    let mut content = created["data"]["content"].clone();
    content["title"] = serde_json::json!("New export after retry");
    let saved = server
        .client
        .put(server.url(&format!("/api/v1/documents/{document}")))
        .bearer_auth(&token)
        .json(&serde_json::json!({"expected_version":1,"content":content}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let first = jobs[0].0.clone();
    server
        .db
        .run(move |conn| {
            diesel::sql_query("UPDATE conversion_jobs SET status='failed' WHERE id=?")
                .bind::<Text, _>(first)
                .execute(conn)
        })
        .await
        .unwrap();
    // A failed job still references its old output until retry clears it.
    assert_eq!(storage.read_file(&jobs[0].1).await.unwrap(), original);
    let retried = server
        .client
        .post(server.url(&format!("/api/v1/convert/{}/retry", jobs[0].0)))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(retried.status(), 202);
    let completed = converted(&server, &token, &jobs[0].0).await;
    let replacement = completed["output_path"].as_str().unwrap();
    assert_ne!(replacement, jobs[0].1);
    assert_ne!(replacement, jobs[1].1);
    assert_ne!(storage.read_file(replacement).await.unwrap(), original);
    // Clearing output_path queues retirement automatically; the test must not
    // manufacture an outbox entry that a production path forgot to persist.
    persistence::drain_storage_gc(&server.db, &storage)
        .await
        .unwrap();
    assert!(storage.read_file(&jobs[0].1).await.is_err());
    assert!(storage.read_file(&jobs[1].1).await.is_ok());
    assert!(storage.read_file(replacement).await.is_ok());
}

#[tokio::test]
#[ignore = "requires the isolated SYNTRA_S3_* S3-compatible acceptance service"]
async fn live_s3_maintenance_shared_bucket_isolation() {
    let required = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
    let remote = || {
        StorageBackend::S3(S3Storage::new(
            &required("SYNTRA_S3_BUCKET"),
            &required("SYNTRA_S3_REGION"),
            &required("SYNTRA_S3_ACCESS_KEY"),
            &required("SYNTRA_S3_SECRET_KEY"),
            &required("SYNTRA_S3_ENDPOINT"),
        ))
    };
    let first = TestServer::new().await;
    let second = TestServer::new().await;
    let (_token, user) = first
        .register("primary", "primary@s3-isolation.test", "Password!12345")
        .await;
    let owner = user["data"]["user"]["id"].as_str().unwrap().to_owned();
    let copy = owner.clone();
    // A restored backup can legitimately have exactly the same owner UUID.
    second.db.run(move|conn|{
        diesel::sql_query("INSERT INTO users(id,username,email,password_hash) VALUES (?,'backup','backup@s3-isolation.test','test')").bind::<Text,_>(copy).execute(conn)?;Ok::<_,syntra_server::error::AppError>(())
    }).await.unwrap();
    let storage_a = remote();
    let storage_b = remote();
    storage_a.attach_database(first.db.clone()).unwrap();
    storage_b.attach_database(second.db.clone()).unwrap();
    let referenced = storage_b
        .save_file(
            &owner.parse().unwrap(),
            "other DB referenced",
            b"other database",
        )
        .await
        .unwrap();
    let active = format!("{owner}/{}/active-other-db", Uuid::new_v4());
    let active_key = active.clone();
    let referenced_key = referenced.clone();
    let actor = owner.clone();
    second.db.run(move|conn|{
        diesel::sql_query("INSERT INTO files(id,name,path,size,owner_id) VALUES (?,'protected',?,14,?)").bind::<Text,_>(Uuid::new_v4().to_string()).bind::<Text,_>(referenced_key).bind::<Text,_>(actor).execute(conn)?;
        diesel::sql_query("INSERT INTO blob_inventory(path,state,first_seen,lease_until,token) VALUES (?,'writing',0,9223372036854775807,'active-writer')").bind::<Text,_>(active_key).execute(conn)?;
        Ok::<_,syntra_server::error::AppError>(())
    }).await.unwrap();
    if let StorageBackend::S3(s3) = &storage_b {
        s3.put_object(&active, b"active write owned by backup", "text/plain")
            .await
            .unwrap();
    }
    let orphan = storage_a
        .save_file(&owner.parse().unwrap(), "my orphan", b"my orphan")
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    let config = MaintenanceConfig {
        orphan_grace_seconds: 300,
        scan_page_size: 2,
        ..Default::default()
    };
    for clock in [now + 301, now + 100000] {
        let mut cursor = storage_a.begin_scan().await.unwrap();
        let mut pages = 0;
        while !cursor.finished() {
            maintenance::reconcile_page(&first.db, &storage_a, &mut cursor, &config, clock)
                .await
                .unwrap();
            pages += 1;
            assert!(pages < 2000);
        }
        persistence::drain_storage_gc(&first.db, &storage_a)
            .await
            .unwrap();
    }
    assert!(storage_a.read_file(&orphan).await.is_err());
    assert_eq!(
        storage_b.read_file(&referenced).await.unwrap(),
        b"other database"
    );
    assert_eq!(
        storage_b.read_file(&active).await.unwrap(),
        b"active write owned by backup"
    );
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let adopted = first
        .db
        .run(move |conn| {
            Ok::<_, syntra_server::error::AppError>(
                diesel::sql_query(
                    "SELECT COUNT(*) AS value FROM blob_inventory WHERE path IN (?,?)",
                )
                .bind::<Text, _>(referenced)
                .bind::<Text, _>(active)
                .get_result::<Count>(conn)?
                .value,
            )
        })
        .await
        .unwrap();
    assert_eq!(
        adopted, 0,
        "LIST must never acquire another database's ownership"
    );
}

#[tokio::test]
async fn csv_sheet_selection_matches_queued_download() {
    use syntra_doc_engine::{CellValue, Workbook};
    let server = conversion_server().await;
    let (token, _) = server
        .register("csvuser", "csv@maintenance.test", "Password!12345")
        .await;
    let (document, file, _) = server
        .create_document(&token, "CSV test", "calc", None)
        .await;
    let mut book = Workbook::new("CSV test".into());
    book.sheets[0].name = "Hidden".into();
    book.sheets[0].visibility = syntra_doc_engine::calc::SheetVisibility::Hidden;
    book.sheets[0].set_cell(0, 0, CellValue::Number(11.0));
    book.add_sheet("Source".into());
    book.sheets[1].set_formula(0, 0, "=Hidden!A1-4".into());
    let other = book.add_sheet("Other".into());
    let id = other.id;
    other.set_formula(0, 0, "=Source!A1+1".into());
    other.set_cell(0, 1, CellValue::Text("001,\"two\"\nthree".into()));
    let saved = server
        .client
        .put(server.url(&format!("/api/v1/documents/{document}")))
        .bearer_auth(&token)
        .json(&serde_json::json!({"expected_version":1,"content":book}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200, "{}", saved.text().await.unwrap());
    let export = |suffix: &str| {
        server
            .client
            .post(server.url(&format!("/api/v1/documents/{document}/export/{suffix}")))
            .bearer_auth(&token)
    };
    let first = export("csv").send().await.unwrap();
    assert!(first.headers().contains_key("x-syntra-warning"));
    assert_eq!(first.bytes().await.unwrap().as_ref(), b"7\r\n");
    for bad in [
        "csv?sheet_id=bad",
        "csv?sheet_id=00000000-0000-0000-0000-000000000000",
        &format!("xlsx?sheet_id={id}"),
    ] {
        assert_eq!(export(bad).send().await.unwrap().status(), 400);
    }
    let direct = export(&format!("csv?sheet_id={id}")).send().await.unwrap();
    assert!(!direct.headers().contains_key("x-syntra-warning"));
    let expected = direct.bytes().await.unwrap();
    assert_eq!(expected.as_ref(), b"8,\"001,\"\"two\"\"\nthree\"\r\n");
    let response = server
        .client
        .post(server.url("/api/v1/convert"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"file_id":file,"target_format":"csv","sheet_id":id}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let body: serde_json::Value = response.json().await.unwrap();
    let job = body["data"]["id"].as_str().unwrap();
    let result = converted(&server, &token, job).await;
    assert_eq!(result["sheet_id"], id.to_string());
    assert!(result["warning"].is_null());
    let queued = server
        .client
        .get(server.url(&format!("/api/v1/convert/{job}/download")))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(queued.bytes().await.unwrap(), expected);
}

fn download_report(reply: &reqwest::Response) -> serde_json::Value {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let header = reply.headers()["x-syntra-diagnostics"].as_bytes();
    assert!(header.len() < 4096);
    serde_json::from_slice(&STANDARD.decode(header).unwrap()).unwrap()
}

async fn queue(server: &TestServer, token: &str, body: serde_json::Value) -> serde_json::Value {
    let response = server
        .client
        .post(server.url("/api/v1/convert"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let json: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status, 201, "{json}");
    finished_job(server, token, json["data"]["id"].as_str().unwrap()).await
}

#[tokio::test]
async fn direct_and_queued_exports_report_the_same_failure_and_loss() {
    use serde_json::{Value, json};
    let server = conversion_server().await;
    let (token, _) = server
        .register("reporter", "reporter@maintenance.test", "Password!12345")
        .await;
    let (doc, file, _) = server.create_document(&token, "Report", "calc", None).await;
    let missing = Uuid::new_v4();
    let export = |suffix: &str| {
        server
            .client
            .post(server.url(&format!("/api/v1/documents/{doc}/export/{suffix}")))
            .bearer_auth(&token)
    };
    for (format, query, sheet, category) in [
        (
            "csv",
            format!("csv?sheet_id={missing}"),
            Some(missing),
            "missing_sheet",
        ),
        ("docx", "docx".into(), None, "unsupported"),
    ] {
        let direct = export(&query).send().await.unwrap();
        assert_eq!(direct.status(), 400);
        let error: Value = direct.json().await.unwrap();
        let report = &error["error"]["diagnostics"];
        assert_eq!(report[0]["category"], category, "{error}");
        if format == "csv" {
            assert_eq!(report[0]["location"], missing.to_string());
        }
        let job = queue(
            &server,
            &token,
            json!({"file_id":file, "target_format":format, "sheet_id":sheet}),
        )
        .await;
        assert_eq!(job["status"], "failed", "{job}");
        assert!(job["output_path"].is_null());
        assert_eq!(job["diagnostics"], *report);
        let download = server
            .client
            .get(server.url(&format!(
                "/api/v1/convert/{}/download",
                job["id"].as_str().unwrap()
            )))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(download.status(), 400);
        assert_eq!(
            download.json::<Value>().await.unwrap()["error"]["diagnostics"],
            *report
        );
    }
    let direct = export("csv").send().await.unwrap();
    let report = download_report(&direct);
    assert_eq!(report[0]["category"], "first_worksheet");
    let job = queue(
        &server,
        &token,
        json!({"file_id":file,"target_format":"csv"}),
    )
    .await;
    assert_eq!(job["status"], "completed");
    assert_eq!(job["diagnostics"], report);
    let download = server
        .client
        .get(server.url(&format!(
            "/api/v1/convert/{}/download",
            job["id"].as_str().unwrap()
        )))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(download_report(&download), report);
    assert_eq!(
        download.bytes().await.unwrap(),
        direct.bytes().await.unwrap()
    );
}

fn section_package(header: Option<&str>) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |path: &str, xml: &str| {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    };
    add(
        "[Content_Types].xml",
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
    );
    add(
        "_rels/.rels",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
    );
    add(
        "word/document.xml",
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Report</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="even" r:id="rId1"/></w:sectPr></w:body></w:document>"#,
    );
    add(
        "word/_rels/document.xml.rels",
        r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="custom/header-even.xml"/></Relationships>"#,
    );
    if let Some(xml) = header {
        add("word/custom/header-even.xml", xml);
    }
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn invalid_writer_import_preferences_do_not_store_a_file() {
    let server = conversion_server().await;
    let (token, _) = server
        .register("docprefs", "docprefs@maintenance.test", "Password!12345")
        .await;
    for raw in [
        r#"{"decimal":",","list":","}"#,
        r#"{"decimal":"12"}"#,
        r#"{"list":"?"}"#,
        "not json",
    ] {
        let form = reqwest::multipart::Form::new()
            .part(
                "file",
                reqwest::multipart::Part::bytes(section_package(Some("<hdr/>")))
                    .file_name("report.DOCX")
                    .mime_str(
                        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    )
                    .unwrap(),
            )
            .text("writer_field_symbols", raw);
        let reply = server
            .client
            .post(server.url("/api/v1/files/upload"))
            .bearer_auth(&token)
            .multipart(form)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 400, "{raw}");
        assert!(
            reply
                .text()
                .await
                .unwrap()
                .contains("Invalid Writer field separators")
        );
    }
    let response = server
        .client
        .get(server.url("/api/v1/files"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let files = response.json::<serde_json::Value>().await.unwrap();
    assert!(files["data"].as_array().unwrap().is_empty(), "{files}");
}

#[tokio::test]
async fn docx_diagnostics_keep_part_scope_and_original_through_http() {
    use serde_json::{Value, json};
    let server = conversion_server().await;
    let (token, _) = server
        .register("docreport", "docreport@maintenance.test", "Password!12345")
        .await;
    for (name, header, category) in [
        ("missing.docx", None, "missing_part"),
        ("malformed.docx", Some("<hdr><p></hdr>"), "invalid_xml"),
        (
            "running.docx",
            Some(
                r#"<hdr><p><fldSimple instr="REF missing \f"><r><t>EVEN</t></r></fldSimple></p></hdr>"#,
            ),
            "approximation",
        ),
    ] {
        let bytes = section_package(header);
        let form = reqwest::multipart::Form::new().part(
            "file",
            reqwest::multipart::Part::bytes(bytes.clone())
                .file_name(name)
                .mime_str("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
                .unwrap(),
        );
        let reply = server
            .client
            .post(server.url("/api/v1/files/upload"))
            .bearer_auth(&token)
            .multipart(form)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 201);
        let upload = reply.json::<Value>().await.unwrap();
        let data = &upload["data"];
        let report = &data["diagnostics"];
        assert_eq!(report[0]["category"], category, "{upload}");
        assert_eq!(report[0]["part"], "word/custom/header-even.xml");
        let original = server
            .client
            .get(server.url(data["original_download_url"].as_str().unwrap()))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(original.bytes().await.unwrap().as_ref(), bytes.as_slice());
        if category != "approximation" {
            assert!(data["document_id"].is_null());
            continue;
        }
        assert_eq!(report[0]["location"], "running text run 1");
        let doc = data["document_id"].as_str().unwrap();
        let direct = server
            .client
            .post(server.url(&format!("/api/v1/documents/{doc}/export/docx")))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(direct.status(), 200);
        assert_eq!(download_report(&direct), *report);
        let job = queue(
            &server,
            &token,
            json!({"file_id":data["id"],"target_format":"docx"}),
        )
        .await;
        assert_eq!(job["status"], "completed", "{job}");
        assert_eq!(job["diagnostics"], *report);
        let download = server
            .client
            .get(server.url(&format!(
                "/api/v1/convert/{}/download",
                job["id"].as_str().unwrap()
            )))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(download_report(&download), *report);
        for reply in [direct, download] {
            let result =
                syntra_export::docx::docx_to_writer(&reply.bytes().await.unwrap()).unwrap();
            assert_eq!(
                result
                    .professional
                    .first_section
                    .even_header
                    .unwrap()
                    .render(syntra_doc_engine::writer::PageCounters {
                        page: 2,
                        total: 2,
                        section: 2,
                        ..Default::default()
                    }),
                "EVEN"
            );
        }
    }
}

async fn upload_and_check_original(
    server: &TestServer,
    token: &str,
    name: &str,
    mime: &str,
    payload: &[u8],
) -> serde_json::Value {
    let file = reqwest::multipart::Part::bytes(payload.to_vec())
        .file_name(name.to_owned())
        .mime_str(mime)
        .unwrap();
    let reply = server
        .client
        .post(server.url("/api/v1/files/upload"))
        .bearer_auth(token)
        .multipart(reqwest::multipart::Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 201, "{name}");
    let mut upload = reply.json::<serde_json::Value>().await.unwrap();
    let data = upload["data"].take();
    let original = server
        .client
        .get(server.url(data["original_download_url"].as_str().unwrap()))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(original.status(), 200, "{name}");
    assert!(
        original.bytes().await.unwrap().as_ref() == payload,
        "Changed original: {name}"
    );
    data
}

#[tokio::test]
async fn repeated_note_images_keep_original_without_creating_a_partial_document() {
    use std::io::{Cursor, Write};
    const PART: &str = "word/notes/footnote-entries.xml";
    let source = include_bytes!("../../export/tests/fixtures/writer-citations.docx");
    let mut input = zip::ZipArchive::new(Cursor::new(source.as_slice())).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let size = input.by_name("word/media/footnote.png").unwrap().size() as usize;
    let cost = "data:image/png;base64,".len() + size.div_ceil(3) * 4;
    let count = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / cost + 1;
    for index in 0..input.len() {
        let mut file = input.by_index(index).unwrap();
        if file.name().unwrap() != PART {
            output.raw_copy_file(file).unwrap();
            continue;
        }
        let xml = std::io::read_to_string(&mut file).unwrap();
        let start = xml.find("<w:r xmlns:wp=").unwrap();
        let end = start + xml[start..].find("</w:r>").unwrap() + "</w:r>".len();
        let drawing = &xml[start..end];
        output
            .start_file(PART, zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(&xml.as_bytes()[..start]).unwrap();
        for id in 1..=count {
            let run = drawing.replace(r#"docPr id="1""#, &format!(r#"docPr id="{}""#, id + 2));
            output.write_all(run.as_bytes()).unwrap();
        }
        output.write_all(&xml.as_bytes()[end..]).unwrap();
    }
    let bytes = output.finish().unwrap().into_inner();
    let server = TestServer::new().await;
    let (token, _) = server
        .register(
            "noteimages",
            "noteimages@maintenance.test",
            "Password!12345",
        )
        .await;
    let data = upload_and_check_original(
        &server,
        &token,
        "pictures.docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        &bytes,
    )
    .await;
    assert!(data["document_id"].is_null(), "{data}");
    let error = &data["diagnostics"][0];
    assert_eq!(error["category"], "resource_limit", "{data}");
    assert_eq!(error["part"], PART);
    assert!(error["location"].as_str().unwrap().starts_with("byte "));
    let documents = server
        .db
        .run(|conn| {
            diesel::select(diesel::dsl::sql::<BigInt>(
                "(SELECT COUNT(*) FROM documents)",
            ))
            .get_result::<i64>(conn)
        })
        .await
        .unwrap();
    assert_eq!(documents, 0);
}

#[tokio::test]
async fn strict_upload_preserves_original_and_discloses_transitional_export() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register(
            "strictfiles",
            "strictfiles@maintenance.test",
            "Password!12345",
        )
        .await;
    for (ext, payload, part) in [
        (
            "docx",
            include_bytes!("../../export/tests/fixtures/strict.docx").as_slice(),
            "word/document.xml",
        ),
        (
            "xlsx",
            include_bytes!("../../export/tests/fixtures/strict.xlsx").as_slice(),
            "xl/workbook.xml",
        ),
        (
            "pptx",
            include_bytes!("../../export/tests/fixtures/strict.pptx").as_slice(),
            "ppt/presentation.xml",
        ),
    ] {
        let data = upload_and_check_original(
            &server,
            &token,
            &format!("strict.{ext}"),
            "application/octet-stream",
            payload,
        )
        .await;
        let notice = &data["diagnostics"][0];
        assert_eq!(notice["category"], "approximation", "{data}");
        assert_eq!(notice["part"], part);
        assert!(notice["message"].as_str().unwrap().contains("Strict OOXML"));
        let doc = data["document_id"].as_str().unwrap();
        let reply = server
            .client
            .post(server.url(&format!("/api/v1/documents/{doc}/export/{ext}")))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(download_report(&reply)[0], *notice);
        let bytes = reply.bytes().await.unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_ref())).unwrap();
        let root = std::io::read_to_string(zip.by_name("_rels/.rels").unwrap()).unwrap();
        let app = std::io::read_to_string(zip.by_name("docProps/app.xml").unwrap()).unwrap();
        assert!(root.contains("/relationships/extended-properties"));
        assert!(app.contains("<Company> A &lt; B </Company>"));
        assert!(app.contains("<Manager>林 &amp; Lee</Manager>"));
        assert!(!app.contains("purl.oclc.org"));
        assert!(root.contains(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
        ));
        assert!(!root.contains("purl.oclc.org"));
    }
}

#[tokio::test]
async fn original_only_extensions_never_create_editable_documents() {
    let server = TestServer::new().await;
    let (token, _) = server
        .register("variants", "variants@maintenance.test", "Password!12345")
        .await;
    // Even an otherwise importable Word payload must not override these extensions.
    let payload = section_package(Some("<hdr/>"));
    for extension in [
        "doc", "xls", "ppt", "DOCM", "xlsm", "pptm", "xlsb", "dot", "dotx", "dotm", "xlt", "xltx",
        "xltm", "pot", "potx", "potm", "pps", "ppsx", "ppsm", "odt", "ods", "odp",
    ] {
        let data = upload_and_check_original(
            &server,
            &token,
            &format!("original.{extension}"),
            "application/octet-stream",
            &payload,
        )
        .await;
        assert!(data["document_id"].is_null(), "{extension}");
        assert_eq!(data["diagnostics"][0]["category"], "unsupported", "{data}");
        assert_eq!(
            data["diagnostics"][0]["part"],
            extension.to_ascii_lowercase()
        );
    }
}

const NATIVE_ENCRYPTED: [(&str, ExportFormat); 3] = [
    ("example_password.docx", ExportFormat::Docx),
    ("example_password.xlsx", ExportFormat::Xlsx),
    ("testPPT_protected_passtika.pptx", ExportFormat::Pptx),
];

fn encrypted_fixture(name: &str) -> Vec<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../export/tests/fixtures/native-encrypted");
    std::fs::read(dir.join(name)).unwrap()
}

#[tokio::test]
async fn uploads_check_explicit_mime_and_inspect_generic_containers() {
    use syntra_export::ExportFormat::{Docx, Pptx, Xlsx};
    let server = TestServer::new().await;
    let (token, _) = server
        .register("typetest", "typetest@maintenance.test", "Password!12345")
        .await;
    for (name, format) in NATIVE_ENCRYPTED {
        let bytes = encrypted_fixture(name);
        let data =
            upload_and_check_original(&server, &token, name, format.mime_type(), &bytes).await;
        assert!(data["document_id"].is_null(), "{data}");
        let diagnostic = &data["diagnostics"][0];
        assert_eq!(diagnostic["category"], "unsupported", "{data}");
        assert_eq!(diagnostic["part"], "/", "{data}");
        assert_eq!(diagnostic["location"], "container", "{data}");
    }
    let payload = section_package(Some("<hdr/>"));
    for (i, (format, mime, issue)) in [
        (Docx, Xlsx.mime_type(), Some("Content-Type")),
        (Xlsx, Pptx.mime_type(), Some("Content-Type")),
        (Pptx, Docx.mime_type(), Some("Content-Type")),
        (
            Docx,
            "application/vnd.ms-word.document.macroEnabled.12",
            Some("Content-Type"),
        ),
        (Docx, "application/octet-stream", None),
        (Docx, "application/zip", None),
        (Xlsx, "application/zip", Some("/word/document.xml")),
        (Pptx, "application/octet-stream", Some("/word/document.xml")),
    ]
    .into_iter()
    .enumerate()
    {
        let data = upload_and_check_original(
            &server,
            &token,
            &format!("type-{i}.{format}"),
            mime,
            &payload,
        )
        .await;
        assert_eq!(data["document_id"].is_null(), issue.is_some(), "{data}");
        if let Some(location) = issue {
            assert_eq!(
                data["diagnostics"][0]["category"], "invalid_package",
                "{data}"
            );
            assert_eq!(data["diagnostics"][0]["location"], location, "{data}");
        }
    }
}

// Keep the reviewed projects opaque. Only change the main content type
// for templates and the slide show. No Office process opens these files.
fn macro_variant(source: &[u8], from: &str, to: &str) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut input = zip::ZipArchive::new(Cursor::new(source)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..input.len() {
        let file = input.by_index(index).unwrap();
        if file.name().unwrap() != "[Content_Types].xml" {
            output.raw_copy_file(file).unwrap();
            continue;
        }
        let xml = std::io::read_to_string(file).unwrap();
        assert_eq!(xml.matches(from).count(), 1);
        output
            .start_file(
                "[Content_Types].xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        output.write_all(xml.replace(from, to).as_bytes()).unwrap();
    }
    output.finish().unwrap().into_inner()
}

async fn verify_vba_uploads(
    server: &TestServer,
    token: &str,
    folder: &std::path::Path,
) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let mut evidence = serde_json::json!({});
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../export/tests/fixtures/vba");
    for (source, normal, part, from, variants) in [
        (
            "docm",
            "docx",
            "word/vbaProject.bin",
            "document.macroEnabled",
            &[("dotm", "template.macroEnabledTemplate")][..],
        ),
        (
            "xlsm",
            "xlsx",
            "xl/vbaProject.bin",
            "sheet.macroEnabled",
            &[("xltm", "template.macroEnabled")][..],
        ),
        (
            "pptm",
            "pptx",
            "ppt/vbaProject.bin",
            "presentation.macroEnabled",
            &[
                ("potm", "template.macroEnabled"),
                ("ppsm", "slideshow.macroEnabled"),
            ][..],
        ),
    ] {
        let original = std::fs::read(dir.join(format!("SimpleMacro.{source}.bin"))).unwrap();
        for (ext, to) in std::iter::once((source, from)).chain(variants.iter().copied()) {
            let bytes = if ext == source {
                original.clone()
            } else {
                macro_variant(&original, from, to)
            };
            let name = format!("SimpleMacro.{ext}");
            std::fs::write(folder.join(format!("{name}.bin")), &bytes).unwrap();
            let mut row = serde_json::json!({"sha256":format!("{:x}", Sha256::digest(&bytes))});
            for (key, filename) in [
                ("original", name.clone()),
                ("renamed", format!("renamed-{ext}.{normal}")),
            ] {
                let data = upload_and_check_original(
                    server,
                    token,
                    &filename,
                    "application/octet-stream",
                    &bytes,
                )
                .await;
                assert!(data["document_id"].is_null(), "{data}");
                let reason = &data["diagnostics"][0];
                assert_eq!(reason["category"], "unsupported", "{data}");
                if key == "original" {
                    assert_eq!(reason["part"], ext);
                    assert_eq!(reason["location"], "format");
                } else {
                    assert_eq!(reason["part"], part, "{data}");
                    assert!(
                        reason["location"]
                            .as_str()
                            .unwrap()
                            .starts_with("ZIP entry "),
                        "{data}"
                    );
                }
                row[key] = reason.clone();
            }
            evidence[name] = row;
        }
    }
    evidence
}

#[tokio::test]
#[ignore = "requires LibreOffice variants in SYNTRA_OFFICE_OUTPUT"]
async fn libreoffice_variants_retain_verified_originals() {
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::fs;
    let folder = std::path::PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    let variants = folder.join("variants");
    let output = variants.join("uploads.json");
    fs::write(&output, r#"{"result":"incomplete"}"#).unwrap();
    let sources = fs::read(variants.join("sources.json")).unwrap();
    let report: Value = serde_json::from_slice(&sources).unwrap();
    let digest = |data: &[u8]| format!("{:x}", Sha256::digest(data));
    assert_eq!(report["result"], "passed");
    assert_eq!(
        report["generator_sha256"],
        digest(include_bytes!("../../../e2e/tests/office_variants.py"))
    );
    let server = TestServer::new().await;
    let (token, _) = server
        .register(
            "variantfiles",
            "variantfiles@maintenance.test",
            "Password!12345",
        )
        .await;
    let mut evidence =
        json!({"result":"incomplete", "sources_sha256":digest(&sources), "samples": {}});
    let native_extensions = NATIVE_ENCRYPTED.map(|(name, format)| (name, [format.extension()]));
    for (source, extensions, native) in [
        ("binary.xlsb", &["xlsb"][..]),
        (
            "sections.docx",
            &["doc", "dot", "odt", "docx", "dotx", "docm"][..],
        ),
        (
            "imported-standard.xlsx",
            &["xls", "xlt", "ods", "xlsx", "xltx", "xlsm"][..],
        ),
        (
            "imported-standard.pptx",
            &["ppt", "pot", "pps", "odp", "pptx", "potx", "ppsx", "pptm"][..],
        ),
    ]
    .into_iter()
    .map(|(source, extensions)| (source, extensions, false))
    .chain(
        native_extensions
            .iter()
            .map(|(name, ext)| (*name, ext.as_slice(), true)),
    ) {
        let hash = if native {
            digest(&encrypted_fixture(source))
        } else if source == "binary.xlsb" {
            digest(include_bytes!("../../export/tests/fixtures/binary.xlsb"))
        } else {
            digest(&fs::read(folder.join(source)).unwrap())
        };
        for &ext in extensions {
            let name = if native {
                source.to_owned()
            } else {
                format!("sample.{ext}")
            };
            let item = &report["samples"][&name];
            let bytes = fs::read(variants.join(&name)).unwrap();
            assert_eq!(item["sha256"], digest(&bytes));
            assert_eq!(item["source"], source);
            assert_eq!(item["source_sha256"], hash);
            let normal = if ext == "xlsb" {
                assert_eq!(item["sha256"], hash);
                "xlsx"
            } else {
                source.rsplit_once('.').unwrap().1
            };
            let encrypted = normal == ext;
            assert_eq!(item["encrypted"], encrypted);
            let data = upload_and_check_original(
                &server,
                &token,
                &name,
                "application/octet-stream",
                &bytes,
            )
            .await;
            assert!(data["document_id"].is_null(), "{name}");
            let diagnostic = &data["diagnostics"][0];
            assert_eq!(diagnostic["category"], "unsupported", "{data}");
            assert_eq!(
                diagnostic["location"],
                if encrypted { "container" } else { "format" },
                "{name}"
            );
            evidence["samples"][&name] = json!({"sha256":item["sha256"],"diagnostic":diagnostic});
            if native || (!encrypted && !ext.starts_with("od")) {
                let renamed_ext = if native {
                    assert_eq!(item["sha256"], hash);
                    if ext == "docx" { "xlsx" } else { "docx" }
                } else {
                    normal
                };
                let legacy = matches!(ext, "doc" | "dot" | "xls" | "xlt" | "ppt" | "pot" | "pps");
                assert_eq!(item["main_type"].is_string(), !legacy && !native);
                if legacy {
                    assert_eq!(item["detected"], item["filter"]);
                }
                let renamed = upload_and_check_original(
                    &server,
                    &token,
                    &format!("renamed-{ext}.{renamed_ext}"),
                    "application/octet-stream",
                    &bytes,
                )
                .await;
                assert!(renamed["document_id"].is_null(), "{renamed}");
                let reason = &renamed["diagnostics"][0];
                assert_eq!(reason["category"], "unsupported", "{renamed}");
                if legacy || native {
                    assert_eq!(reason["part"], "/", "{renamed}");
                    assert_eq!(reason["location"], "container", "{renamed}");
                } else {
                    assert_eq!(reason["part"], "[Content_Types].xml", "{renamed}");
                    if ext == "xlsb" {
                        assert_eq!(reason["location"], "/xl/workbook.bin", "{renamed}");
                    }
                }
                evidence["samples"][name]["renamed"] = reason.clone();
            }
            fs::write(&output, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
        }
    }
    assert_eq!(
        report["samples"].as_object().unwrap().len(),
        evidence["samples"].as_object().unwrap().len()
    );
    evidence["vba"] = verify_vba_uploads(&server, &token, &variants).await;
    for ext in ["docx", "xlsx", "pptx"] {
        let name = format!("linked.{ext}");
        let bytes = fs::read(variants.join(&name)).unwrap();
        let data =
            upload_and_check_original(&server, &token, &name, "application/octet-stream", &bytes)
                .await;
        assert!(data["document_id"].is_string(), "{data}");
        evidence["linked"][ext] =
            json!({"sha256":digest(&bytes), "diagnostics":data["diagnostics"]});
    }
    evidence["result"] = json!("passed");
    fs::write(output, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
}
