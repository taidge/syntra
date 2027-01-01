//! PDF bytes stay in the PDF editor; they never pass through the Writer model.
use crate::{components::navbar::Navbar, state::AuthState};
use glory::prelude::*;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::{JsValue, prelude::wasm_bindgen};

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(raw_module = "/assets/pdf-editor.js")]
extern "C" {
    #[wasm_bindgen(js_name = mountPdfEditor)]
    fn mount_pdf_editor(
        selector: &str,
        file_id: &str,
        token: &str,
        update: &js_sys::Function,
    ) -> JsValue;
    #[wasm_bindgen(js_name = destroyPdfEditor)]
    fn destroy_pdf_editor(handle: &JsValue);
}

#[allow(non_snake_case)]
pub fn Pdf(_scope: Scope, auth: Cage<AuthState>, id: String) -> impl Widget {
    widget(move |scope| {
        let lines = scope.cage(syntra_pdf_ui::PageText::default());
        let identity = format!("pdf-editor-{}", uuid::Uuid::new_v4().simple());
        #[cfg(target_arch = "wasm32")]
        {
            let update =
                wasm_bindgen::closure::Closure::<dyn Fn(String)>::new(move |json: String| {
                    if let Ok(text) = serde_json::from_str(&json) {
                        lines.revise(|v| *v = text);
                    }
                });
            use wasm_bindgen::JsCast;
            let handle = mount_pdf_editor(
                &format!(".{identity}"),
                &id,
                &auth.get().token.unwrap_or_default(),
                update.as_ref().unchecked_ref(),
            );
            let _ = scope.on_cleanup(move || {
                destroy_pdf_editor(&handle);
                drop(update);
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = &id;
        col()
            .class("pdf-app")
            .fill((
                Navbar(scope.clone(), auth),
                syntra_pdf_ui::reader(
                    format!("pdf-editor-host {identity}"),
                    view().class("pdf-controls"),
                    row().class("pdf-workspace").fill((
                        view().class("pdf-page-list"),
                        view().class("pdf-stage").fill(syntra_pdf_ui::page(
                            "pdf-page-wrap",
                            view().class("pdf-canvas"),
                            lines,
                            view().class("pdf-annotations"),
                        )),
                        view().class("pdf-edit-panel"),
                    )),
                ),
            ))
            .show_in(scope)
    })
}
