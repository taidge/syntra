CREATE TABLE users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL,
    email TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    display_name TEXT,
    avatar_url TEXT,
    role TEXT NOT NULL DEFAULT 'editor',
    storage_used INTEGER NOT NULL DEFAULT 0,
    storage_quota INTEGER,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    last_login_at TEXT
, tenant_id TEXT REFERENCES tenants(id));

CREATE TABLE files (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL,
    mime_type TEXT,
    size INTEGER NOT NULL DEFAULT 0,
    owner_id TEXT NOT NULL REFERENCES users(id),
    parent_id TEXT REFERENCES files(id),
    is_folder BOOLEAN NOT NULL DEFAULT FALSE,
    is_trashed BOOLEAN NOT NULL DEFAULT FALSE,
    trashed_at TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
, room_id TEXT REFERENCES rooms(id), thumbnail_path TEXT, sort_order INTEGER NOT NULL DEFAULT 0);

CREATE TABLE documents (
    id TEXT PRIMARY KEY,
    file_id TEXT NOT NULL UNIQUE REFERENCES files(id),
    doc_type TEXT NOT NULL,
    content TEXT,
    version INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE versions (
    id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL REFERENCES documents(id),
    version_number INTEGER NOT NULL,
    content TEXT,
    created_by TEXT NOT NULL REFERENCES users(id),
    label TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE shares (
    id TEXT PRIMARY KEY,
    file_id TEXT NOT NULL REFERENCES files(id),
    shared_by TEXT NOT NULL REFERENCES users(id),
    shared_with TEXT REFERENCES users(id),
    permission TEXT NOT NULL,
    public_token TEXT UNIQUE,
    expires_at TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
, shared_with_group TEXT REFERENCES groups(id), password_hash TEXT);

CREATE TABLE comments (
    id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL REFERENCES documents(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    content TEXT NOT NULL,
    parent_id TEXT REFERENCES comments(id),
    is_resolved BOOLEAN NOT NULL DEFAULT FALSE,
    position TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE notifications (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id),
    notification_type TEXT NOT NULL,
    title TEXT NOT NULL,
    message TEXT,
    link TEXT,
    is_read BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE activity_logs (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id),
    action TEXT NOT NULL,
    resource_type TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    details TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
, ip_address TEXT, user_agent TEXT);

CREATE INDEX idx_users_email ON users(email);

CREATE INDEX idx_files_owner_id ON files(owner_id);

CREATE INDEX idx_files_parent_id ON files(parent_id);

CREATE INDEX idx_documents_file_id ON documents(file_id);

CREATE INDEX idx_versions_document_id ON versions(document_id);

CREATE INDEX idx_shares_file_id ON shares(file_id);

CREATE INDEX idx_shares_shared_with ON shares(shared_with);

CREATE INDEX idx_shares_public_token ON shares(public_token);

CREATE INDEX idx_comments_document_id ON comments(document_id);

CREATE INDEX idx_notifications_user_id ON notifications(user_id);

CREATE INDEX idx_notifications_is_read ON notifications(is_read);

CREATE INDEX idx_activity_logs_user_id ON activity_logs(user_id);

CREATE INDEX idx_activity_logs_created_at ON activity_logs(created_at);

CREATE TABLE rooms (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    room_type TEXT NOT NULL DEFAULT 'collaboration',
    owner_id TEXT NOT NULL REFERENCES users(id),
    is_archived INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
, logo_url TEXT, color TEXT, storage_quota INTEGER, auto_delete_days INTEGER, auto_delete_enabled INTEGER NOT NULL DEFAULT 0);

CREATE TABLE room_members (
    id TEXT PRIMARY KEY NOT NULL,
    room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id),
    role TEXT NOT NULL DEFAULT 'viewer',
    joined_at TEXT NOT NULL,
    UNIQUE(room_id, user_id)
);

CREATE INDEX idx_rooms_owner ON rooms(owner_id);

CREATE INDEX idx_room_members_room ON room_members(room_id);

CREATE INDEX idx_room_members_user ON room_members(user_id);

CREATE TABLE groups (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    created_by TEXT NOT NULL REFERENCES users(id),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE group_members (
    id TEXT PRIMARY KEY NOT NULL,
    group_id TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id),
    added_at TEXT NOT NULL,
    UNIQUE(group_id, user_id)
);

CREATE INDEX idx_groups_created_by ON groups(created_by);

CREATE INDEX idx_group_members_group ON group_members(group_id);

CREATE INDEX idx_group_members_user ON group_members(user_id);

CREATE TABLE tags (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    color TEXT,
    owner_id TEXT NOT NULL REFERENCES users(id),
    created_at TEXT NOT NULL,
    UNIQUE(name, owner_id)
);

CREATE TABLE file_tags (
    id TEXT PRIMARY KEY NOT NULL,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    UNIQUE(file_id, tag_id)
);

CREATE INDEX idx_tags_owner ON tags(owner_id);

CREATE INDEX idx_file_tags_file ON file_tags(file_id);

CREATE INDEX idx_file_tags_tag ON file_tags(tag_id);

CREATE TABLE favorites (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    UNIQUE(user_id, file_id)
);

CREATE INDEX idx_favorites_user ON favorites(user_id);

CREATE TABLE recent_files (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    accessed_at TEXT NOT NULL,
    UNIQUE(user_id, file_id)
);

CREATE INDEX idx_recent_files_user ON recent_files(user_id);

CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    token_hash TEXT NOT NULL,
    ip_address TEXT,
    user_agent TEXT,
    is_active INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    last_activity_at TEXT NOT NULL
);

CREATE INDEX idx_sessions_user ON sessions(user_id);

CREATE INDEX idx_sessions_token_hash ON sessions(token_hash);

CREATE TABLE totp_secrets (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) UNIQUE,
    secret TEXT NOT NULL,
    is_enabled INTEGER NOT NULL DEFAULT 0,
    backup_codes TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE password_policies (
    id TEXT PRIMARY KEY NOT NULL,
    min_length INTEGER NOT NULL DEFAULT 8,
    require_uppercase INTEGER NOT NULL DEFAULT 1,
    require_lowercase INTEGER NOT NULL DEFAULT 1,
    require_digit INTEGER NOT NULL DEFAULT 1,
    require_special INTEGER NOT NULL DEFAULT 0,
    max_age_days INTEGER,
    updated_by TEXT NOT NULL REFERENCES users(id),
    updated_at TEXT NOT NULL
);

CREATE TABLE ip_restrictions (
    id TEXT PRIMARY KEY NOT NULL,
    ip_range TEXT NOT NULL,
    restriction_type TEXT NOT NULL DEFAULT 'allow',
    description TEXT,
    created_by TEXT NOT NULL REFERENCES users(id),
    created_at TEXT NOT NULL
);

CREATE INDEX idx_ip_restrictions_type ON ip_restrictions(restriction_type);

CREATE TABLE webhooks (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    secret TEXT,
    events TEXT NOT NULL,
    is_active INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL REFERENCES users(id),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE webhook_deliveries (
    id TEXT PRIMARY KEY NOT NULL,
    webhook_id TEXT NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    event TEXT NOT NULL,
    payload TEXT NOT NULL,
    response_status INTEGER,
    response_body TEXT,
    delivered_at TEXT NOT NULL,
    success INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_webhooks_created_by ON webhooks(created_by);

CREATE INDEX idx_webhook_deliveries_webhook ON webhook_deliveries(webhook_id);

CREATE INDEX idx_webhook_deliveries_delivered ON webhook_deliveries(delivered_at);

CREATE TABLE branding_settings (
    id TEXT PRIMARY KEY NOT NULL,
    logo_url TEXT,
    favicon_url TEXT,
    app_name TEXT NOT NULL DEFAULT 'Syntra Office',
    primary_color TEXT,
    custom_css TEXT,
    updated_by TEXT NOT NULL REFERENCES users(id),
    updated_at TEXT NOT NULL
);

CREATE TABLE smtp_settings (
    id TEXT PRIMARY KEY NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL DEFAULT 587,
    username TEXT,
    password TEXT,
    from_email TEXT NOT NULL,
    from_name TEXT NOT NULL DEFAULT 'Syntra Office',
    use_tls INTEGER NOT NULL DEFAULT 1,
    updated_by TEXT NOT NULL REFERENCES users(id),
    updated_at TEXT NOT NULL
);

CREATE TABLE templates (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    doc_type TEXT NOT NULL,
    content TEXT,
    thumbnail_url TEXT,
    is_global INTEGER NOT NULL DEFAULT 0,
    created_by TEXT NOT NULL REFERENCES users(id),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_templates_doc_type ON templates(doc_type);

CREATE INDEX idx_templates_created_by ON templates(created_by);

CREATE TABLE invitations (
    id TEXT PRIMARY KEY NOT NULL,
    email TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'editor',
    invited_by TEXT NOT NULL REFERENCES users(id),
    token TEXT NOT NULL UNIQUE,
    message TEXT,
    is_accepted INTEGER NOT NULL DEFAULT 0,
    accepted_at TEXT,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_invitations_email ON invitations(email);

CREATE INDEX idx_invitations_token ON invitations(token);

CREATE TABLE upload_sessions (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    file_name TEXT NOT NULL,
    mime_type TEXT,
    total_size INTEGER NOT NULL,
    uploaded_size INTEGER NOT NULL DEFAULT 0,
    chunk_count INTEGER NOT NULL DEFAULT 0,
    parent_id TEXT,
    room_id TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE INDEX idx_upload_sessions_user ON upload_sessions(user_id);

CREATE INDEX idx_upload_sessions_status ON upload_sessions(status);

CREATE TABLE file_locks (
    id TEXT PRIMARY KEY NOT NULL,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    locked_by TEXT NOT NULL REFERENCES users(id),
    lock_token TEXT NOT NULL UNIQUE,
    lock_type TEXT NOT NULL DEFAULT 'exclusive',
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_file_locks_file ON file_locks(file_id);

CREATE INDEX idx_file_locks_token ON file_locks(lock_token);

CREATE TABLE user_presence (
    id TEXT PRIMARY KEY NOT NULL,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id),
    session_id TEXT,
    cursor_position TEXT,
    is_active INTEGER NOT NULL DEFAULT 1,
    last_seen_at TEXT NOT NULL,
    joined_at TEXT NOT NULL,
    UNIQUE(document_id, user_id)
);

CREATE INDEX idx_user_presence_doc ON user_presence(document_id);

CREATE INDEX idx_user_presence_user ON user_presence(user_id);

CREATE TABLE user_settings (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    setting_key TEXT NOT NULL,
    setting_value TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(user_id, setting_key)
);

CREATE INDEX idx_user_settings_user ON user_settings(user_id);

CREATE TABLE watermark_settings (
    id TEXT PRIMARY KEY NOT NULL,
    text TEXT,
    opacity REAL NOT NULL DEFAULT 0.2,
    font_size INTEGER NOT NULL DEFAULT 48,
    rotation INTEGER NOT NULL DEFAULT -45,
    is_enabled INTEGER NOT NULL DEFAULT 0,
    updated_by TEXT NOT NULL REFERENCES users(id),
    updated_at TEXT NOT NULL
);

CREATE TABLE client_logs (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT,
    session_id TEXT,
    level TEXT NOT NULL DEFAULT 'error',
    message TEXT NOT NULL,
    stack_trace TEXT,
    user_agent TEXT,
    url TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_client_logs_created ON client_logs(created_at);

CREATE INDEX idx_client_logs_level ON client_logs(level);

CREATE TABLE conversion_jobs (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    source_file_id TEXT NOT NULL REFERENCES files(id),
    target_format TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    output_path TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL,
    completed_at TEXT
);

CREATE INDEX idx_conversion_jobs_user ON conversion_jobs(user_id);

CREATE INDEX idx_conversion_jobs_status ON conversion_jobs(status);

CREATE TABLE password_reset_tokens (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    token TEXT NOT NULL UNIQUE,
    expires_at TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_password_reset_tokens_token ON password_reset_tokens(token);

CREATE TABLE notification_preferences (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    event_type TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    UNIQUE(user_id, event_type)
);

CREATE INDEX idx_notification_prefs_user ON notification_preferences(user_id);

CREATE TABLE file_versions (
    id TEXT PRIMARY KEY NOT NULL,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    version_number INTEGER NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL,
    created_by TEXT NOT NULL REFERENCES users(id),
    created_at TEXT NOT NULL
);

CREATE INDEX idx_file_versions_file ON file_versions(file_id);

CREATE TABLE operation_log (
    id TEXT PRIMARY KEY NOT NULL,
    document_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    op_type TEXT NOT NULL,
    op_data TEXT NOT NULL,
    version INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_operation_log_doc_version ON operation_log(document_id, version);

CREATE TABLE api_keys (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    name TEXT NOT NULL,
    key_hash TEXT NOT NULL,
    key_prefix TEXT NOT NULL,
    permissions TEXT NOT NULL DEFAULT '*',
    last_used_at TEXT,
    expires_at TEXT,
    is_active INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_api_keys_user ON api_keys(user_id);

CREATE INDEX idx_api_keys_hash ON api_keys(key_hash);

CREATE TABLE login_attempts (
    id TEXT PRIMARY KEY NOT NULL,
    ip_address TEXT NOT NULL,
    email TEXT NOT NULL,
    success INTEGER NOT NULL DEFAULT 0,
    attempted_at TEXT NOT NULL
);

CREATE INDEX idx_login_attempts_ip ON login_attempts(ip_address, attempted_at);

CREATE INDEX idx_login_attempts_email ON login_attempts(email, attempted_at);

CREATE TABLE file_properties (
    id TEXT PRIMARY KEY NOT NULL,
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    prop_key TEXT NOT NULL,
    prop_value TEXT NOT NULL,
    UNIQUE(file_id, prop_key)
);

CREATE INDEX idx_file_properties_file ON file_properties(file_id);

CREATE TABLE file_read_status (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    file_id TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    read_at TEXT NOT NULL,
    UNIQUE(user_id, file_id)
);

CREATE INDEX idx_file_read_status_user ON file_read_status(user_id);

CREATE TABLE document_signatures (
    id TEXT PRIMARY KEY NOT NULL,
    document_id TEXT NOT NULL REFERENCES documents(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    signature_data TEXT NOT NULL,
    signed_hash TEXT NOT NULL,
    signed_at TEXT NOT NULL,
    is_valid INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX idx_doc_signatures_doc ON document_signatures(document_id);

CREATE TABLE tenants (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    domain TEXT UNIQUE,
    owner_id TEXT REFERENCES users(id),
    plan TEXT NOT NULL DEFAULT 'free',
    max_users INTEGER NOT NULL DEFAULT 10,
    max_storage_bytes INTEGER NOT NULL DEFAULT 5368709120,
    is_active INTEGER NOT NULL DEFAULT 1,
    settings TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_tenants_domain ON tenants(domain);

CREATE UNIQUE INDEX idx_file_locks_exclusive ON file_locks(file_id);

CREATE TABLE upload_chunks (
    session_id TEXT NOT NULL,
    chunk_index INTEGER NOT NULL CHECK(chunk_index > 0),
    path TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size >= 0),
    digest TEXT NOT NULL,
    PRIMARY KEY(session_id, chunk_index)
);

CREATE TABLE upload_results (
    session_id TEXT PRIMARY KEY NOT NULL,
    file_id TEXT NOT NULL
);

CREATE TABLE storage_gc (
    path TEXT PRIMARY KEY NOT NULL,
    created_at TEXT NOT NULL
, claim_token TEXT, claim_until INTEGER NOT NULL DEFAULT 0);

CREATE TABLE operation_receipts (
    id TEXT PRIMARY KEY NOT NULL,
    document_id TEXT NOT NULL,
    client_id TEXT NOT NULL,
    counter INTEGER NOT NULL CHECK(counter >= 0),
    user_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    version INTEGER NOT NULL
);

CREATE INDEX idx_operation_receipts_document ON operation_receipts(document_id, version);

CREATE TABLE operation_clients (
    document_id TEXT NOT NULL,
    client_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    max_counter INTEGER NOT NULL CHECK(max_counter >= 0),
    PRIMARY KEY(document_id, client_id)
);

CREATE TABLE retained_blobs (
    owner_id TEXT NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size >= 0),
    PRIMARY KEY(owner_id, path)
);

CREATE TABLE blob_inventory (
    path TEXT PRIMARY KEY NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('observed','writing','ready','deleting','deleted')),
    first_seen INTEGER NOT NULL,
    lease_until INTEGER NOT NULL DEFAULT 0,
    token TEXT
);

CREATE INDEX idx_blob_inventory_lease ON blob_inventory(state,lease_until);

CREATE INDEX idx_versions_retention ON versions(document_id,version_number DESC,created_at DESC,id DESC);

CREATE INDEX idx_file_versions_retention ON file_versions(file_id,version_number DESC,created_at DESC,id DESC);

CREATE TRIGGER fence_files_path_insert
BEFORE INSERT ON files
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_files_path_update
BEFORE UPDATE OF path ON files
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_files_thumbnail_path_insert
BEFORE INSERT ON files
WHEN NEW.thumbnail_path IS NOT NULL AND NEW.thumbnail_path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.thumbnail_path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_files_thumbnail_path_update
BEFORE UPDATE OF thumbnail_path ON files
WHEN NEW.thumbnail_path IS NOT NULL AND NEW.thumbnail_path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.thumbnail_path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_file_versions_path_insert
BEFORE INSERT ON file_versions
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_file_versions_path_update
BEFORE UPDATE OF path ON file_versions
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_upload_chunks_path_insert
BEFORE INSERT ON upload_chunks
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_upload_chunks_path_update
BEFORE UPDATE OF path ON upload_chunks
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_conversion_jobs_output_path_insert
BEFORE INSERT ON conversion_jobs
WHEN NEW.output_path IS NOT NULL AND NEW.output_path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.output_path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_conversion_jobs_output_path_update
BEFORE UPDATE OF output_path ON conversion_jobs
WHEN NEW.output_path IS NOT NULL AND NEW.output_path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.output_path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_retained_blobs_path_insert
BEFORE INSERT ON retained_blobs
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE TRIGGER fence_retained_blobs_path_update
BEFORE UPDATE OF path ON retained_blobs
WHEN NEW.path IS NOT NULL AND NEW.path != '' AND EXISTS (
    SELECT 1 FROM blob_inventory WHERE path=NEW.path AND state IN ('writing','deleting','deleted')
)
BEGIN
    SELECT RAISE(ABORT, 'blob is not attachable, retry with a new object key');
END;

CREATE INDEX idx_files_blob_path ON files(path);

CREATE INDEX idx_files_thumbnail_path ON files(thumbnail_path);

CREATE INDEX idx_file_versions_blob_path ON file_versions(path);

CREATE INDEX idx_upload_chunks_blob_path ON upload_chunks(path);

CREATE INDEX idx_conversion_output_path ON conversion_jobs(output_path);

CREATE INDEX idx_retained_blob_path ON retained_blobs(path);

CREATE INDEX idx_storage_gc_ready ON storage_gc(claim_until,created_at,path);

CREATE INDEX idx_storage_gc_order ON storage_gc(created_at,path);

CREATE TRIGGER file_versions_one_new_original
BEFORE INSERT ON file_versions
WHEN NEW.version_number=0 AND EXISTS(SELECT 1 FROM file_versions WHERE file_id=NEW.file_id AND version_number=0)
BEGIN
    SELECT RAISE(ABORT, 'original version already exists');
END;

CREATE TRIGGER file_versions_one_updated_original
BEFORE UPDATE OF file_id,version_number ON file_versions
WHEN NEW.version_number=0 AND EXISTS(SELECT 1 FROM file_versions WHERE file_id=NEW.file_id AND version_number=0 AND id!=NEW.id)
BEGIN
    SELECT RAISE(ABORT, 'original version already exists');
END;

CREATE INDEX idx_upload_reservations ON upload_sessions(user_id,status,expires_at);

CREATE INDEX idx_upload_expiration ON upload_sessions(status,expires_at,id);

CREATE TRIGGER retire_files_path_update
AFTER UPDATE OF path ON files
WHEN OLD.path IS NOT NULL AND OLD.path != '' AND OLD.is_folder=0 AND OLD.path IS NOT NEW.path
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_files_path_delete
AFTER DELETE ON files
WHEN OLD.path IS NOT NULL AND OLD.path != '' AND OLD.is_folder=0
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_files_thumbnail_path_update
AFTER UPDATE OF thumbnail_path ON files
WHEN OLD.thumbnail_path IS NOT NULL AND OLD.thumbnail_path != '' AND OLD.thumbnail_path IS NOT NEW.thumbnail_path
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.thumbnail_path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_files_thumbnail_path_delete
AFTER DELETE ON files
WHEN OLD.thumbnail_path IS NOT NULL AND OLD.thumbnail_path != ''
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.thumbnail_path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_file_versions_path_update
AFTER UPDATE OF path ON file_versions
WHEN OLD.path IS NOT NULL AND OLD.path != '' AND OLD.path IS NOT NEW.path
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_file_versions_path_delete
AFTER DELETE ON file_versions
WHEN OLD.path IS NOT NULL AND OLD.path != ''
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_upload_chunks_path_update
AFTER UPDATE OF path ON upload_chunks
WHEN OLD.path IS NOT NULL AND OLD.path != '' AND OLD.path IS NOT NEW.path
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_upload_chunks_path_delete
AFTER DELETE ON upload_chunks
WHEN OLD.path IS NOT NULL AND OLD.path != ''
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_conversion_jobs_output_path_update
AFTER UPDATE OF output_path ON conversion_jobs
WHEN OLD.output_path IS NOT NULL AND OLD.output_path != '' AND OLD.output_path IS NOT NEW.output_path
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.output_path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_conversion_jobs_output_path_delete
AFTER DELETE ON conversion_jobs
WHEN OLD.output_path IS NOT NULL AND OLD.output_path != ''
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.output_path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_retained_blobs_path_update
AFTER UPDATE OF path ON retained_blobs
WHEN OLD.path IS NOT NULL AND OLD.path != '' AND OLD.path IS NOT NEW.path
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE TRIGGER retire_retained_blobs_path_delete
AFTER DELETE ON retained_blobs
WHEN OLD.path IS NOT NULL AND OLD.path != ''
BEGIN
    INSERT OR IGNORE INTO storage_gc(path,created_at) VALUES (OLD.path,strftime('%Y-%m-%dT%H:%M:%fZ','now'));
END;

CREATE INDEX idx_operation_log_retention
ON operation_log(document_id, version DESC, id DESC);

CREATE TABLE trash_batch_members (
    file_id TEXT PRIMARY KEY NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    batch_id TEXT NOT NULL
);

CREATE INDEX idx_trash_batch_members_batch
    ON trash_batch_members(batch_id);

CREATE VIEW active_direct_file_grants AS
SELECT s.file_id, recipient.id AS user_id, s.permission
FROM shares AS s
JOIN files AS f ON f.id = s.file_id AND f.is_trashed = 0
JOIN users AS owner ON owner.id = f.owner_id
JOIN users AS grantor ON grantor.id = s.shared_by AND grantor.tenant_id IS owner.tenant_id
LEFT JOIN groups AS g ON g.id = s.shared_with_group
LEFT JOIN users AS group_owner ON group_owner.id = g.created_by
JOIN users AS recipient ON recipient.tenant_id IS owner.tenant_id AND (
    (s.shared_with_group IS NULL AND recipient.id = s.shared_with) OR
    (s.shared_with IS NULL AND g.id IS NOT NULL AND group_owner.tenant_id IS owner.tenant_id AND (
        recipient.id = g.created_by OR EXISTS (
            SELECT 1 FROM group_members AS gm WHERE gm.group_id = g.id AND gm.user_id = recipient.id
        )
    ))
)
WHERE s.public_token IS NULL AND s.password_hash IS NULL
  AND s.permission IN ('read', 'write', 'admin')
  AND (s.expires_at IS NULL OR julianday(s.expires_at) > julianday('now'))
  AND grantor.role <> 'disabled' AND recipient.role <> 'disabled'
  AND (owner.tenant_id IS NULL OR EXISTS (
      SELECT 1 FROM tenants WHERE id = owner.tenant_id AND is_active = 1
  ))
  AND (
      (f.room_id IS NULL AND f.owner_id = s.shared_by) OR EXISTS (
          SELECT 1 FROM room_members AS rm
          JOIN rooms AS r ON r.id = rm.room_id
          JOIN users AS room_owner ON room_owner.id = r.owner_id
          WHERE rm.room_id = f.room_id AND rm.user_id = s.shared_by
            AND room_owner.tenant_id IS owner.tenant_id
            AND (rm.role IN ('owner', 'admin') OR (rm.role = 'editor' AND s.permission <> 'admin'))
      )
  );

CREATE TABLE document_search_text (
    id INTEGER PRIMARY KEY,
    document_id TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    body TEXT NOT NULL
);

CREATE VIRTUAL TABLE document_search_fts USING fts5(
    name, body, content='document_search_text', content_rowid='id', tokenize='trigram'
);

CREATE VIEW document_search_source AS
SELECT d.id AS document_id, f.name,
    COALESCE((
        SELECT group_concat(fragment, char(10) ORDER BY first_node) FROM (
            SELECT min(j.id) AS first_node,
                group_concat(CASE j.type WHEN 'true' THEN 'true' WHEN 'false' THEN 'false'
                             ELSE CAST(j.atom AS TEXT) END, '' ORDER BY j.id) AS fragment
            FROM json_tree(CASE WHEN json_valid(d.content) THEN d.content ELSE 'null' END) j
            WHERE j.atom IS NOT NULL AND (
                j.fullkey IN ('$', '$.text', '$.body', '$.title')
                OR (d.doc_type = 'writer' AND (j.fullkey LIKE '$.body[%' OR j.fullkey LIKE '$.blocks[%')
                    AND j.key IN ('text', 'code', 'alt_text'))
                OR (d.doc_type = 'writer' AND j.key = 'text'
                    AND (j.path LIKE '$.professional.%header%.runs[%'
                      OR j.path LIKE '$.professional.%footer%.runs[%'))
                OR (d.doc_type IN ('slides', 'presentation') AND j.fullkey LIKE '$.slides[%'
                    AND j.key IN ('text', 'notes', 'alt_text', 'title'))
                OR (d.doc_type = 'whiteboard' AND j.fullkey LIKE '$.layers[%'
                    AND j.key = 'text')
                OR (d.doc_type = 'calc' AND j.fullkey LIKE '$.sheets[%'
                    AND (j.fullkey LIKE '%.cells%.value.value' OR j.key = 'name'))
            )
            GROUP BY CASE
                -- Adjacent formatting runs paint a single continuous word.
                WHEN j.key = 'text' AND (j.path LIKE '%.runs[%' OR j.path LIKE '%.content[%'
                                           OR j.path LIKE '%.text[%')
                THEN rtrim(rtrim(j.path, '0123456789]'), '[')
                ELSE j.fullkey END
        )
    ), '') AS body
FROM documents d JOIN files f ON f.id = d.file_id;

CREATE TRIGGER search_index_insert AFTER INSERT ON document_search_text BEGIN
    INSERT INTO document_search_fts(rowid, name, body) VALUES (NEW.id, NEW.name, NEW.body);
END;

CREATE TRIGGER search_index_update AFTER UPDATE ON document_search_text BEGIN
    INSERT INTO document_search_fts(document_search_fts, rowid, name, body)
        VALUES ('delete', OLD.id, OLD.name, OLD.body);
    INSERT INTO document_search_fts(rowid, name, body) VALUES (NEW.id, NEW.name, NEW.body);
END;

CREATE TRIGGER search_index_delete AFTER DELETE ON document_search_text BEGIN
    INSERT INTO document_search_fts(document_search_fts, rowid, name, body)
        VALUES ('delete', OLD.id, OLD.name, OLD.body);
END;

CREATE TRIGGER search_document_insert AFTER INSERT ON documents BEGIN
    INSERT INTO document_search_text(document_id, name, body)
        SELECT document_id, name, body FROM document_search_source WHERE document_id = NEW.id;
END;

CREATE TRIGGER search_document_update AFTER UPDATE OF content, doc_type, file_id ON documents BEGIN
    UPDATE document_search_text SET (name, body) =
        (SELECT name, body FROM document_search_source WHERE document_id = NEW.id)
        WHERE document_id = NEW.id;
END;

CREATE TRIGGER search_document_delete AFTER DELETE ON documents BEGIN
    DELETE FROM document_search_text WHERE document_id = OLD.id;
END;

CREATE TRIGGER search_file_rename AFTER UPDATE OF name ON files WHEN OLD.name <> NEW.name BEGIN
    UPDATE document_search_text SET name = NEW.name WHERE document_id IN
        (SELECT id FROM documents WHERE file_id = NEW.id);
END;
