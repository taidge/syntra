//! Shared access-control helpers for file/folder/room authorization.
//!
//! Role hierarchy: admin > editor > viewer.

use diesel::prelude::*;
use horme::OptionalExtension;
use horme::RunQueryDsl;

use syntra_core::error::AppError;
use syntra_core::models::File;
use syntra_core::schema::files::dsl as f;
use syntra_core::schema::room_members::dsl as rm;

/// Check if user has at least `required_role` access to a room.
pub async fn check_room_access(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    user_id: &str,
    room_id: &str,
    required_role: &str,
) -> Result<(), AppError> {
    use syntra_core::schema::rooms::dsl as rooms;
    let owner = rooms::rooms
        .find(room_id)
        .select(rooms::owner_id)
        .first::<String>(conn)
        .await
        .optional()?
        .ok_or_else(|| AppError::NotFound("Room not found".into()))?;
    crate::services::tenancy::ensure_same_tenant_async(conn, user_id, &owner).await?;
    let member = rm::room_members
        .filter(rm::room_id.eq(room_id))
        .filter(rm::user_id.eq(user_id))
        .select(rm::role)
        .first::<String>(conn)
        .await
        .optional()
        .map_err(|e| AppError::Database(e.to_string()))?;

    match member {
        Some(role) => {
            let allowed = match required_role {
                "viewer" => true,
                "editor" => role == "owner" || role == "editor" || role == "admin",
                "admin" => role == "owner" || role == "admin",
                _ => false,
            };
            if allowed {
                Ok(())
            } else {
                Err(AppError::Forbidden("Insufficient room permissions".into()))
            }
        }
        None => Err(AppError::Forbidden("Not a member of this room".into())),
    }
}

/// Native owner/room rights are required when delegating access or operating
/// on the surrounding namespace. An individual file grant cannot confer them.
pub(crate) async fn authorize_namespace(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    row: &File,
    user_id: &str,
    required_role: &str,
) -> Result<(), AppError> {
    if row.owner_id == user_id {
        // Owner access still checks tenant activity. Both operands previously
        // queried the same user separately, taking two short leases.
        crate::services::tenancy::user_tenant_async(conn, user_id).await?;
    } else {
        crate::services::tenancy::ensure_same_tenant_async(conn, user_id, &row.owner_id).await?;
    }
    if let Some(room_id) = row.room_id.as_deref() {
        check_room_access(conn, user_id, room_id, required_role).await
    } else if row.owner_id == user_id {
        Ok(())
    } else {
        Err(AppError::NotFound("File not found".into()))
    }
}

pub async fn authorize_file_access(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    row: &File,
    user_id: &str,
    required_role: &str,
) -> Result<(), AppError> {
    file_access_is_native(conn, row, user_id, required_role)
        .await
        .map(|_| ())
}

/// A successful native grant also permits namespace-level operations under
/// the existing room or owner role. A directed grant is limited to this file.
pub(crate) async fn file_access_is_native(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    row: &File,
    user_id: &str,
    required_role: &str,
) -> Result<bool, AppError> {
    let denied = match authorize_namespace(conn, row, user_id, required_role).await {
        Err(error @ (AppError::Forbidden(_) | AppError::NotFound(_))) if !row.is_trashed => error,
        result => return result.map(|()| true),
    };
    let allowed = crate::services::persistence::direct_grant_query(&row.id, user_id)
        .get_result::<crate::services::persistence::DirectGrant>(conn)
        .await?;
    allowed.require(required_role, denied).map(|()| false)
}

/// Load a file by id and authorize the user for `required_role`.
pub async fn load_accessible_file(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    file_id: &str,
    user_id: &str,
    required_role: &str,
) -> Result<Option<File>, AppError> {
    let row = f::files
        .filter(f::id.eq(file_id))
        .first::<File>(conn)
        .await
        .optional()
        .map_err(|e| AppError::Database(e.to_string()))?;

    match row {
        Some(row) => {
            authorize_file_access(conn, &row, user_id, required_role).await?;
            Ok(Some(row))
        }
        None => Ok(None),
    }
}

/// Load a folder by id (trashed or not) and authorize the user for
/// `required_role`. Returns a validation error if the id refers to a
/// non-folder file.
pub async fn load_accessible_folder(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    folder_id: &str,
    user_id: &str,
    required_role: &str,
) -> Result<Option<File>, AppError> {
    match load_accessible_file(conn, folder_id, user_id, required_role).await? {
        Some(row) if !row.is_folder => Err(AppError::Validation("Target is not a folder".into())),
        other => Ok(other),
    }
}

/// Resolve a `documents.id` to its backing [`File`] and authorize the user for
/// `required_role`. Returns `Ok(None)` if the document does not exist.
///
/// Used by document-scoped sub-resources (comments, presence, signatures) so
/// that access mirrors the underlying file's room/owner permissions instead of
/// being open to any authenticated user.
pub async fn load_accessible_document(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    document_id: &str,
    user_id: &str,
    required_role: &str,
) -> Result<Option<File>, AppError> {
    use syntra_core::schema::documents::dsl as d;

    let row = d::documents
        .inner_join(f::files.on(d::file_id.eq(f::id)))
        .filter(d::id.eq(document_id))
        .select(File::as_select())
        .first::<File>(conn)
        .await
        .optional()
        .map_err(|e| AppError::Database(e.to_string()))?;

    match row {
        Some(row) => {
            authorize_file_access(conn, &row, user_id, required_role).await?;
            Ok(Some(row))
        }
        None => Ok(None),
    }
}

/// Creating a child requires rights in the destination namespace. A direct
/// grant on a private folder lets its recipient access that folder's metadata.
pub async fn load_accessible_target_folder(
    conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
    folder_id: &str,
    user_id: &str,
    required_role: &str,
) -> Result<Option<File>, AppError> {
    let row = f::files
        .find(folder_id)
        .first::<File>(conn)
        .await
        .optional()?;
    let Some(row) = row else {
        return Ok(None);
    };
    authorize_namespace(conn, &row, user_id, required_role).await?;
    if !row.is_folder {
        return Err(AppError::Validation("Target is not a folder".into()));
    }
    Ok((!row.is_trashed).then_some(row))
}
