use crate::{
    components::ui::*,
    i18n::t,
    state::{AuthState, api_post},
};
use glory::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

const TEMPLATE_LIST: &str = "/templates?view=summary";

#[derive(Clone, Deserialize)]
struct Template {
    id: Uuid,
    name: String,
    description: Option<String>,
    document_type: String,
}

#[derive(Deserialize)]
struct CreatedDocument {
    id: Uuid,
    document_type: String,
}

pub(super) fn picker(open: Cage<bool>, auth: Cage<AuthState>) -> impl Widget {
    widget(move |scope| {
        let creating = scope.cage(false);
        sapid::dialog("dashboard-template-picker")
            .theme(theme())
            .class("syntra-modal")
            .title(t("templates.title"))
            .close_label(t("common.close"))
            .close_content(|| text().kind(TextKind::Inline).content("×"))
            .show_trigger(false)
            .open(open)
            .on_open_change(move |next| {
                if !creating.get() {
                    set(open, next);
                }
            })
            .content(move || template_list(auth, creating))
            .build(scope)
    })
}

fn template_list(auth: Cage<AuthState>, creating: Cage<bool>) -> impl Widget {
    widget(move |scope| {
        let templates = scope.cage(None::<std::result::Result<Vec<Template>, String>>);
        load(scope, TEMPLATE_LIST.into(), auth, templates);
        let retry_scope = scope.downgrade();
        let message = templates.map(|response| match response {
            None => t("common.loading"),
            Some(Err(error)) => t("templates.load_error").replace("{error}", error),
            Some(Ok(items)) if items.is_empty() => t("templates.empty"),
            _ => String::new(),
        });
        let retry = when(templates.map(|v| matches!(v, Some(Err(_)))), move || {
            let retry_scope = retry_scope.clone();
            action(t("templates.retry"), move || {
                if let Some(scope) = retry_scope.upgrade() {
                    set(templates, None);
                    load(&scope, TEMPLATE_LIST.into(), auth, templates);
                }
            })
            .unstyled()
            .class("btn btn-outline")
        });
        let form = when(
            templates.map(|v| matches!(v, Some(Ok(items)) if !items.is_empty())),
            move || {
                widget(move |scope| {
                    let items = templates
                        .get()
                        .and_then(|result| result.ok())
                        .unwrap_or_default();
                    template_form(scope, auth, creating, items).build(scope)
                })
            },
        );
        view()
            .class("modal-body modal-form")
            .fill((
                view().role(Role::Status).fill(text().content(message)),
                retry,
                form,
            ))
            .build(scope)
    })
}

fn template_form(
    scope: &Scope,
    auth: Cage<AuthState>,
    creating: Cage<bool>,
    templates: Vec<Template>,
) -> impl Widget + use<> {
    let selected = scope.cage(None::<Template>);
    let name = scope.cage(String::new());
    let error = scope.cage(String::new());
    let options = templates.iter().map(|item| {
        let kind = t(&format!("dashboard.new_{}", item.document_type));
        sapid::select_option(item.id.to_string(), format!("{} ({kind})", item.name))
    });
    let select = sapid::native_select("dashboard-template")
        .theme(theme())
        .unstyled()
        .class("form-select")
        .label(t("templates.template"))
        .placeholder(t("templates.choose"))
        .enabled(creating.map(|busy| !busy))
        .value(selected.map(|item| item.as_ref().map(|v| v.id.to_string())))
        .options(options)
        .on_value_change(move |value| {
            let id = value.and_then(|id| Uuid::parse_str(&id).ok());
            let item = templates.iter().find(|item| Some(item.id) == id);
            set(
                name,
                item.map(|item| t("templates.copy_name").replace("{name}", &item.name))
                    .unwrap_or_default(),
            );
            set(selected, item.cloned());
            set(error, String::new());
        });
    let create_scope = scope.downgrade();
    let submit = action(t("templates.create"), move || {
        if creating.get() {
            return;
        }
        let (Some(scope), Some(item)) = (create_scope.upgrade(), selected.get()) else {
            return;
        };
        let name = name.get();
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let body = serde_json::json!({ "name": name });
        let path = format!("/templates/{}/create-document", item.id);
        let token = token(auth);
        set(creating, true);
        set(error, String::new());
        let _ = scope.spawn(async move {
            match api_post::<CreatedDocument, _>(&path, &body, &token).await {
                Ok(doc) => {
                    let kind = match doc.document_type.as_str() {
                        "writer" | "calc" | "slides" | "whiteboard" => doc.document_type.as_str(),
                        _ => "documents",
                    };
                    go(&format!("/{kind}/{}", doc.id));
                }
                Err(reason) => {
                    set(
                        error,
                        t("templates.create_error").replace("{error}", &reason),
                    );
                    set(creating, false);
                }
            }
        });
    })
    .unstyled()
    .class("btn btn-primary")
    .enabled(
        scope.bond(move || {
            selected.get().is_some() && !name.get().trim().is_empty() && !creating.get()
        }),
    )
    .loading(creating);
    view().class("modal-form").fill((
        view()
            .class("form-group")
            .fill((label(t("templates.template")).class("form-label"), select)),
        text().class("doc-meta").content(selected.map(|item| {
            item.as_ref()
                .and_then(|v| v.description.clone())
                .unwrap_or_default()
        })),
        view().class("form-group").fill((
            label(t("templates.document_name")).class("form-label"),
            sapid::text_field()
                .theme(theme())
                .unstyled()
                .class("form-input")
                .name(t("templates.document_name"))
                .value(name)
                .enabled(scope.bond(move || selected.get().is_some() && !creating.get()))
                .on_value_change(move |value| set(name, value)),
        )),
        view()
            .role(Role::Status)
            .fill(text().content(scope.bond(move || {
                if creating.get() {
                    t("templates.creating")
                } else {
                    error.get()
                }
            }))),
        view().class("modal-actions").fill(submit),
    ))
}
