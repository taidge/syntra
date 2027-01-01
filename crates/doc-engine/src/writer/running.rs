//! Running paragraphs keep formatting outside the field expression tree.
use super::*;
use std::fmt::Write;

/// A missing part inherits. An explicitly empty part clears the inherited one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunningText {
    pub paragraphs: Vec<RunningParagraph>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunningParagraph {
    pub runs: Vec<RunningSpan>,
    pub format: ParagraphFormat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunningSpan {
    pub value: FieldRun,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Box<RunningStyle>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunningStyle {
    pub typography: Typography,
    pub rtl: Option<bool>,
    pub complex_script: Option<bool>,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<String>,
}

impl From<FieldRun> for RunningSpan {
    fn from(value: FieldRun) -> Self {
        Self { value, style: None }
    }
}

impl From<&str> for RunningText {
    fn from(text: &str) -> Self {
        let mut line = RunningParagraph::default();
        if !text.is_empty() {
            line.runs.push(FieldRun::Text(text.to_owned()).into());
        }
        Self {
            paragraphs: vec![line],
        }
    }
}

impl RunningStyle {
    fn complex(&self) -> bool {
        self.rtl == Some(true) || self.complex_script == Some(true)
    }
    pub fn css(&self, font: Option<&str>) -> String {
        let (bold, italic, size) = self.typography.metrics(self.complex());
        let mut css = String::new();
        if bold {
            css.push_str("font-weight:bold;");
        }
        if italic {
            css.push_str("font-style:italic;");
        }
        if self.underline || self.strike {
            css.push_str("text-decoration:");
            if self.underline {
                css.push_str(" underline");
            }
            if self.strike {
                css.push_str(" line-through");
            }
            css.push(';');
        }
        if let Some(pt) = size.filter(|v| (1.0..=819.).contains(v)) {
            write!(css, "font-size:{pt}pt;").unwrap();
        }
        if self.rtl == Some(true) {
            css.push_str("direction:rtl;unicode-bidi:isolate;");
        }
        if let Some(color) = &self.color
            && color.len() == 6
            && color.bytes().all(|b| b.is_ascii_hexdigit())
        {
            write!(css, "color:#{color};").unwrap();
        }
        if let Some(font) = font
            && !font.is_empty()
            && font.len() <= 256
        {
            css.push_str("font-family:'");
            for c in font.chars() {
                if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                    css.push(c)
                } else {
                    write!(css, "\\{:x} ", c as u32).unwrap();
                }
            }
            css.push_str("','Office CJK',sans-serif;");
        }
        css
    }
}

impl SectionLayout {
    pub fn running_position(&self, edge: usize) -> String {
        let (distance, side, start) = if edge == 0 {
            (self.header_distance_twips, "top", "start")
        } else {
            (self.footer_distance_twips, "bottom", "end")
        };
        distance.map_or_else(String::new,|n|format!("box-sizing:border-box;vertical-align:{side};justify-content:flex-{start};padding-{side}:{}pt;",f64::from(n)/20.))
    }
}

impl RunningParagraph {
    pub fn alignment(&self, edge: usize) -> Alignment {
        self.format.alignment.unwrap_or(if edge == 0 {
            Alignment::Left
        } else {
            Alignment::Center
        })
    }

    pub fn spacing(&self) -> Spacing {
        self.format.spacing.unwrap_or(Spacing {
            before: 0.,
            after: 0.,
            line_height: 1.,
        })
    }

    pub fn spans(
        &self,
        fonts: &DocumentFonts,
        counters: PageCounters<'_>,
    ) -> Vec<(String, String)> {
        let mut spans = Vec::new();
        for r in &self.runs {
            let text = counters.render(&r.value, None);
            if let Some(style) = &r.style {
                fonts.segments(&style.typography, style.complex(), text, |part, font| {
                    spans.push((part, style.css(font)));
                });
            } else {
                spans.push((text, String::new()));
            }
        }
        spans
    }
}

impl RunningText {
    pub fn with_page_number(text: &str) -> Self {
        let mut value = Self::from(text);
        value.paragraphs[0].runs.push(
            FieldRun::Field {
                kind: PageField::Page,
                format: None,
            }
            .into(),
        );
        value
    }

    pub fn plain(&self) -> Option<&RunningParagraph> {
        let [line] = self.paragraphs.as_slice() else {
            return None;
        };
        let f = &line.format;
        let spacing = line.spacing();
        (spacing.before == 0.
            && spacing.after == 0.
            && spacing.line_height == 1.
            && f.line_height_pt.is_none()
            && f.start_indent_pt.unwrap_or_default() == 0.
            && f.end_indent_pt.unwrap_or_default() == 0.
            && f.start_indent_chars.is_none()
            && f.end_indent_chars.is_none()
            && f.first_line_indent_pt.is_none()
            && f.first_line_indent_chars.is_none()
            && f.direction.is_none()
            && f.tabs.is_empty()
            && line.runs.iter().all(|r| {
                r.style.is_none()
                    && !matches!(&r.value, FieldRun::Text(t) if t.contains(['\t','\n']))
            }))
        .then_some(line)
    }

    pub fn render(&self, counters: PageCounters<'_>) -> String {
        let mut text = String::new();
        for (i, p) in self.paragraphs.iter().enumerate() {
            if i != 0 {
                text.push('\n');
            }
            for r in &p.runs {
                text.push_str(&counters.render(&r.value, None));
            }
        }
        text
    }
}
