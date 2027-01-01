#[allow(dead_code)]
pub mod conversion;

use std::sync::Arc;

use diesel::prelude::*;
use syntra_server::database::RunQueryDsl;

use salvo::conn::Acceptor;
use salvo::prelude::*;
use syntra_collab::CollabManager;
use syntra_server::config::{
    AiConfig, AppConfig, AuthConfig, DatabaseConfig, RateLimitConfig, ServerConfig, StorageConfig,
    TrashConfig,
};
use syntra_server::routes::create_router;
use syntra_server::services::{AiService, NotificationBus, StorageBackend, WopiSessionStore};
use syntra_server::state::{AppState, DbPool};

/// A self-contained test server backed by a temporary SQLite database.
///
/// Each instance has its own database, storage directory, and HTTP listener so
/// tests remain fully isolated from one another.
pub struct TestServer {
    pub base_url: String,
    pub client: reqwest::Client,
    pub db: DbPool,
    #[allow(dead_code)] // Isolated handler backpressure tests reuse the real authenticated state.
    pub state: Arc<AppState>,
    pub notifications: Arc<NotificationBus>,
    // Hold the tempdir so it is not deleted until the TestServer is dropped.
    pub _temp_dir: tempfile::TempDir,
}

impl TestServer {
    /// Spin up a fresh test server on a random available port.
    pub async fn new() -> Self {
        Self::new_with_ai(AiConfig::default()).await
    }

    pub async fn new_with_ai(ai_config: AiConfig) -> Self {
        Self::new_configured(ai_config, 2, 30, 900, 15_000, 3_000, None).await
    }

    #[allow(dead_code)] // Only transport-specific integration binaries use this constructor.
    pub async fn new_with_body_timeouts(idle_secs: u64, total_secs: u64) -> Self {
        Self::new_configured(
            AiConfig::default(),
            2,
            idle_secs,
            total_secs,
            15_000,
            3_000,
            None,
        )
        .await
    }

    #[allow(dead_code)] // Save-deadline tests exercise the actual SQLite worker.
    pub async fn new_with_database_deadlines(operation_ms: u64, busy_ms: u64) -> Self {
        Self::new_configured(AiConfig::default(), 2, 30, 900, operation_ms, busy_ms, None).await
    }

