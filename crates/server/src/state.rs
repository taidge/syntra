use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::config::AppConfig;
use syntra_collab::CollabManager;

use crate::services::AiService;
use crate::services::NotificationBus;
use crate::services::StorageBackend;
use crate::services::ThumbnailService;
use crate::services::WopiSessionStore;

pub type DbPool = crate::database::Database;

/// Bound concurrent bodies and imports per application. Request handlers
/// and their blocking workers retain the same permits through cancellation.
pub struct RequestCapacity {
    pub uploads: Arc<Semaphore>,
    pub(crate) imports: Arc<Semaphore>,
    pub(crate) chunks: Arc<Semaphore>,
    pub(crate) completions: Arc<Semaphore>,
    pub(crate) saves: Arc<Semaphore>,
    pub(crate) conversions: std::sync::OnceLock<tokio::sync::watch::Sender<()>>,
}

impl Default for RequestCapacity {
    fn default() -> Self {
        let slots = |count| Arc::new(Semaphore::new(count));
        Self {
            uploads: slots(4),
            imports: slots(2),
            chunks: slots(4),
            completions: slots(2),
            saves: slots(4),
            conversions: Default::default(),
        }
    }
}

/// Shared application state injected into Salvo's [`Depot`] for every request.
pub struct AppState {
    pub capacity: RequestCapacity,
    pub db: DbPool,
    pub config: AppConfig,
    pub storage: Arc<StorageBackend>,
    pub collab: CollabManager,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub ai: Option<AiService>,
    /// Image thumbnail generator.
    pub thumbnail: Option<ThumbnailService>,
    pub notifications: Arc<NotificationBus>,
    pub wopi_sessions: Arc<WopiSessionStore>,
}
