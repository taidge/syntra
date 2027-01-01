use crate::database::RunQueryDsl;
use crate::state::DbPool;
use crate::{database::models::File, error::AppError};
use chrono::Utc;
use diesel::{
    QueryableByName, sql_query,
    sql_types::{BigInt, Nullable, Text},
};
use syntra_core::dto::FileResponse;

/// Used by both directory listings and document search. The outer table is
/// named files and parameter 1 is the authenticated actor.
pub(super) const VISIBLE_TO_ACTOR: &str = r"
 EXISTS (
   SELECT 1 FROM users actor JOIN users owner ON owner.id = files.owner_id
   WHERE actor.id = ?1 AND actor.tenant_id IS owner.tenant_id
     AND (actor.tenant_id IS NULL OR EXISTS (
       SELECT 1 FROM tenants WHERE id = actor.tenant_id AND is_active = 1))
     AND ((files.room_id IS NULL AND files.owner_id = actor.id) OR EXISTS (
       SELECT 1 FROM room_members m JOIN rooms r ON r.id = m.room_id
       JOIN users room_owner ON room_owner.id = r.owner_id
       WHERE m.room_id = files.room_id AND m.user_id = actor.id
         AND room_owner.tenant_id IS actor.tenant_id)
       OR EXISTS (SELECT 1 FROM active_direct_file_grants g
                  WHERE g.file_id = files.id AND g.user_id = actor.id))
 )";

pub(super) const SELECT_METADATA: &str = r"
 SELECT files.*, documents.id AS document_id,
        (SELECT COUNT(*) FROM shares WHERE shares.file_id = files.id
          AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))) AS share_count
 FROM files LEFT JOIN documents ON documents.file_id = files.id";

#[derive(QueryableByName)]
pub(super) struct ListedFile {
    #[diesel(embed)]
    file: File,
    #[diesel(sql_type = Nullable<Text>)]
    document_id: Option<String>,
    #[diesel(sql_type = BigInt)]
    share_count: i64,
}

impl ListedFile {
    pub(super) fn into_response(self) -> FileResponse {
        let row = self.file;
        FileResponse {
            id: row.id.parse().unwrap_or_default(),
            name: row.name,
            mime_type: row.mime_type,
            size: row.size,
            owner_id: row.owner_id.parse().unwrap_or_default(),
            parent_id: row.parent_id.as_deref().and_then(|s| s.parse().ok()),
            is_folder: row.is_folder,
            is_trashed: row.is_trashed,
            trashed_at: row.trashed_at.as_deref().and_then(|s| s.parse().ok()),
            created_at: row.created_at.parse().unwrap_or_else(|_| Utc::now()),
            updated_at: row.updated_at.parse().unwrap_or_else(|_| Utc::now()),
            shared_with_count: self.share_count.try_into().unwrap_or(u32::MAX),
            document_id: self.document_id.and_then(|id| id.parse().ok()),
        }
    }
}

pub(super) async fn page(
    db: &mut DbPool,
    actor: &str,
    parent: Option<&str>,
    filter: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<FileResponse>, AppError> {
    // A direct recipient can see a nested shared file without also seeing its
    // owner's private parent directory. Surface those grants in their root.
    let location = if parent.is_some() {
        "files.parent_id = ?2"
    } else {
        "files.id IN (
          SELECT own.id FROM files own WHERE own.owner_id = ?1 AND own.parent_id IS NULL
          UNION ALL
          SELECT g.file_id FROM active_direct_file_grants g JOIN files shared ON shared.id = g.file_id
           WHERE g.user_id = ?1 AND shared.owner_id <> ?1)"
    };
    let sql = format!(
        "{SELECT_METADATA} WHERE files.is_trashed = 0 AND {VISIBLE_TO_ACTOR}
                    AND {location} AND (?3 = '' OR instr(lower(files.name),lower(?3)) > 0)
                    ORDER BY files.sort_order, files.is_folder DESC, files.name, files.id
                    LIMIT ?4 OFFSET ?5"
    );
    let rows = sql_query(sql)
        .bind::<Text, _>(actor)
        .bind::<Nullable<Text>, _>(parent)
        .bind::<Text, _>(filter)
        .bind::<BigInt, _>(limit)
        .bind::<BigInt, _>(offset)
        .load::<ListedFile>(db)
        .await?;
    Ok(rows.into_iter().map(ListedFile::into_response).collect())
}

pub(super) async fn get(db: &mut DbPool, id: &str, actor: &str) -> Result<FileResponse, AppError> {
    let row = sql_query(format!(
        "{SELECT_METADATA} WHERE files.id = ?2 AND {VISIBLE_TO_ACTOR}"
    ))
    .bind::<Text, _>(actor)
    .bind::<Text, _>(id)
    .get_result::<ListedFile>(db)
    .await?;
    Ok(row.into_response())
}

pub(super) enum Collection<'a> {
    Children(&'a str),
    Room(&'a str),
    Favorites,
    Trash,
}

pub(super) async fn render_collection(
    db: &DbPool,
    actor: &str,
    collection: Collection<'_>,
    res: &mut salvo::Response,
) {
    use salvo::prelude::{Json, StatusCode};
    use syntra_core::dto::ApiResponse;
    let (association, filter, key) = match collection {
        Collection::Children(id) => (
            "",
            "files.parent_id = ?2 AND files.is_trashed = 0 ORDER BY files.is_folder DESC, files.name, files.id",
            Some(id),
        ),
        Collection::Room(id) => (
            "",
            "files.room_id = ?2 AND files.is_trashed = 0 ORDER BY files.is_folder DESC, files.name, files.id",
            Some(id),
        ),
        Collection::Favorites => (
            "JOIN favorites x ON x.file_id = files.id",
            "x.user_id = ?1 AND files.is_trashed = 0 ORDER BY x.created_at DESC, files.id",
            None,
        ),
        Collection::Trash => (
            "",
            "files.owner_id = ?1 AND files.is_trashed = 1 ORDER BY files.trashed_at DESC, files.id",
            None,
        ),
    };
    let sql = format!("{SELECT_METADATA} {association} WHERE {VISIBLE_TO_ACTOR} AND {filter}");
    let mut query = sql_query(sql)
        .bind::<Text, _>(actor)
        .into_boxed::<diesel::sqlite::Sqlite>();
    if let Some(key) = key {
        query = query.bind::<Text, _>(key);
    }
    match query.load::<ListedFile>(&mut db.clone()).await {
        Ok(rows) => {
            let files: Vec<_> = rows.into_iter().map(ListedFile::into_response).collect();
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(files)));
        }
        Err(error) => {
            let error = AppError::from(error);
            res.status_code(
                StatusCode::from_u16(error.status_code())
                    .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            );
            res.render(Json(ApiResponse::<()>::err(error.to_response())));
        }
    }
}
