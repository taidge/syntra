use crate::{
    components::{navbar::Navbar, ui::*},
    state::{AuthState, RecentFileResponse, UserProfile},
};
use glory::prelude::*;
mod templates;
fn opened_at(file: &RecentFileResponse) -> String {
    file.accessed_at.as_ref().map_or_else(String::new, |when| {
        crate::i18n::t("dashboard.opened_at").replace(
            "{when}",
            &when.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        )
    })
}
#[allow(non_snake_case)]
pub fn Dashboard(scope: Scope, auth: Cage<AuthState>) -> impl Widget {
    let feedback = scope.cage(String::new());
    let busy = scope.cage(false);
    let templates_open = scope.cage(false);
    let recent = scope.cage(None);
    let profile = scope.cage(None);
    load::<Vec<RecentFileResponse>>(&scope, "/recent".into(), auth, recent);
    load::<UserProfile>(&scope, "/auth/me".into(), auth, profile);
    let docs = scope.bond(move || {
        recent
            .get()
            .and_then(|value| value.ok())
            .unwrap_or_default()
    });
    let quick = ["writer", "calc", "slides", "whiteboard"]
        .into_iter()
        .map(|kind| {
            create_document(&scope, auth, kind, None, feedback, busy)
                .unstyled()
                .class(format!("quick-action-btn {kind}"))
                .name(crate::i18n::t(&format!("dashboard.new_{kind}")))
                .label("")
                .fill((
                    icon_sized(Icon::document(kind), 20.).class("ui-icon qa-icon"),
                    label(crate::i18n::t(&format!("dashboard.new_{kind}"))),
                ))
        })
        .collect::<Vec<_>>();
    let header = view().class("dashboard-header").fill((
        heading(crate::i18n::t("nav.dashboard")),
        view().class("quick-actions").fill(quick).fill(
            action("", move || set(templates_open, true))
                .unstyled()
                .class("quick-action-btn")
                .name(crate::i18n::t("dashboard.from_template"))
                .fill((
                    icon_sized(Icon::Template, 20.).class("ui-icon qa-icon"),
                    label(crate::i18n::t("dashboard.from_template")),
                )),
        ),
    ));
    let cards = each(docs).key(|doc| doc.file.id).children(move |item_row| {
        let item = item_row.value;
        widget(move |scope| {
            let doc = item.get();
            let kind = super::file_manager::file_kind(&doc.file);
            let destination = super::file_manager::editor_target(&doc.file).unwrap_or_else(|| {
                super::search::url("/files", &doc.file.name, 1, doc.file.parent_id)
            });
            link()
                .class("doc-card")
                .target(destination)
                .name(item.map(|doc| doc.file.name.clone()))
                .fill((
                    view()
                        .class(format!("doc-card-preview {kind}-preview"))
                        .fill(icon_sized(Icon::document(kind), 20.)),
                    view().class("doc-card-info").fill((
                        text()
                            .kind(TextKind::Heading(4))
                            .content(item.map(|doc| doc.file.name.clone())),
                        text()
                            .kind(TextKind::Paragraph)
                            .class("doc-meta")
                            .content(item.map(opened_at)),
                    )),
                ))
                .build(scope)
        })
    });
    let clearing = scope.cage(false);
    let recent_scope = scope.downgrade();
    let recents = view().class("recent-documents").fill((
        row().class("recent-heading").fill((
            text()
                .kind(TextKind::Heading(2))
                .content(crate::i18n::t("dashboard.recent")),
            when(scope.bond(move || !docs.get().is_empty()), move || {
                let weak = recent_scope.clone();
                action(crate::i18n::t("dashboard.clear_history"), move || {
                    let Some(scope) = weak.upgrade() else { return };
                    if clearing.get() {
                        return;
                    }
                    set(clearing, true);
                    let token = token(auth);
                    let _ = scope.spawn(async move {
                        match crate::state::api_delete("/recent", &token).await {
                            Ok(()) => {
                                set(recent, Some(Ok(Vec::new())));
                                set(feedback, String::new());
                            }
                            Err(error) => set(feedback, error),
                        }
                        set(clearing, false);
                    });
                })
                .enabled(clearing.map(|busy| !busy))
            }),
        )),
        result_text(&scope, recent, |docs| {
            if docs.is_empty() {
                crate::i18n::t("dashboard.recent_empty")
            } else {
                String::new()
            }
        })
        .class("doc-meta"),
        view().class("doc-grid").fill(cards),
    ));
    let storage = view().class("storage-info").fill((
        text()
            .kind(TextKind::Heading(3))
            .content(crate::i18n::t("profile.storage")),
        view()
            .class("storage-bar-large")
            .fill(view().class("storage-fill").style(profile.map(|value| {
                Style::new().width(Length::Percent(
                    value
                        .as_ref()
                        .and_then(|result| result.as_ref().ok())
                        .map(storage_percent)
                        .unwrap_or(0.),
                ))
            }))),
        result_text(&scope, profile, |profile| {
            crate::i18n::t("dashboard.storage_usage")
                .replace("{used}", &format_size(profile.storage_used))
                .replace("{quota}", &format_size(profile.storage_quota))
        })
        .class("storage-text"),
    ));
    let activity = view().class("activity-feed").fill((
        text()
            .kind(TextKind::Heading(3))
            .content(crate::i18n::t("dashboard.activity")),
        when(
            scope.bond(move || matches!(recent.get(), Some(Ok(files)) if files.is_empty())),
            || label(crate::i18n::t("dashboard.activity_empty")).class("doc-meta"),
        ),
        view().class("activity-list").fill(
            each(scope.bond(move || docs.get().into_iter().take(5).collect::<Vec<_>>()))
                .key(|doc| doc.file.id)
                .children(move |item_row| {
                    let item = item_row.value;
                    view().class("activity-item").fill((
                        view().class("activity-dot"),
                        text().content(item.map(|doc| {
                            crate::i18n::t("dashboard.activity_opened")
                                .replace("{name}", &doc.file.name)
                        })),
                        text().class("activity-time").content(item.map(opened_at)),
                    ))
                }),
        ),
    ));
    view().class("app-page dashboard-page").fill((
        Navbar(scope, auth),
        view()
            .class("dashboard")
            .fill((header, status(feedback), recents, storage, activity)),
        templates::picker(templates_open, auth),
    ))
}
