use crate::{
    components::{navbar::Navbar, sidebar::Sidebar, ui::*},
    state::{self, AuthState, CreateFolderRequest, FileResponse},
};
use glory::prelude::*;
use uuid::Uuid;
#[derive(Clone)]
struct Breadcrumb {
    id: Option<Uuid>,
    name: String,
}

#[derive(Clone)]
struct ImportNotice {
    id: Uuid,
    name: String,
    warnings: Vec<String>,
    original_url: Option<String>,
}

#[derive(Clone, Copy)]
struct Directory {
    auth: Cage<AuthState>,
    parent: Cage<Option<Uuid>>,
    files: Cage<Vec<FileResponse>>,
    feedback: Cage<String>,
    page: Cage<u32>,
    query: Cage<String>,
    has_more: Cage<bool>,
    request: Cage<u64>,
}
#[derive(serde::Deserialize)]
struct FilePage {
    files: Vec<FileResponse>,
    has_more: bool,
}
impl Directory {
    fn refresh(self, scope: &Scope, debounce: bool) {
        let ticket = self.request.get().wrapping_add(1);
        set(self.request, ticket);
        let mut path = super::search::url(
            "/files",
            &self.query.get(),
            self.page.get(),
            self.parent.get(),
        );
        #[cfg(target_arch = "wasm32")]
        if let Some(window) = web_sys::window()
            && let Ok(history) = window.history()
        {
            let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&path));
        }
        path.push_str(if path.contains('?') {
            "&pagination=true"
        } else {
            "?pagination=true"
        });
        let token = token(self.auth);
        let _ = scope.spawn(async move {
            if debounce {
                #[cfg(target_arch = "wasm32")]
                gloo_timers::future::TimeoutFuture::new(200).await;
                if self.request.get() != ticket {
                    return;
                }
            }
            let result = state::api_get::<FilePage>(&path, &token).await;
            if self.request.get() != ticket {
                return;
            }
            match result {
                Ok(reply) => {
                    set(self.files, reply.files);
                    set(self.has_more, reply.has_more);
                    set(self.feedback, String::new());
                }
                Err(error) => {
                    set(self.files, Vec::new());
                    set(self.has_more, false);
                    set(self.feedback, error);
                }
            }
        });
    }
    fn change_folder(self, parent: Option<Uuid>) {
        #[cfg(target_arch = "wasm32")]
        if self.parent.get() != parent
            && let Some(window) = web_sys::window()
            && let Ok(history) = window.history()
        {
            let path = super::search::url("/files", "", 1, parent);
            let _ = history.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&path));
        }
        self.reset_folder(parent);
    }

    fn reset_folder(self, parent: Option<Uuid>) {
        set(self.parent, parent);
        set(self.query, String::new());
        set(self.page, 1);
        set(self.files, Vec::new());
        set(self.has_more, false);
        set(self.feedback, crate::i18n::t("common.loading"));
    }
}

fn folder_from_location() -> Option<Uuid> {
    super::search::location_param("parent_id").and_then(|id| id.parse().ok())
}

fn load_breadcrumbs(
    scope: &Scope,
    auth: Cage<AuthState>,
    parent: Cage<Option<Uuid>>,
    crumbs: Cage<Vec<Breadcrumb>>,
) {
    crumbs.revise(|items| items.truncate(1));
    if let Some(current) = parent.get() {
        let token = token(auth);
        let _ = scope.spawn(async move {
            let mut id = Some(current);
            let mut chain = Vec::new();
            let mut visited = std::collections::HashSet::new();
            while let Some(folder) = id {
                if !visited.insert(folder) {
                    break;
                }
                let Ok(file) =
                    state::api_get::<FileResponse>(&format!("/files/{folder}"), &token).await
                else {
                    break;
                };
                chain.push(Breadcrumb {
                    id: Some(folder),
                    name: file.name,
                });
                id = file.parent_id;
            }
            if parent.get() == Some(current) {
                chain.reverse();
                crumbs.revise(|items| {
                    items.truncate(1);
                    items.extend(chain)
                });
            }
        });
    }
}