    #[allow(dead_code)] // Controlled loopback S3 gates exercise HTTP storage races.
    pub async fn new_with_s3_endpoint(endpoint: &str) -> Self {
        let url = reqwest::Url::parse(endpoint).expect("valid controlled S3 endpoint");
        let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
        assert!(
            host.parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback()),
            "controlled S3 endpoint must use a loopback IP"
        );
        Self::new_configured(
            AiConfig::default(),
            2,
            30,
            900,
            15_000,
            3_000,
            Some(endpoint),
        )
        .await
    }

    #[allow(dead_code)] // Queue isolation needs capacity for HTTP, workers and lease cleanup.
    pub async fn new_with_database_capacity(max_connections: u32) -> Self {
        Self::new_configured(
            AiConfig::default(),
            max_connections,
            30,
            900,
            15_000,
            3_000,
            None,
        )
        .await
    }

    async fn new_configured(
        ai_config: AiConfig,
        max_connections: u32,
        idle_secs: u64,
        total_secs: u64,
        operation_ms: u64,
        busy_ms: u64,
        s3_endpoint: Option<&str>,
    ) -> Self {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let db_path = temp_dir.path().join("test.db");
        let storage_path = temp_dir.path().join("files");

        std::fs::create_dir_all(&storage_path).unwrap();

        let db_url = db_path.to_string_lossy().to_string();
        let db = DbPool::with_timeouts(
            &db_url,
            max_connections,
            std::time::Duration::from_secs(3),
            std::time::Duration::from_millis(operation_ms),
            std::time::Duration::from_millis(busy_ms),
        )
        .unwrap();

        // Use production's startup lease while opening the first connection,
        // along with the same SQLite parser, atomic runner and catalog.
        db.run_startup_migrations(syntra_server::migrations::run)
            .await
            .unwrap();

        let mut config = AppConfig {
            server: ServerConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                cors_origins: vec![],
            },
            database: DatabaseConfig {
                url: db_url,
                max_connections,
                checkout_timeout_ms: 3_000,
                operation_timeout_ms: operation_ms,
                busy_timeout_ms: busy_ms,
            },
            auth: AuthConfig {
                jwt_secret: "test-secret-key-for-testing-only".to_string(),
                jwt_expiry_hours: 24,
                refresh_expiry_days: 30,
            },
            storage: StorageConfig {
                upload_idle_timeout_seconds: idle_secs,
                upload_total_timeout_seconds: total_secs,
                base_path: storage_path.to_string_lossy().into_owned(),
                max_upload_size_mb: 10,
                default_quota_mb: 100,
                backend: None,
                s3_bucket: None,
                s3_region: None,
                s3_access_key: None,
                s3_secret_key: None,
                s3_endpoint: None,
            },
            rate_limit: RateLimitConfig::default(),
            ai: ai_config,
            trash: TrashConfig::default(),
            maintenance: Default::default(),
        };
        if let Some(endpoint) = s3_endpoint {
            config.storage.backend = Some("s3".into());
            config.storage.s3_bucket = Some("test".into());
            config.storage.s3_region = Some("us-east-1".into());
            config.storage.s3_access_key = Some("test-access".into());
            config.storage.s3_secret_key = Some("test-secret".into());
            config.storage.s3_endpoint = Some(endpoint.into());
        }

        let db_clone = db.clone();
        let client = Self::loopback_client();
        let storage = Arc::new(
            match StorageBackend::from_config(&config.storage).unwrap() {
                StorageBackend::S3(s3) => StorageBackend::S3(s3.with_client(client.clone())),
                local => local,
            },
        );
        storage.attach_database(db.clone()).unwrap();
        let ai = config.ai.enabled.then(|| {
            AiService::new(config.ai.clone(), reqwest::Client::builder().no_proxy()).unwrap()
        });
        let notifications = Arc::new(NotificationBus::new());
        let state = Arc::new(AppState {
            capacity: Default::default(),
            db: db_clone,
            config,
            storage,
            collab: CollabManager::new(),
            started_at: chrono::Utc::now(),
            ai,
            thumbnail: None,
            notifications: notifications.clone(),
            wopi_sessions: Arc::new(WopiSessionStore::new()),
        });

        let router = create_router(state.clone());

        // Bind to port 0 so the OS assigns an available port. Extract the
        // actual address from the acceptor *before* spawning the server so
        // there is no race.
        let acceptor = TcpListener::new("127.0.0.1:0").bind().await;
        let addr = acceptor.holdings()[0]
            .local_addr
            .clone()
            .into_std()
            .unwrap();
        let base_url = format!("http://{}", addr);

        // Spawn the Salvo server in the background.
        tokio::spawn(async move {
            Server::new(acceptor).serve(router).await;
        });

        // Give the server a moment to start accepting connections.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        TestServer {
            base_url,
            client,
            db,
            state,
            notifications,
            _temp_dir: temp_dir,
        }
    }

    /// Build a full URL from a path.
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    pub fn loopback_client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    /// Register a new user and return (token, response_body).
    pub async fn register(
        &self,
        username: &str,
        email: &str,
        password: &str,
    ) -> (String, serde_json::Value) {
        self.auth_request(
            "register",
            201,
            serde_json::json!({"username": username, "email": email, "password": password}),
        )
        .await
    }

    /// Log in an existing user and return (token, response_body).
    pub async fn login(&self, email: &str, password: &str) -> (String, serde_json::Value) {
        self.auth_request(
            "login",
            200,
            serde_json::json!({"email": email, "password": password}),
        )
        .await
    }

    pub async fn send_timed(action: &str, request: reqwest::RequestBuilder) -> reqwest::Response {
        // libtest can buffer panic output until the entire suite has finished.
        let start = chrono::Utc::now().timestamp_millis();
        request.send().await.unwrap_or_else(|error| {
            panic!(
                "request={action} pid={} start_ms={start} error_ms={} {error:?}",
                std::process::id(),
                chrono::Utc::now().timestamp_millis()
            )
        })
    }

    async fn auth_request(
        &self,
        action: &str,
        expected: u16,
        payload: serde_json::Value,
    ) -> (String, serde_json::Value) {
        let request = self
            .client
            .post(self.url(&format!("/api/v1/auth/{action}")))
            .json(&payload);
        let resp = Self::send_timed(action, request).await;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(
            status, expected,
            "{action} failed with status {status}: {body}"
        );
        let token = body["data"]["token"].as_str().unwrap().to_string();
        (token, body)
    }

    /// Build an `Authorization: Bearer <token>` header map.
    pub fn auth_header(&self, token: &str) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {}", token).parse().unwrap(),
        );
        headers
    }

    /// Helper: create a document and return (doc_id, file_id, response_body).
    pub async fn create_document(
        &self,
        token: &str,
        name: &str,
        document_type: &str,
        parent_id: Option<&str>,
    ) -> (String, String, serde_json::Value) {
        let mut payload = serde_json::json!({
            "name": name,
            "document_type": document_type,
        });
        if let Some(pid) = parent_id {
            payload["parent_id"] = serde_json::Value::String(pid.to_string());
        }

        let resp = self
            .client
            .post(self.url("/api/v1/documents"))
            .headers(self.auth_header(token))
            .json(&payload)
            .send()
            .await
            .unwrap();

        let status = resp.status();
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(
            status, 201,
            "create_document failed with status {status}: {body}"
        );
        let doc_id = body["data"]["id"].as_str().unwrap().to_string();
        let file_id = body["data"]["file_id"].as_str().unwrap().to_string();
        (doc_id, file_id, body)
    }

    /// Helper: create a folder and return (folder_id, response_body).
    pub async fn create_folder(
        &self,
        token: &str,
        name: &str,
        parent_id: Option<&str>,
    ) -> (String, serde_json::Value) {
        let mut payload = serde_json::json!({ "name": name });
        if let Some(pid) = parent_id {
            payload["parent_id"] = serde_json::Value::String(pid.to_string());
        }

        let resp = self
            .client
            .post(self.url("/api/v1/folders"))
            .headers(self.auth_header(token))
            .json(&payload)
            .send()
            .await
            .unwrap();

        let status = resp.status();
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(
            status, 201,
            "create_folder failed with status {status}: {body}"
        );
        let folder_id = body["data"]["id"].as_str().unwrap().to_string();
        (folder_id, body)
    }

    /// Promote a user to admin role directly via SQL.
    pub async fn make_admin(&self, user_id_val: &str) {
        let mut conn = self.db.clone();
        use syntra_server::database::schema::users::dsl::*;
        diesel::update(users.filter(id.eq(user_id_val)))
            .set(role.eq("admin"))
            .execute(&mut conn)
            .await
            .unwrap();
    }

    /// Insert a notification directly via SQL (useful for testing read/delete).
    pub async fn insert_notification(
        &self,
        user_id_val: &str,
        title_val: &str,
        message_val: &str,
    ) -> String {
        let notification_id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().to_rfc3339();
        let mut conn = self.db.clone();

        use syntra_server::database::models::NewNotification;
        use syntra_server::database::schema::notifications::dsl::*;

        let new_notif = NewNotification {
            id: notification_id.clone(),
            user_id: user_id_val.to_string(),
            notification_type: "system".to_string(),
            title: title_val.to_string(),
            message: Some(message_val.to_string()),
            link: None,
            is_read: false,
            created_at: now,
        };

        diesel::insert_into(notifications)
            .values(&new_notif)
            .execute(&mut conn)
            .await
            .unwrap();

        notification_id
    }
}

