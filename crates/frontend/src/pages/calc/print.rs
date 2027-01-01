//! Render the live worksheet only for the lifetime of the print dialog.
//! The interactive grid is a viewport and cannot serve as a print source.
use super::*;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{ShadowRootInit, ShadowRootMode};

pub(super) fn install(scope: &Scope, ed: Editor) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(doc) = window.document() else { return };
    let Ok(host) = doc.create_element("div") else {
        return;
    };
    host.set_class_name("calc-print");
    // Page boxes belong to the document. Firefox can fall back to the
    // document margins between sections when the rule is shadow-scoped.
    let Ok(page_style) = doc.create_element("style") else {
        return;
    };
    page_style.set_text_content(Some(syntra_print::WORKSHEET_PAGE_RULE));
    let _ = host.append_child(&page_style);
    let Ok(root) = host.attach_shadow(&ShadowRootInit::new(ShadowRootMode::Open)) else {
        return;
    };
    let weak = scope.downgrade();
    let target = host.clone();
    let before = Closure::<dyn FnMut()>::new(move || {
        let Some(_scope) = weak.upgrade() else { return };
        let Some(body) = doc.body() else { return };
        let sheet = ed.sheet.get();
        let result = ed
            .book
            .with(|book| syntra_print::worksheet_pages(book.serialize_raw(), sheet));
        match result {
            Ok(pages) => root.set_inner_html(&pages),
            Err(error) => {
                root.set_text_content(Some(&error));
                ed.status.revise(|value| *value = error);
            }
        }
        let _ = body.append_child(&target);
    });
    let target = host.clone();
    let after = Closure::<dyn FnMut()>::new(move || {
        target.remove();
        if let Some(root) = target.shadow_root() {
            root.set_text_content(None);
        }
    });
    let _ = window.add_event_listener_with_callback("beforeprint", before.as_ref().unchecked_ref());
    let _ = window.add_event_listener_with_callback("afterprint", after.as_ref().unchecked_ref());
    let _ = scope.on_cleanup(move || {
        host.remove();
        let _ = window
            .remove_event_listener_with_callback("beforeprint", before.as_ref().unchecked_ref());
        let _ = window
            .remove_event_listener_with_callback("afterprint", after.as_ref().unchecked_ref());
    });
}
