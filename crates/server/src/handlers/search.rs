use crate::database::RunQueryDsl;
use chrono::Utc;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Nullable, Text};
use salvo::prelude::*;

use crate::database::models::DocumentType;
use crate::error::AppError;
use syntra_core::dto::{ApiResponse, SearchResponse, SearchResult};

use crate::middleware::auth::get_user_id;

// ---------------------------------------------------------------------------
// GET /search
// ---------------------------------------------------------------------------

#[handler]
pub async fn search(req: &mut Request, depot: &mut Depot, res: &mut Response) {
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

    let q: String = req.query("q").unwrap_or_default();
    let q = q.trim();
    let doc_type_filter = match req
        .query::<String>("document_type")
        .as_deref()
        .map(str::parse::<DocumentType>)
        .transpose()
    {
        Ok(kind) => kind.map(|kind| kind.as_str()),
        Err(_) => {
            res.status_code(StatusCode::BAD_REQUEST);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Validation("Unknown document_type filter".into()).to_response(),
            )));
            return;
        }
    };
    let page: u32 = req.query("page").unwrap_or(1);
    let per_page: u32 = req.query::<u32>("per_page").unwrap_or(20).clamp(1, 100);

    if q.is_empty() {
        res.status_code(StatusCode::BAD_REQUEST);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Validation("Query parameter 'q' is required".into()).to_response(),
        )));
        return;
    }
    if q.chars().count() > 500 {
        res.status_code(StatusCode::BAD_REQUEST);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Validation("Search query must not exceed 500 characters".into())
                .to_response(),
        )));
        return;
    }

    let page = page.max(1);
    let (predicate, needle) = if q.chars().count() >= 3 {
        // Quoting the entire expression preserves literal punctuation and FTS keywords.
        (
            "t.id IN (SELECT rowid FROM document_search_fts WHERE document_search_fts MATCH ?2)",
            format!("\"{}\"", q.replace('"', "\"\"")),
        )
    } else {
        (
            r"(t.name LIKE ?2 ESCAPE '\' OR t.body LIKE ?2 ESCAPE '\')",
            literal_like_pattern(q),
        )
    };
    let visible = super::file_listing::VISIBLE_TO_ACTOR;
    // Keep full bodies out of the hit set, the final sort and Diesel's result
    // vector. SQLite evaluates the body subquery only for page rows whose title misses.
    let sql = format!(
        "WITH hits AS MATERIALIZED (
        SELECT t.id AS text_id, documents.id, files.name, documents.doc_type, documents.updated_at
          FROM document_search_text t JOIN documents ON documents.id = t.document_id
          JOIN files ON files.id = documents.file_id
         WHERE {predicate} AND files.is_trashed = 0 AND {visible}
           AND (?3 IS NULL OR documents.doc_type = ?3)
    ), page AS (SELECT * FROM hits ORDER BY updated_at DESC, id LIMIT ?4 OFFSET ?5)
    SELECT totals.total, page.id, page.name, page.doc_type, page.updated_at,
           CASE WHEN page.id IS NULL THEN NULL
                WHEN syntra_search_excerpt(page.name, ?6) IS NOT NULL THEN page.name
                ELSE COALESCE((SELECT syntra_search_excerpt(body, ?6)
                                 FROM document_search_text WHERE id = page.text_id), page.name)
           END AS snippet
      FROM (SELECT COUNT(*) AS total FROM hits) totals LEFT JOIN page ON 1
      ORDER BY page.updated_at DESC, page.id"
    );
    let result = diesel::sql_query(sql)
        .bind::<Text, _>(&uid)
        .bind::<Text, _>(needle)
        .bind::<Nullable<Text>, _>(doc_type_filter)
        .bind::<BigInt, _>(i64::from(per_page))
        .bind::<BigInt, _>(i64::from(page - 1) * i64::from(per_page))
        .bind::<Text, _>(q)
        .load::<Hit>(&mut state.db.clone())
        .await;
    match result {
        Ok(rows) => {
            // The count row also exists when the requested page lies past the final hit.
            let total = rows.first().map_or(0, |row| row.total as u64);
            let results = match search_results(rows) {
                Ok(results) => results,
                Err(error) => {
                    res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
                    res.render(Json(ApiResponse::<()>::err(error.to_response())));
                    return;
                }
            };
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(SearchResponse {
                results,
                total,
                page,
                per_page,
            })));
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

#[derive(QueryableByName)]
struct Hit {
    #[diesel(sql_type=BigInt)]
    total: i64,
    #[diesel(sql_type=Nullable<Text>)]
    id: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    snippet: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    doc_type: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    updated_at: Option<String>,
}

fn search_results(rows: Vec<Hit>) -> Result<Vec<SearchResult>, AppError> {
    let mut results = Vec::with_capacity(rows.len());
    for row in rows {
        // LEFT JOIN emits an empty page sentinel carrying only the total.
        let Some(id) = row.id else { continue };
        let document_type =
            crate::database::document_type(row.doc_type.as_deref().unwrap_or_default())?;
        let (Some(name), Some(snippet)) = (row.name, row.snippet) else {
            continue;
        };
        results.push(SearchResult {
            id: id.parse().unwrap_or_default(),
            snippet,
            name,
            document_type,
            score: 1.0,
            updated_at: row
                .updated_at
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(Utc::now),
        });
    }
    Ok(results)
}

fn literal_like_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for character in query.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

#[cfg(test)]
mod tests {
    use super::{Hit, literal_like_pattern, search_results};

    #[test]
    fn only_the_empty_page_sentinel_can_omit_a_document_type() {
        let hit = |id, doc_type| Hit {
            id,
            doc_type,
            total: 1,
            name: Some("name".into()),
            snippet: Some("snippet".into()),
            updated_at: None,
        };
        assert!(search_results(vec![hit(None, None)]).unwrap().is_empty());
        for kind in [None, Some("pdf".into()), Some("future".into())] {
            let invalid = hit(Some("id".into()), kind);
            assert_eq!(
                search_results(vec![invalid]).unwrap_err().status_code(),
                500
            );
        }
    }

    #[test]
    fn like_wildcards_are_escaped_as_literal_text() {
        assert_eq!(
            literal_like_pattern(r"50%_off\today"),
            r"%50\%\_off\\today%"
        );
    }
}