#[cfg(target_arch = "wasm32")]
fn restore_directory_on_history(
    scope: &Scope,
    directory: Directory,
    crumbs: Cage<Vec<Breadcrumb>>,
) {
    use wasm_bindgen::{JsCast, closure::Closure};

    let Some(window) = web_sys::window() else {
        return;
    };
    let weak = scope.downgrade();
    let listener = Closure::<dyn FnMut()>::new(move || {
        let Some(scope) = weak.upgrade() else { return };
        directory.reset_folder(folder_from_location());
        set(
            directory.query,
            super::search::location_param("q").unwrap_or_default(),
        );
        set(directory.page, super::search::location_page());
        load_breadcrumbs(&scope, directory.auth, directory.parent, crumbs);
        directory.refresh(&scope, false);
    });
    if window
        .add_event_listener_with_callback("popstate", listener.as_ref().unchecked_ref())
        .is_ok()
    {
        let _ = scope.on_cleanup(move || {
            let _ = window
                .remove_event_listener_with_callback("popstate", listener.as_ref().unchecked_ref());
        });
    }
}

struct UploadContext {
    weak: glory::ui::WeakScope,
    directory: Directory,
    import_notices: Cage<Vec<ImportNotice>>,
}

fn read_upload(
    controller: sapid::FileController,
    file: glory::render::FileInfo,
    offset: u64,
    data: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
    context: UploadContext,
) {
    let UploadContext {
        weak,
        directory,
        import_notices,
    } = context;
    let Directory {
        auth,
        parent,
        feedback,
        ..
    } = directory;
    let request = glory::render::FileRead {
        file: file.token,
        offset,
        length: (file.size.saturating_sub(offset).min(65_536)) as u32,
    };
    let next_controller = controller.clone();
    let next_weak = weak.clone();
    let result = controller.read(request, move |result| {
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(error) => {
                set(feedback, error.to_string());
                return;
            }
        };
        let end = offset + bytes.len() as u64;
        if end < file.size && bytes.is_empty() {
            set(
                feedback,
                "File read stopped before its declared size".into(),
            );
            return;
        }
        data.borrow_mut().extend(bytes);
        if end < file.size {
            read_upload(
                next_controller,
                file,
                end,
                data,
                UploadContext {
                    weak: next_weak,
                    directory,
                    import_notices,
                },
            );
            return;
        }
        let Some(scope) = next_weak.upgrade() else {
            return;
        };
        let parts = js_sys::Array::new();
        let bytes = js_sys::Uint8Array::from(data.borrow().as_slice());
        parts.push(&bytes);
        let properties = web_sys::FilePropertyBag::new();
        properties.set_type(&file.media_type);
        let file = match web_sys::File::new_with_u8_array_sequence_and_options(
            &parts,
            &file.name,
            &properties,
        ) {
            Ok(file) => file,
            Err(error) => {
                set(feedback, format!("{error:?}"));
                return;
            }
        };
        let token = token(auth);
        let parent_id = parent.get();
        let weak = scope.downgrade();
        let _ = scope.spawn(async move {
            match state::upload_file(file, parent_id, &token).await {
                Ok(upload) => {
                    if let Some(scope) = weak.upgrade() {
                        if !upload.import_warnings.is_empty() {
                            import_notices.revise(|notices| {
                                notices.push(ImportNotice {
                                    id: upload.file.id,
                                    name: upload.file.name,
                                    warnings: upload.import_warnings,
                                    original_url: upload.original_download_url,
                                })
                            });
                        }
                        directory.refresh(&scope, false);
                    }
                }
                Err(error) => set(feedback, error),
            }
        });
    });
    if let Err(error) = result {
        set(feedback, error.to_string());
    }
}
#[allow(non_snake_case)]
pub fn FileManager(scope: Scope, auth: Cage<AuthState>) -> impl Widget {
    let parent = scope.cage(folder_from_location());
    let files = scope.cage(Vec::<FileResponse>::new());
    let feedback = scope.cage(crate::i18n::t("common.loading"));
    let import_notices = scope.cage(Vec::<ImportNotice>::new());
    let query = scope.cage(super::search::location_param("q").unwrap_or_default());
    let directory = Directory {
        auth,
        parent,
        files,
        feedback,
        query,
        page: scope.cage(super::search::location_page()),
        has_more: scope.cage(false),
        request: scope.cage(0),
    };
    let grid_view = scope.cage(true);
    let folder_name = scope.cage(String::new());
    let folder_open = scope.cage(false);
    let rename_target = scope.cage(None::<Uuid>);
    let rename_name = scope.cage(String::new());
    let rename_open = scope.cage(false);
    let rename_feedback = scope.cage(String::new());
    let delete_target = scope.cage(None::<FileResponse>);
    let delete_open = scope.cage(false);
    let delete_feedback = scope.cage(String::new());
    let file_action_busy = scope.cage(false);
    let controller = scope.cage(None::<sapid::FileController>);
    let crumbs = scope.cage(vec![Breadcrumb {
        id: None,
        name: crate::i18n::t("file_mgr.my_files"),
    }]);
    directory.refresh(&scope, false);
    load_breadcrumbs(&scope, auth, parent, crumbs);
    #[cfg(target_arch = "wasm32")]
    restore_directory_on_history(&scope, directory, crumbs);
    let shown = files;
    let navigation_scope = scope.downgrade();
    let search_scope = scope.downgrade();
    let previous_scope = scope.downgrade();
    let next_scope = scope.downgrade();
    let folder_weak = scope.downgrade();
    let upload_weak = scope.downgrade();
    let breadcrumb_weak = scope.downgrade();
    let upload = sapid::file_button()
        .class("file-upload-control")
        .theme(theme())
        .label(crate::i18n::t("file_mgr.upload"))
        .configuration(glory::render::FileConfig {
            multiple: true,
            drop: true,
            max_files: 16,
            max_file_bytes: 50 * 1024 * 1024,
            max_total_bytes: 128 * 1024 * 1024,
            ..Default::default()
        })
        .controller_ref(controller)
        .on_files(move |selected| {
            if let Some(controller) = controller.get() {
                for file in selected {
                    read_upload(
                        controller.clone(),
                        file,
                        0,
                        Default::default(),
                        UploadContext {
                            weak: upload_weak.clone(),
                            directory,
                            import_notices,
                        },
                    );
                }
            }
        });
    let folder_dialog = crate::components::modal::Modal(
        "create-folder".into(),
        crate::i18n::t("file_mgr.create_folder"),
        folder_open,
        move || {
            let folder_weak = folder_weak.clone();
            col().class("modal-form").fill((
                field(
                    crate::i18n::t("file_mgr.folder_name"),
                    folder_name,
                    Purpose::Text,
                ),
                row().class("modal-actions").fill((
                    action(crate::i18n::t("common.cancel"), move || {
                        set(folder_open, false)
                    })
                    .variant(sapid::ButtonVariant::Secondary)
                    .class("btn btn-outline btn-sm"),
                    action(crate::i18n::t("common.create"), move || {
                        if folder_name.get().trim().is_empty() {
                            return;
                        }
                        let Some(scope) = folder_weak.upgrade() else {
                            return;
                        };
                        let token = token(auth);
                        let body = CreateFolderRequest {
                            name: folder_name.get(),
                            parent_id: parent.get(),
                        };
                        let weak = scope.downgrade();
                        let _ = scope.spawn(async move {
                            match state::api_post::<FileResponse, _>("/folders", &body, &token)
                                .await
                            {
                                Ok(_) => {
                                    set(folder_name, String::new());
                                    set(folder_open, false);
                                    if let Some(scope) = weak.upgrade() {
                                        directory.refresh(&scope, false);
                                    }
                                }
                                Err(error) => set(feedback, error),
                            }
                        });
                    }),
                )),
                status(feedback),
            ))
        },
    );
    let rename_weak = scope.downgrade();
    let rename_dialog = crate::components::modal::Modal(
        "rename-file".into(),
        crate::i18n::t("file_mgr.rename_file"),
        rename_open,
        move || {
            let weak = rename_weak.clone();
            sapid::form("rename-file-form")
                .theme(theme())
                .unstyled()
                .class("modal-form")
                .enabled(file_action_busy.map(|busy| !*busy))
                .on_submit(move |_| {
                    if file_action_busy.get() {
                        return;
                    }
                    let name = rename_name.get().trim().to_owned();
                    if name.is_empty() {
                        set(
                            rename_feedback,
                            crate::i18n::t("file_mgr.file_name_required"),
                        );
                        return;
                    }
                    let (Some(id), Some(scope)) = (rename_target.get(), weak.upgrade()) else {
                        return;
                    };
                    let token = token(auth);
                    let weak = scope.downgrade();
                    set(file_action_busy, true);
                    set(rename_feedback, String::new());
                    let _ = scope.spawn(async move {
                        match state::api_put::<serde_json::Value, _>(
                            &format!("/files/{id}"),
                            &serde_json::json!({"name": name}),
                            &token,
                        )
                        .await
                        {
                            Ok(_) => {
                                set(rename_open, false);
                                if let Some(scope) = weak.upgrade() {
                                    directory.refresh(&scope, false);
                                }
                            }
                            Err(error) => set(rename_feedback, error),
                        }
                        set(file_action_busy, false);
                    });
                })
                .fill((
                    field(
                        crate::i18n::t("file_mgr.file_name"),
                        rename_name,
                        Purpose::Text,
                    ),
                    status(rename_feedback),
                    row().class("modal-actions").fill((
                        action(crate::i18n::t("common.cancel"), move || {
                            set(rename_open, false)
                        })
                        .variant(sapid::ButtonVariant::Secondary),
                        sapid::submit_button()
                            .theme(theme())
                            .label(crate::i18n::t("common.rename"))
                            .enabled(rename_name.map(|name| !name.trim().is_empty())),
                    )),
                ))
        },
    );
    let delete_weak = scope.downgrade();
    let delete_dialog = crate::components::modal::Modal(
        "delete-file".into(),
        crate::i18n::t("file_mgr.delete_file"),
        delete_open,
        move || {
            let weak = delete_weak.clone();
            col().class("modal-form").fill((
                text().content(crate::i18n::t("file_mgr.delete_confirm")),
                text().content(delete_target.map(|file| {
                    file.as_ref()
                        .map(|file| file.name.clone())
                        .unwrap_or_default()
                })),
                status(delete_feedback),
                row().class("modal-actions").fill((
                    action(crate::i18n::t("common.cancel"), move || {
                        set(delete_open, false)
                    })
                    .variant(sapid::ButtonVariant::Secondary)
                    .enabled(file_action_busy.map(|busy| !*busy)),
                    action(crate::i18n::t("common.delete"), move || {
                        if file_action_busy.get() {
                            return;
                        }
                        let (Some(file), Some(scope)) = (delete_target.get(), weak.upgrade())
                        else {
                            return;
                        };
                        let token = token(auth);
                        let weak = scope.downgrade();
                        set(file_action_busy, true);
                        set(delete_feedback, String::new());
                        let _ = scope.spawn(async move {
                            match state::api_delete(&format!("/files/{}", file.id), &token).await {
                                Ok(_) => {
                                    set(delete_open, false);
                                    if let Some(scope) = weak.upgrade() {
                                        directory.refresh(&scope, false);
                                    }
                                }
                                Err(error) => set(delete_feedback, error),
                            }
                            set(file_action_busy, false);
                        });
                    })
                    .loading(file_action_busy),
                )),
            ))
        },
    );
    let import_weak = scope.downgrade();
    col().class("files-page").fill((
        Navbar(scope.clone(), auth),
        row().class("file-manager").fill((
            Sidebar(scope.clone(), auth),
            col().class("file-content").fill((
                row()
                    .class("breadcrumb")
                    .fill(each(crumbs).key(|crumb| crumb.id).children(move |row| {
                        let crumb = row.value;
                        let index = row.index;
                        if crumb.get().id.is_none() {
                            return Box::new(
                                link()
                                    .target("/files")
                                    .class("breadcrumb-item file-root-crumb")
                                    .fill(
                                        text()
                                            .kind(TextKind::Heading(1))
                                            .class("file-page-title")
                                            .content(crate::i18n::t("file_mgr.my_files")),
                                    ),
                            ) as Box<dyn Widget>;
                        }
                        let weak = breadcrumb_weak.clone();
                        Box::new(
                            view().class("breadcrumb-step").fill((
                                icon(Icon::ChevronRight),
                                action(crumb.get().name, move || {
                                    directory.change_folder(crumb.get().id);
                                    let _ =
                                        crumbs.try_revise(|items| items.truncate(index.get() + 1));
                                    if let Some(scope) = weak.upgrade() {
                                        directory.refresh(&scope, false);
                                    }
                                })
                                .variant(sapid::ButtonVariant::Secondary)
                                .class("breadcrumb-item"),
                            )),
                        ) as Box<dyn Widget>
                    })),
                row().class("file-toolbar").fill((
                    view().class("file-upload-wrap").fill((
                        view().class("file-upload-icon").fill(icon(Icon::Upload)),
                        upload,
                    )),
                    action(crate::i18n::t("file_mgr.new_folder"), move || {
                        set(folder_open, true)
                    })
                    .variant(sapid::ButtonVariant::Secondary)
                    .name(crate::i18n::t("file_mgr.new_folder"))
                    .label("")
                    .class("btn btn-outline btn-sm with-icon")
                    .fill((
                        icon(Icon::Plus),
                        label(crate::i18n::t("file_mgr.new_folder")),
                    )),
                    view().class("toolbar-spacer"),
                    sapid::text_field()
                        .theme(theme())
                        .class("file-search")
                        .name(crate::i18n::t("common.search"))
                        .purpose(Purpose::Search)
                        .placeholder(crate::i18n::t("file_mgr.search_files"))
                        .value(query)
                        .on_value_change(move |value| {
                            set(query, value);
                            set(directory.page, 1);
                            if let Some(scope) = search_scope.upgrade() {
                                directory.refresh(&scope, true);
                            }
                        }),
                )),
                status(feedback),
                each(import_notices)
                    .key(|notice| notice.id)
                    .children(move |row| {
                        let notice = row.value.get();
                        let weak = import_weak.clone();
                        col().class("import-warning").fill((
                            text()
                                .kind(TextKind::Heading(2))
                                .content(format!("Import compatibility: {}", notice.name)),
                            text().content(notice.warnings.join(" ")),
                            action("Download original", move || {
                                let Some(scope) = weak.upgrade() else {
                                    return;
                                };
                                let url = notice.original_url.clone().unwrap_or_else(|| {
                                    format!("/api/v1/files/{}/download", notice.id)
                                });
                                let name = notice.name.clone();
                                let token = token(auth);
                                let _ = scope.spawn(async move {
                                    if let Err(error) =
                                        state::download_original(&url, &name, &token).await
                                    {
                                        set(feedback, error);
                                    }
                                });
                            }),
                        ))
                    }),
                row().class("file-view-toggle").fill((
                    icon_button(
                        crate::i18n::t("file_list.view_grid"),
                        Icon::Grid,
                        move || set(grid_view, true),
                    )
                    .variant(sapid::ButtonVariant::Secondary)
                    .class(grid_view.map(|grid| {
                        if *grid {
                            "toggle-btn icon-button active".to_string()
                        } else {
                            "toggle-btn icon-button".to_string()
                        }
                    })),
                    icon_button(
                        crate::i18n::t("file_list.view_list"),
                        Icon::List,
                        move || set(grid_view, false),
                    )
                    .variant(sapid::ButtonVariant::Secondary)
                    .class(grid_view.map(|grid| {
                        if !*grid {
                            "toggle-btn icon-button active".to_string()
                        } else {
                            "toggle-btn icon-button".to_string()
                        }
                    })),
                )),
                when(
                    scope.bond(move || {
                        shown.get().is_empty()
                            && feedback.get().is_empty()
                            && query.get().is_empty()
                    }),
                    || {
                        col().class("empty-state").fill((
                            text()
                                .kind(TextKind::Heading(3))
                                .content(crate::i18n::t("file_list.empty_title")),
                            text().content(crate::i18n::t("file_list.empty_hint")),
                        ))
                    },
                ),
                when(
                    scope.bond(move || {
                        shown.get().is_empty()
                            && feedback.get().is_empty()
                            && !query.get().is_empty()
                    }),
                    || {
                        text()
                            .class("empty-state")
                            .content(crate::i18n::t("file_mgr.no_matching_files"))
                    },
                ),
                when(grid_view.map(|grid| !*grid), || {
                    row().class("file-list-heading").fill((
                        text().content("Name"),
                        text().content("Size"),
                        text().content("Modified"),
                        text().content("Actions"),
                    ))
                }),
                view()
                    .class_fn(move || {
                        if grid_view.get() {
                            "file-grid".into()
                        } else {
                            "file-list file-table-list".into()
                        }
                    })
                    .style(scope.bond(move || {
                        if grid_view.get() {
                            Style::new().display(Display::Grid)
                        } else {
                            Style::new()
                                .display(Display::Flex)
                                .flex_direction(FlexDirection::Column)
                        }
                    }))
                    .fill(each(shown).key(|file| file.id).children(move |item_row| {
                        let item = item_row.value;
                        let open_weak = navigation_scope.clone();
                        widget(move |row_scope| {
                            let open_weak = open_weak.clone();
                            let filename = row_scope.bond(move || item.get().name);
                            let metadata = row_scope.bond(move || {
                                let file = item.get();
                                format_size(file.size)
                            });
                            let card_style = move || {
                                let direction = if grid_view.get() {
                                    FlexDirection::Column
                                } else {
                                    FlexDirection::Row
                                };
                                Style::new()
                                    .display(Display::Flex)
                                    .flex_direction(direction)
                            };
                            let body = (
                                view()
                                    .class(
                                        row_scope
                                            .bond(move || file_icon_class(&item.get()).to_owned()),
                                    )
                                    .fill(
                                        icon_sized(Icon::Document, 20.)
                                            .drawing(row_scope.bond(move || {
                                                icon_drawing(file_icon(&item.get()))
                                            })),
                                    ),
                                text().class("file-name").content(filename),
                            );
                            // Make the icon, name and card padding one native navigation
                            // target. Keep rename/delete outside it so actions cannot open
                            // the document as a side effect.
                            let file = item.get();
                            let destination = editor_target(&file);
                            let open: Box<dyn Widget> = if let Some(destination) = destination {
                                Box::new(
                                    link()
                                        .target(destination)
                                        .class("file-card-body")
                                        .fill(body),
                                )
                            } else {
                                Box::new(
                                    view().class("file-card-body").fill(body).fill(
                                        sapid::button()
                                            .theme(theme())
                                            .unstyled()
                                            .name(filename)
                                            .class("file-open")
                                            .on_press(move || {
                                                let open_file = item.get();
                                                if open_file.is_folder {
                                                    directory.change_folder(Some(open_file.id));
                                                    let _ = crumbs.try_revise(|items| {
                                                        items.push(Breadcrumb {
                                                            id: Some(open_file.id),
                                                            name: open_file.name.clone(),
                                                        })
                                                    });
                                                    if let Some(scope) = open_weak.upgrade() {
                                                        directory.refresh(&scope, false);
                                                    }
                                                } else {
                                                    set(
                                                        feedback,
                                                        "This file has no editable document".into(),
                                                    );
                                                }
                                            }),
                                    ),
                                )
                            };
                            view()
                                .class(grid_view.map(|grid| {
                                    if *grid {
                                        "file-card".to_string()
                                    } else {
                                        "file-card file-row".to_string()
                                    }
                                }))
                                .style_fn(card_style)
                                .fill((
                                    open,
                                    text().class("file-size").content(metadata),
                                    text().class("file-modified").content(row_scope.bond(
                                        move || {
                                            item.get()
                                                .updated_at
                                                .get(..10)
                                                .unwrap_or(&item.get().updated_at)
                                                .to_owned()
                                        },
                                    )),
                                    row().class("file-actions").fill((
                                        icon_button(
                                            crate::i18n::t("common.rename"),
                                            Icon::Pencil,
                                            move || {
                                                let rename_file = item.get();
                                                set(rename_target, Some(rename_file.id));
                                                set(rename_name, rename_file.name);
                                                set(rename_feedback, String::new());
                                                set(rename_open, true);
                                            },
                                        )
                                        .variant(sapid::ButtonVariant::Secondary)
                                        .enabled(file_action_busy.map(|busy| !*busy))
                                        .class("file-rename icon-button"),
                                        icon_button(
                                            crate::i18n::t("common.delete"),
                                            Icon::Trash,
                                            move || {
                                                set(delete_target, Some(item.get()));
                                                set(delete_feedback, String::new());
                                                set(delete_open, true);
                                            },
                                        )
                                        .variant(sapid::ButtonVariant::Secondary)
                                        .enabled(file_action_busy.map(|busy| !*busy))
                                        .class("file-delete icon-button"),
                                    )),
                                ))
                                .build(row_scope)
                        })
                    })),
                row().class("file-pagination").fill((
                    when(directory.page.map(|page| *page > 1), move || {
                        let weak = previous_scope.clone();
                        action(crate::i18n::t("search.previous"), move || {
                            set(
                                directory.page,
                                directory.page.get().saturating_sub(1).max(1),
                            );
                            if let Some(scope) = weak.upgrade() {
                                directory.refresh(&scope, false);
                            }
                        })
                    }),
                    when(directory.has_more, move || {
                        let weak = next_scope.clone();
                        action(crate::i18n::t("search.next"), move || {
                            set(directory.page, directory.page.get().saturating_add(1));
                            if let Some(scope) = weak.upgrade() {
                                directory.refresh(&scope, false);
                            }
                        })
                    }),
                )),
            )),
        )),
        folder_dialog,
        rename_dialog,
        delete_dialog,
    ))
}

