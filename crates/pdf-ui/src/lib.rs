//! Glory reader surface. The host supplies its controls, backing pixels and
//! gestures. Every renderer shares the same normalized selection coordinates.
use glory::prelude::*;
use glory::style::{Length, Style};
use glory::ui::IntoChildren;
use serde::Deserialize;

pub const TEXT_LAYOUT: &str = include_str!("../text-layer.js");
pub const TEXT_CSS: &str = include_str!("../text-layer.css");

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Line {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub angle: f64,
}
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub struct PageText {
    pub width: f64,
    pub height: f64,
    pub runs: Vec<Line>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PageText {
    /// For a native renderer use the original page geometry even if the host
    /// downsamples the backing bitmap or replaces a zoomed region.
    pub fn from_page(page: &syntra_pdf_core::hayro::hayro_syntax::page::Page<'_>) -> Self {
        let (width, height) = page.render_dimensions();
        let layout = syntra_pdf_core::layout(page);
        Self {
            width: width.into(),
            height: height.into(),
            runs: layout
                .runs
                .into_iter()
                .map(|r| Line {
                    text: r.text,
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                    angle: r.angle,
                })
                .collect(),
        }
    }
}

pub fn reader(
    class: impl Into<String>,
    toolbar: impl IntoChildren + 'static,
    workspace: impl IntoChildren + 'static,
) -> impl Widget {
    col().class(class.into()).fill(toolbar).fill(workspace)
}

pub fn page(
    class: &'static str,
    base: impl IntoChildren + 'static,
    lines: Cage<PageText>,
    overlay: impl IntoChildren + 'static,
) -> impl Widget {
    col()
        .class(format!("{class} pdf-text-page"))
        .fill(base)
        .fill(
            view().class("textLayer").fill(
                each(lines.map(|p| {
                    p.runs
                        .iter()
                        .enumerate()
                        .map(|(i, r)| (i, r.clone(), p.width, p.height))
                        .collect::<Vec<_>>()
                }))
                .key(|r| r.0)
                .children(move |item| {
                    let line = item.value;
                    view()
                        .class("pdf-text-box")
                        .style(line.map(|(_, r, w, h)| {
                            let x = |v| Length::Percent(100. * v / w);
                            let y = |v| Length::Percent(100. * v / h);
                            Style::new()
                                .left(x(r.x))
                                .top(y(r.y))
                                .width(x(r.width))
                                .height(y(r.height))
                        }))
                        .fill(
                            text()
                                .class(line.map(|v| format!("pdf-text-run angle-{}", v.1.angle)))
                                .selectable(true)
                                .content(line.map(|v| v.1.text.clone())),
                        )
                }),
            ),
        )
        .fill(overlay)
}
