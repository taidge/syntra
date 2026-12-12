use chrono::Utc;
use diesel::prelude::*;
use horme::OptionalExtension;
use horme::RunQueryDsl;
use salvo::prelude::*;
use uuid::Uuid;

use syntra_core::dto::{
    ApiResponse, CreateDocumentRequest, CreateTemplateRequest, TemplateResponse,
    UpdateTemplateRequest,
};
use syntra_core::error::AppError;
use syntra_core::models::{DocumentType, NewTemplate, Template};
use syntra_core::schema::templates::dsl as tmpl;

use crate::middleware::auth::get_user_id;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

#[derive(serde::Serialize)]
struct TemplateSummary {
    id: Uuid,
    name: String,
    description: Option<String>,
    document_type: DocumentType,
}

// Borrow the model slice so the original wire size of everything outside the
// model (including unknown fields and escapes) stays within the metadata budget.
#[derive(serde::Deserialize)]
struct TemplateEnvelope<'a, T> {
    #[serde(borrow)]
    content: Option<&'a serde_json::value::RawValue>,
    #[serde(flatten)]
    metadata: T,
}

fn read_template<T: serde::de::DeserializeOwned>(
    payload: &[u8],
) -> Result<(T, Option<serde_json::Value>, Option<String>), AppError> {
    let envelope: TemplateEnvelope<'_, T> = super::model_request::parse(payload)?;
    let content_bytes = envelope.content.map_or(0, |value| value.get().len());
    if payload.len() - content_bytes > super::model_request::ENVELOPE_BYTES {
        return Err(AppError::QuotaExceeded(
            "Template metadata exceeds 64 KiB".into(),
        ));
    }
    let content = envelope
        .content
        .map(|value| super::model_request::parse(value.get().as_bytes()))
        .transpose()?;
    let serialized = content
        .as_ref()
        .map(crate::services::persistence::serialize_document)
        .transpose()?;
    Ok((envelope.metadata, content, serialized))
}

