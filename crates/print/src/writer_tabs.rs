use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use syntra_doc_engine::writer::{ParagraphFormat, TextFlow, TextRun, WriterDocument};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/src/writer_tabs.js")]
extern "C" {
    #[wasm_bindgen(js_name = writerTabs)]
    fn layout_tabs(wrap: JsValue) -> JsValue;
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/src/writer_wrap.js")]
extern "C" {
    #[wasm_bindgen(js_name = writerWrap)]
    fn writer_wrap() -> JsValue;
}

#[cfg(target_arch = "wasm32")]
pub fn writer_tabs() -> JsValue {
    layout_tabs(writer_wrap())
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/src/writer_columns.js")]
extern "C" {
    #[wasm_bindgen(js_name = writerColumns)]
    pub fn writer_columns() -> JsValue;
}

pub fn rotation_attribute(flow: Option<TextFlow>) -> &'static str {
    if flow == Some(TextFlow::HorizontalRotated) {
        " data-writer-rotate"
    } else {
        ""
    }
}

pub fn tab_attributes(runs: &[TextRun], format: Option<&ParagraphFormat>) -> String {
    let stops = format.map(|p| p.tabs.as_slice()).unwrap_or_default();
    // Bar tabs and implicit decimal stops can apply without literal tabs.
    if !stops
        .iter()
        .any(|t| matches!(t.kind.as_str(), "decimal" | "bar"))
        && !runs.iter().any(|run| run.text.contains('\t'))
    {
        return String::new();
    }
    let json = serde_json::to_string(stops).unwrap();
    format!(r#" data-writer-tabs="{}""#, super::escape(&json))
}

fn has_wrap(body: &str) -> bool {
    body.contains("--writer-wrap:")
        || body.contains("--writer-float:avoid")
        || body.contains("--writer-float-line:")
}

// Only this fixed resource is executable. Keep all document values in
// escaped attributes. HTML normalizes CRLF before checking a script hash.
fn script(body: &str) -> String {
    let wrap = if has_wrap(body) {
        include_str!("writer_wrap.js")
    } else {
        ""
    };
    let columns = if has_columns(body) {
        include_str!("writer_columns.js")
    } else {
        ""
    };
    let lines = if body.contains(" data-writer-measure-lines") {
        include_str!("writer_body_lines.js")
    } else {
        ""
    };
    let module = include_str!("writer_tabs.js");
    let init = r#"
const options = document.querySelector('script[data-writer-default-tab]').dataset;
const wrap = typeof writerWrap === 'function' ? writerWrap() : null;
const layout = writerTabs(wrap);
const flow = typeof writerColumns === 'function' ? writerColumns() : null;
const positionTabs = () => layout(document, Number(options.writerDefaultTab));
const refresh = flow ? () => flow(document, positionTabs, wrap?.track) : positionTabs;
refresh();
document.fonts.ready.then(refresh);
window.addEventListener('resize', refresh);
window.addEventListener('beforeprint', refresh);"#;
    format!("{module}{wrap}{columns}{init}{lines}").replace("\r\n", "\n")
}

fn has_columns(body: &str) -> bool {
    body.contains(" data-writer-column-flow")
        || body.contains(" data-writer-balance=")
        || body.contains(" data-writer-columns ")
}

pub fn append_writer_tabs(doc: &WriterDocument, body: &mut String) {
    if has_columns(body)
        || body.contains(" data-writer-measure-lines")
        || has_wrap(body)
        || body.contains(" data-writer-rotate")
        || body.contains(" data-writer-tabs=\"")
    {
        write!(
            body,
            r#"<script data-writer-default-tab="{}" type="module">{}</script>"#,
            doc.professional.default_tab_twips.unwrap_or(720),
            script(body)
        )
        .unwrap();
    }
}

pub(super) fn policy(body: &str) -> String {
    if !body.contains("<script data-writer-default-tab=") {
        return String::new();
    }
    let hash = STANDARD.encode(Sha256::digest(script(body)));
    format!(" script-src 'sha256-{hash}';")
}
