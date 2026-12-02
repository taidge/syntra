use crate::{
    components::{navbar::navbar_with_query, sidebar::Sidebar, ui::*},
    i18n::t,
    state::{self, AuthState},
};
use glory::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

pub(crate) fn location_param(key: &str) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let query = web_sys::window()?.location().search().ok()?;
        form_urlencoded::parse(query.trim_start_matches('?').as_bytes())
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = key;
        None
    }
}

pub(crate) fn location_page() -> u32 {
    location_param("page")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1u32)
        .max(1)
}

pub(crate) fn url(path: &str, query: &str, page: u32, parent: Option<Uuid>) -> String {
    let mut params = form_urlencoded::Serializer::new(String::new());
    if !query.is_empty() {
        params.append_pair("q", query);
    }
    if page > 1 {
        params.append_pair("page", &page.to_string());
    }
    if let Some(id) = parent {
        params.append_pair("parent_id", &id.to_string());
    }
    let params = params.finish();
    if params.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{params}")
    }
}

#[derive(Clone, Deserialize)]
struct Hit {
    id: Uuid,
    document_type: String,
    name: String,
    snippet: String,
}
#[derive(Deserialize)]
struct Results {
    results: Vec<Hit>,
    total: u64,
    per_page: u32,
}

pub fn results_page(scope: Scope, auth: Cage<AuthState>) -> impl Widget {
    let query = location_param("q").unwrap_or_default();
    let page = location_page();
    let hits = scope.cage(Vec::<Hit>::new());
    let more = scope.cage(false);
    let feedback = scope.cage(t("common.loading"));
    if query.trim().is_empty() {
        set(feedback, t("search.enter_query"));
    } else {
        let api = url("/search", &query, page, None);
        let token = token(auth);
        let _ = scope.spawn(async move {
            match state::api_get::<Results>(&api, &token).await {
                Ok(reply) => {
                    set(
                        more,
                        u64::from(page) * u64::from(reply.per_page) < reply.total,
                    );
                    set(
                        feedback,
                        if reply.results.is_empty() {
                            t("search.no_results")
                        } else {
                            String::new()
                        },
                    );
                    set(hits, reply.results);
                }
                Err(error) => set(feedback, error),
            }
        });
    }
    let next = url("/search", &query, page.saturating_add(1), None);
    let previous = url("/search", &query, page.saturating_sub(1), None);
    col().fill((
        navbar_with_query(scope.clone(), auth, query.clone()),
        row().class("file-manager").fill((
            Sidebar(scope.clone(), auth),
            col().class("file-content search-results").fill((
                heading(format!("{} · {}", t("search.results"), query)),
                status(feedback),
                each(hits).key(|hit| hit.id).children(|item| {
                    let hit = item.value.get();
                    col().class("search-result").fill((
                        anchor(hit.name, format!("/{}/{}", hit.document_type, hit.id)),
                        text().content(hit.snippet),
                    ))
                }),
                row().class("file-pagination").fill((
                    when(scope.bond(move || page > 1), move || {
                        anchor(t("search.previous"), previous.clone())
                    }),
                    when(more, move || anchor(t("search.next"), next.clone())),
                )),
            )),
        )),
    ))
}