fn render_error(res: &mut Response, error: AppError) {
    crate::middleware::request_observability::record_database_response("templates", &error);
    res.status_code(
        StatusCode::from_u16(error.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
    );
    res.render(Json(ApiResponse::<()>::err(error.to_response())));
}

fn template_to_response(row: Template) -> Result<TemplateResponse, AppError> {
    let document_type = DocumentType::from_stored(&row.doc_type)?;
    let content: Option<serde_json::Value> = row
        .content
        .as_deref()
        .and_then(|v| serde_json::from_str(v).ok());

    Ok(TemplateResponse {
        id: row.id.parse().unwrap_or_default(),
        name: row.name,
        description: row.description,
        document_type,
        content,
        thumbnail_url: row.thumbnail_url,
        is_global: row.is_global,
        created_by: row.created_by.parse().unwrap_or_default(),
        created_at: row.created_at.parse().unwrap_or_else(|_| Utc::now()),
        updated_at: row.updated_at.parse().unwrap_or_else(|_| Utc::now()),
    })
}

// ---------------------------------------------------------------------------
// POST /templates
// ---------------------------------------------------------------------------

#[handler]
pub async fn create_template(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let Some(credential) = crate::middleware::auth::get_credential(depot) else {
        render_error(res, AppError::Auth("Not authenticated".into()));
        return;
    };
    let ((body, content, content_str), capacity) =
        match super::model_request::read(req, res, &state, read_template::<CreateTemplateRequest>)
            .await
        {
            Ok(parsed) => parsed,
            Err(error) => {
                render_error(res, error);
                return;
            }
        };
    let template_id = Uuid::new_v4();
    let now = Utc::now();
    let is_global = body.is_global.unwrap_or(false);

    let new_template = NewTemplate {
        id: template_id.to_string(),
        name: body.name.clone(),
        description: body.description.clone(),
        doc_type: body.document_type.as_str().to_string(),
        content: content_str,
        thumbnail_url: None,
        is_global,
        created_by: uid.clone(),
        created_at: now.to_rfc3339(),
        updated_at: now.to_rfc3339(),
    };

    let commit_capacity = capacity.clone();
    let inserted = state
        .db
        .run(move |conn| {
            let _capacity = commit_capacity;
            conn.immediate_transaction::<_, AppError, _>(|conn| {
                crate::middleware::auth::validate_credential_in_transaction(
                    conn,
                    &credential,
                    &salvo::http::Method::POST,
                    "/api/v1/templates",
                )?;
                diesel::RunQueryDsl::execute(
                    diesel::insert_into(tmpl::templates).values(&new_template),
                    conn,
                )?;
                Ok(())
            })
        })
        .await;
    if let Err(error) = inserted {
        render_error(res, error);
        return;
    }

    let resp = TemplateResponse {
        id: template_id,
        name: body.name,
        description: body.description,
        document_type: body.document_type,
        content,
        thumbnail_url: None,
        is_global,
        created_by: uid.parse().unwrap_or_default(),
        created_at: now,
        updated_at: now,
    };

    res.status_code(StatusCode::CREATED);
    res.render(Json(ApiResponse::ok(resp)));
}

// ---------------------------------------------------------------------------
// GET /templates
// ---------------------------------------------------------------------------

#[handler]
pub async fn list_templates(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    // Return user's own templates plus global templates.
    let visible = tmpl::templates
        .filter(tmpl::created_by.eq(&uid).or(tmpl::is_global.eq(true)))
        .order(tmpl::created_at.desc());
    let result = if req.query::<String>("view").as_deref() == Some("summary") {
        visible
            .select((tmpl::id, tmpl::name, tmpl::description, tmpl::doc_type))
            .load::<(String, String, Option<String>, String)>(&mut conn)
            .await
            .map_err(AppError::from)
            .and_then(|rows| {
                let summaries = rows
                    .into_iter()
                    .map(|(id, name, description, kind)| {
                        Ok(TemplateSummary {
                            id: id.parse().unwrap_or_default(),
                            name,
                            description,
                            document_type: DocumentType::from_stored(&kind)?,
                        })
                    })
                    .collect::<Result<Vec<_>, AppError>>()?;
                res.render(Json(ApiResponse::ok(summaries)));
                Ok(())
            })
    } else {
        visible
            .load::<Template>(&mut conn)
            .await
            .map_err(AppError::from)
            .and_then(|rows| {
                let templates = rows
                    .into_iter()
                    .map(template_to_response)
                    .collect::<Result<Vec<_>, _>>()?;
                res.render(Json(ApiResponse::ok(templates)));
                Ok(())
            })
    };
    if let Err(error) = result {
        render_error(res, error);
    }
}

// ---------------------------------------------------------------------------
// GET /templates/:id
// ---------------------------------------------------------------------------

#[handler]
pub async fn get_template(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let template_id_param: String = req.param("id").unwrap_or_default();

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    // Allow access to own templates or global templates.
    match tmpl::templates
        .filter(tmpl::id.eq(&template_id_param))
        .filter(tmpl::created_by.eq(&uid).or(tmpl::is_global.eq(true)))
        .first::<Template>(&mut conn)
        .await
        .optional()
    {
        Ok(Some(row)) => match template_to_response(row) {
            Ok(template) => {
                res.status_code(StatusCode::OK);
                res.render(Json(ApiResponse::ok(template)));
            }
            Err(error) => render_error(res, error),
        },
        Ok(None) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Template not found".into()).to_response(),
            )));
        }
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
        }
    }
}

// ---------------------------------------------------------------------------
// PUT /templates/:id
// ---------------------------------------------------------------------------