fn format_size(bytes: i64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}
pub(super) fn editor_target(file: &FileResponse) -> Option<String> {
    if file.is_folder {
        None
    } else if is_pdf(file) {
        Some(format!("/pdf/{}", file.id))
    } else {
        file.document_id.map(|id| format!("/documents/{id}"))
    }
}

pub(super) fn file_kind(file: &FileResponse) -> &'static str {
    if file.is_folder {
        return "folder";
    }
    let mime = file.mime_type.as_deref().unwrap_or_default();
    if is_pdf(file) {
        "pdf"
    } else if mime.contains("writer")
        || mime.contains("wordprocessing")
        || file.name.ends_with(".docx")
    {
        "writer"
    } else if mime.contains("calc") || mime.contains("spreadsheet") || file.name.ends_with(".xlsx")
    {
        "calc"
    } else if mime.contains("slides")
        || mime.contains("presentation")
        || file.name.ends_with(".pptx")
    {
        "slides"
    } else if mime.contains("whiteboard") {
        "whiteboard"
    } else {
        "generic"
    }
}
fn is_pdf(file: &FileResponse) -> bool {
    file.mime_type.as_deref().is_some_and(|mime| {
        mime.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/pdf")
    }) || file.name.to_ascii_lowercase().ends_with(".pdf")
}
fn file_icon(file: &FileResponse) -> Icon {
    Icon::document(file_kind(file))
}
fn file_icon_class(file: &FileResponse) -> &'static str {
    match file_kind(file) {
        "folder" => "file-icon folder",
        "writer" => "file-icon writer",
        "calc" => "file-icon calc",
        "slides" => "file-icon slides",
        "pdf" => "file-icon pdf",
        "whiteboard" => "file-icon whiteboard",
        _ => "file-icon generic",
    }
}