/// Own all real connections and queue positions after prior SQL/lease cleanup
/// is genuinely idle. Pending admissions are polled inline in one executor
/// turn, so a WS timer cannot take a slot between spawning queued tasks.
#[allow(dead_code)]
pub struct OccupiedPool {
    db: DbPool,
    leases: Vec<syntra_server::database::DatabaseLease>,
    pending: Vec<
        futures_util::future::BoxFuture<
            'static,
            std::result::Result<(), syntra_server::error::AppError>,
        >,
    >,
}
#[allow(dead_code)]
impl OccupiedPool {
    pub async fn hold(server: &TestServer) -> Self {
        use std::time::Duration;
        use syntra_server::database::ConnectionSource;
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut quiet = None;
            let mut checkouts = server.db.state().checkouts;
            loop {
                let state = server.db.state();
                if state.admitted_operations == 0
                    && state.connections == state.idle_connections
                    && state.checkouts == checkouts
                {
                    let since = quiet.get_or_insert_with(tokio::time::Instant::now);
                    if since.elapsed() >= Duration::from_millis(20) {
                        break;
                    }
                } else {
                    quiet = None;
                    checkouts = state.checkouts;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("prior queries, initial WS timer, and connection cleanup retire before saturation");
        let mut db = server.db.clone();
        let leases = vec![db.lease().await.unwrap(), db.lease().await.unwrap()];
        assert_eq!(
            server.db.state().admitted_operations,
            2,
            "both real connections are ours before queueing"
        );
        let mut pending: Vec<
            futures_util::future::BoxFuture<
                'static,
                std::result::Result<(), syntra_server::error::AppError>,
            >,
        > = Vec::new();
        for _ in 0..2 {
            let db = server.db.clone();
            let mut request = Box::pin(async move {
                db.run(|_| Ok::<_, syntra_server::error::AppError>(()))
                    .await
            });
            assert!(
                futures_util::poll!(request.as_mut()).is_pending(),
                "each queued request is actually admitted and waiting for our held connections"
            );
            pending.push(request);
        }
        assert_eq!(
            server.db.state().admitted_operations,
            4,
            "all four slots belong to this fixture"
        );
        Self {
            db: server.db.clone(),
            leases,
            pending,
        }
    }
    pub async fn release(self) {
        drop(self.leases);
        for pending in self.pending {
            pending.await.unwrap();
        }
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                let state = self.db.state();
                if state.admitted_operations == 0 && state.connections == state.idle_connections {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("every owned queued query and lease cleanup retires after release");
    }
}

#[allow(dead_code)]
pub fn writer_snapshot(fields: serde_json::Value) -> serde_json::Value {
    let mut model =
        serde_json::to_value(syntra_doc_engine::WriterDocument::new("Fixture".into())).unwrap();
    model
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    model
}