#[handler]
pub async fn update_template(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let template_id_param: String = req.param("id").unwrap_or_default();

    let Some(credential) = crate::middleware::auth::get_credential(depot) else {
        render_error(res, AppError::Auth("Not authenticated".into()));
        return;
    };
    // Reject a missing or inaccessible target before reading a large model.
    let mut db = state.db.clone();
    let owned = tmpl::templates
        .filter(tmpl::id.eq(&template_id_param))
        .filter(tmpl::created_by.eq(&uid));
    match owned
        .select(tmpl::id)
        .first::<String>(&mut db)
        .await
        .optional()
    {
        Ok(Some(_)) => {}
        Ok(None) => {
            render_error(res, AppError::NotFound("Template not found".into()));
            return;
        }
        Err(error) => {
            render_error(res, AppError::Database(error.to_string()));
            return;
        }
    }
    let ((body, _, content), capacity) =
        match super::model_request::read(req, res, &state, read_template::<UpdateTemplateRequest>)
            .await
        {
            Ok(parsed) => parsed,
            Err(error) => {
                render_error(res, error);
                return;
            }
        };

    let commit_capacity = capacity.clone();
    let result = state
        .db
        .run(move |conn| {
            let _capacity = commit_capacity;
            conn.immediate_transaction::<_, AppError, _>(|conn| {
                crate::middleware::auth::validate_credential_in_transaction(
                    conn,
                    &credential,
                    &salvo::http::Method::PUT,
                    &format!("/api/v1/templates/{template_id_param}"),
                )?;
                let owned = tmpl::templates
                    .filter(tmpl::id.eq(&template_id_param))
                    .filter(tmpl::created_by.eq(&uid));
                let count = diesel::RunQueryDsl::execute(
                    diesel::update(owned).set((
                        body.name.as_ref().map(|name| tmpl::name.eq(name)),
                        body.description
                            .as_ref()
                            .map(|description| tmpl::description.eq(description)),
                        content.as_ref().map(|content| tmpl::content.eq(content)),
                        tmpl::updated_at.eq(Utc::now().to_rfc3339()),
                    )),
                    conn,
                )?;
                if count == 0 {
                    return Err(AppError::NotFound("Template not found".into()));
                }
                template_to_response(diesel::RunQueryDsl::first::<Template>(owned, conn)?)
            })
        })
        .await;
    match result {
        Ok(row) => {
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(row)));
        }
        Err(error) => render_error(res, error),
    }
}

// ---------------------------------------------------------------------------
// DELETE /templates/:id
// ---------------------------------------------------------------------------

#[handler]
pub async fn delete_template(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let template_id_param: String = req.param("id").unwrap_or_default();

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    // Only the owner can delete the template.
    match diesel::delete(
        tmpl::templates
            .filter(tmpl::id.eq(&template_id_param))
            .filter(tmpl::created_by.eq(&uid)),
    )
    .execute(&mut conn)
    .await
    {
        Ok(0) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Template not found".into()).to_response(),
            )));
        }
        Ok(_) => {
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(
                serde_json::json!({ "message": "Template deleted" }),
            )));
        }
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
        }
    }
}

// ---------------------------------------------------------------------------
// POST /templates/:id/create-document
// ---------------------------------------------------------------------------

#[handler]
pub async fn create_document_from_template(
    req: &mut Request,
    depot: &mut Depot,
    res: &mut Response,
) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let template_id_param: String = req.param("id").unwrap_or_default();

    #[derive(Default, serde::Deserialize)]
    struct CreateFromTemplateRequest {
        name: Option<String>,
        parent_id: Option<Uuid>,
    }

    let body: CreateFromTemplateRequest = match req.payload().await {
        Ok(bytes) if bytes.is_empty() => CreateFromTemplateRequest::default(),
        Ok(bytes) => match serde_json::from_slice(bytes) {
            Ok(body) => body,
            Err(error) => {
                res.status_code(StatusCode::BAD_REQUEST);
                res.render(Json(ApiResponse::<()>::err(
                    AppError::Validation(error.to_string()).to_response(),
                )));
                return;
            }
        },
        Err(error) => {
            res.status_code(StatusCode::BAD_REQUEST);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Validation(error.to_string()).to_response(),
            )));
            return;
        }
    };

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    // Fetch the template (own or global).
    let template = match tmpl::templates
        .filter(tmpl::id.eq(&template_id_param))
        .filter(tmpl::created_by.eq(&uid).or(tmpl::is_global.eq(true)))
        .first::<Template>(&mut conn)
        .await
        .optional()
    {
        Ok(Some(t)) => t,
        Ok(None) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Template not found".into()).to_response(),
            )));
            return;
        }
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    drop(conn);

    let document_type = match DocumentType::from_stored(&template.doc_type) {
        Ok(kind) => kind,
        Err(error) => {
            render_error(res, error);
            return;
        }
    };
    let content = match template
        .content
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
    {
        Ok(content) => content,
        Err(_) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Internal("Invalid stored template content".into()).to_response(),
            )));
            return;
        }
    };
    super::documents::create_with_content(
        depot,
        res,
        CreateDocumentRequest {
            name: body
                .name
                .unwrap_or_else(|| format!("{} (copy)", template.name)),
            document_type,
            parent_id: body.parent_id,
            room_id: None,
        },
        content,
        req.uri().path().to_owned(),
    )
    .await;
}
