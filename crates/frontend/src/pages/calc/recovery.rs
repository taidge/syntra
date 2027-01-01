//! Restore a selected branch as an independent document. The original editor
//! (including unsaved input and any active conflict) stays open.
use super::*;
use crate::components::ui::{anchor, theme, token};
use serde_json::Value;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Recovery {
    pub base_version: i32,
    pub remote_version: i32,
    pub base: Value,
    pub local: Value,
    pub remote: Value,
}

impl Recovery {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let bundle: Self =
            serde_json::from_slice(bytes).map_err(|_| "Invalid Calc recovery file")?;
        if bundle.base_version < 0 || bundle.remote_version <= bundle.base_version {
            return Err("Invalid recovery versions".into());
        }
        Ok(bundle)
    }
}

pub(super) fn controls(scope: &Scope, auth: Cage<AuthState>, status: Cage<String>) -> impl Widget {
    const MAX_ARCHIVE: u64 = 3 * syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES as u64 + 1024;
    let controller = scope.cage(None::<sapid::FileController>);
    let bundle = scope.cage(None::<Rc<Recovery>>);
    let generation = scope.cage(0u64);
    let busy = scope.cage(false);
    let restored = scope.cage(None::<uuid::Uuid>);
    let picker = sapid::file_button()
        .class("calc-recovery-file")
        .theme(theme())
        .label("Import recovery")
        .configuration(glory::render::FileConfig {
            max_files: 1,
            max_file_bytes: MAX_ARCHIVE,
            max_total_bytes: MAX_ARCHIVE,
            ..Default::default()
        })
        .controller_ref(controller)
        .on_files(move |files| {
            if busy.get() {
                return;
            }
            generation.revise(|n| *n += 1);
            bundle.revise(|b| *b = None);
            restored.revise(|r| *r = None);
            if let (Some(controller), Some(file)) = (controller.get(), files.into_iter().next()) {
                let current = generation.get();
                crate::components::ui::read_selected_file(
                    controller,
                    file,
                    status,
                    move |_, bytes| {
                        if current != generation.get() {
                            return;
                        }
                        match Recovery::parse(&bytes) {
                            Ok(data) => {
                                status.revise(|s| {
                                    *s = format!(
                                        "Choose a copy (base v{}, server v{})",
                                        data.base_version, data.remote_version
                                    )
                                });
                                bundle.revise(|b| *b = Some(Rc::new(data)));
                            }
                            Err(e) => status.revise(|s| *s = e),
                        }
                    },
                );
            }
        });
    let weak = scope.downgrade();
    let copy = move |label: &'static str, select: fn(&Recovery) -> &Value| {
        let weak = weak.clone();
        sapid::button()
            .theme(theme())
            .label(label)
            .loading(busy)
            .on_press(move || {
                if busy.get() {
                    return;
                }
                let (Some(data), Some(scope)) = (bundle.get(), weak.upgrade()) else {
                    return;
                };
                let workbook = select(&data);
                if !Native::valid_remote(workbook) {
                    status.revise(|s| *s = "Invalid workbook in recovery file".into());
                    return;
                }
                #[derive(serde::Serialize)]
                struct Body<'a> {
                    name: String,
                    document_type: &'static str,
                    initial_content: &'a Value,
                }
                #[derive(serde::Deserialize)]
                struct Created {
                    id: uuid::Uuid,
                }
                restored.revise(|r| *r = None);
                busy.revise(|b| *b = true);
                let token = token(auth);
                let _ = scope.spawn(async move {
                    let body = Body {
                        name: format!("Recovered - {label}"),
                        document_type: "calc",
                        initial_content: select(&data),
                    };
                    match crate::state::api_post::<Created, _>("/documents", &body, &token).await {
                        Ok(created) => {
                            restored.revise(|r| *r = Some(created.id));
                            status.revise(|s| *s = "Independent copy created".into());
                        }
                        Err(e) => status.revise(|s| *s = e),
                    }
                    busy.revise(|b| *b = false);
                });
            })
    };
    row().fill((
        picker,
        when(
            scope.bond(move || bundle.with(Option::is_some)),
            move || {
                row().fill((
                    copy("Copy base", |b| &b.base),
                    copy("Copy local", |b| &b.local),
                    copy("Copy server", |b| &b.remote),
                ))
            },
        ),
        when(scope.bond(move || restored.get().is_some()), move || {
            anchor(
                "Open recovered copy",
                format!("/calc/{}", restored.get().unwrap_or_default()),
            )
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_requires_three_branches_and_ordered_versions() {
        let mut data = serde_json::json!({"base_version":1,"remote_version":2,"base":{},"remote":{},"local":{}});
        let valid = |data: &Value| Recovery::parse(&serde_json::to_vec(data).unwrap()).is_ok();
        assert!(valid(&data));
        data["remote_version"] = 1.into();
        assert!(!valid(&data));
        data["remote_version"] = 2.into();
        data.as_object_mut().unwrap().remove("local");
        assert!(!valid(&data));
    }
}
