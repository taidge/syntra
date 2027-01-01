//! Only typed font/style declarations cross the package boundary. Never replay imported XML.
use super::{
    BTreeMap, DocumentFonts, HashSet, ImportStyles, NamedStyle, TextRun, Typeface, Typography,
    WriterDocument, WriterStyles, escape_xml,
};
use std::fmt::Write;
use syntra_doc_engine::writer::{Faces, Heading, ProfessionalLayout};

impl ImportStyles {
    pub(super) fn into_sheet(self, mut used: HashSet<String>) -> Option<Box<WriterStyles>> {
        used.extend(self.paragraph_default.iter().cloned());
        let mut named = BTreeMap::new();
        for leaf in used {
            let mut next = Some(leaf);
            for _ in 0..32 {
                let Some(id) = next else { break };
                if named.contains_key(&id) {
                    break;
                }
                let Some(style) = self.definitions.get(&id) else {
                    break;
                };
                if !matches!(
                    style.kind.as_deref(),
                    Some("character" | "paragraph") | None
                ) {
                    break;
                }
                next = style.based_on.clone();
                named.insert(
                    id,
                    NamedStyle {
                        character: style.kind.as_deref() == Some("character"),
                        bidi: style.paragraph.direction.map(|d| d.rtl),
                        name: style.name.clone(),
                        parent: next.clone(),
                        typography: style.run.typography.clone(),
                    },
                );
            }
        }
        let defaults = self.defaults.run.typography;
        let default_bidi = self.defaults.paragraph.direction.map(|d| d.rtl);
        if defaults == Typography::default()
            && default_bidi.is_none()
            && named.is_empty()
            && self.theme.charsets.is_empty()
            && self.theme.scheme.major.is_empty()
            && self.theme.scheme.minor.is_empty()
        {
            return None;
        }
        Some(Box::new(WriterStyles {
            default_bidi,
            defaults,
            default_paragraph: self.paragraph_default,
            named,
            theme: self.theme.scheme,
            font_charsets: self.theme.charsets,
        }))
    }
}

fn lang(latin: Option<&str>, east: Option<&str>, bidi: Option<&str>, tag: &str) -> String {
    let mut attrs = String::new();
    for (slot, value) in [("val", latin), ("eastAsia", east), ("bidi", bidi)] {
        if let Some(value) = value {
            write!(attrs, r#" w:{slot}="{}""#, escape_xml(value)).unwrap();
        }
    }
    if attrs.is_empty() {
        String::new()
    } else {
        format!("<w:{tag}{attrs}/>")
    }
}

pub(super) fn theme_languages(p: &ProfessionalLayout) -> String {
    let Some(styles) = p.styles.as_ref() else {
        return String::new();
    };
    let scheme = &styles.theme;
    lang(
        scheme.language.as_deref(),
        scheme.east_asia_language.as_deref(),
        scheme.bidi_language.as_deref(),
        "themeFontLang",
    )
}

pub(super) fn language_xml(t: &Typography) -> String {
    lang(
        t.language.as_deref(),
        t.east_asia_language.as_deref(),
        t.bidi_language.as_deref(),
        "lang",
    )
}

pub(super) fn flag(xml: &mut String, key: &str, value: Option<bool>) {
    if let Some(value) = value {
        let attr = if value { "" } else { r#" w:val="0""# };
        write!(xml, "<w:{key}{attr}/>").unwrap();
    }
}

pub(super) fn write_faces(xml: &mut String, t: &Typography) {
    let mut attrs = String::new();
    for (plain, themed, slot) in [
        ("ascii", "asciiTheme", &t.ascii),
        ("hAnsi", "hAnsiTheme", &t.high_ansi),
        ("eastAsia", "eastAsiaTheme", &t.east_asia),
        ("cs", "cstheme", &t.complex),
    ] {
        let (key, value) = match slot {
            Some(Typeface::Named(v)) => (plain, v),
            Some(Typeface::Theme(v)) => (themed, v),
            None => continue,
        };
        write!(attrs, r#" w:{key}="{}""#, escape_xml(value)).unwrap();
    }
    if let Some(hint) = t.east_asia_hint {
        write!(
            attrs,
            r#" w:hint="{}""#,
            if hint { "eastAsia" } else { "default" }
        )
        .unwrap();
    }
    if !attrs.is_empty() {
        write!(xml, "<w:rFonts{attrs}/>").unwrap();
    }
    for (key, value) in [
        ("b", t.bold),
        ("bCs", t.complex_bold),
        ("i", t.italic),
        ("iCs", t.complex_italic),
    ] {
        flag(xml, key, value);
    }
}

pub(super) fn write_sizes(xml: &mut String, t: &Typography) {
    for (key, size) in [("sz", t.size), ("szCs", t.complex_size)] {
        if let Some(size) = size {
            write!(xml, r#"<w:{key} w:val="{}"/>"#, (size * 2.).round() as u32).unwrap();
        }
    }
}

// The run owns its effective weight. A synthesized bold style would turn
// plain runs bold after the first save, including unresolved HeadingN styles.
fn builtin_headings() -> impl Iterator<Item = (String, NamedStyle)> {
    Heading::SIZES_PT.into_iter().enumerate().map(|(i, size)| {
        let level = i + 1;
        (
            format!("Heading{level}"),
            NamedStyle {
                name: format!("heading {level}"),
                typography: Typography {
                    size: Some(size.into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
    })
}

pub(super) fn xml(doc: &WriterDocument) -> String {
    let p = &doc.professional;
    let empty = WriterStyles::default();
    let sheet = p.styles.as_deref().unwrap_or(&empty);
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    );
    let lang = lang(
        p.language.as_deref(),
        p.east_asia_language.as_deref(),
        sheet.defaults.bidi_language.as_deref(),
        "lang",
    );
    if !lang.is_empty() || sheet.defaults != Typography::default() || sheet.default_bidi.is_some() {
        xml.push_str("<w:docDefaults><w:rPrDefault><w:rPr>");
        write_faces(&mut xml, &sheet.defaults);
        write_sizes(&mut xml, &sheet.defaults);
        xml.push_str(&lang);
        xml.push_str("</w:rPr></w:rPrDefault>");
        if sheet.default_bidi.is_some() {
            write!(
                xml,
                "<w:pPrDefault><w:pPr>{}</w:pPr></w:pPrDefault>",
                super::bidi_xml(sheet.default_bidi)
            )
            .unwrap();
        }
        xml.push_str("</w:docDefaults>");
    }
    let default = sheet
        .default_paragraph
        .as_deref()
        .filter(|k| sheet.named.contains_key(*k))
        .unwrap_or("Normal");
    let mut emit = |id: &str, style: &NamedStyle| {
        let kind = if style.character {
            "character"
        } else {
            "paragraph"
        };
        let d = if default == id {
            r#" w:default="1""#
        } else {
            ""
        };
        let name = if style.name.is_empty() {
            id
        } else {
            &style.name
        };
        write!(
            xml,
            r#"<w:style w:type="{kind}" w:styleId="{}"{d}><w:name w:val="{}"/>"#,
            escape_xml(id),
            escape_xml(name)
        )
        .unwrap();
        if let Some(parent) = style
            .parent
            .as_ref()
            .filter(|p| sheet.named.contains_key(*p))
        {
            write!(xml, r#"<w:basedOn w:val="{}"/>"#, escape_xml(parent)).unwrap();
        }
        let heading = id
            .strip_prefix("Heading")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|n| (1..=6).contains(n));
        if !style.character && (heading.is_some() || style.bidi.is_some()) {
            xml.push_str("<w:pPr>");
            if heading.is_some() {
                xml.push_str("<w:keepNext/>");
            }
            xml.push_str(super::bidi_xml(style.bidi));
            if let Some(level) = heading {
                write!(xml, r#"<w:outlineLvl w:val="{}"/>"#, level - 1).unwrap();
            }
            xml.push_str("</w:pPr>");
        }
        if style.typography != Typography::default() {
            xml.push_str("<w:rPr>");
            write_faces(&mut xml, &style.typography);
            write_sizes(&mut xml, &style.typography);
            xml.push_str(&language_xml(&style.typography));
            xml.push_str("</w:rPr>");
        }
        xml.push_str("</w:style>");
    };
    let mut builtins = BTreeMap::new();
    builtins.insert("Normal".to_owned(), NamedStyle::default());
    builtins.insert(
        "ListParagraph".to_owned(),
        NamedStyle {
            name: "List Paragraph".into(),
            ..Default::default()
        },
    );
    builtins.extend(builtin_headings());
    let definitions: BTreeMap<_, _> = builtins.iter().chain(&sheet.named).collect();
    for (id, style) in definitions {
        emit(id, style);
    }
    xml.push_str("</w:styles>");
    xml
}

#[derive(Default)]
pub(super) struct Export {
    theme: DocumentFonts,
    defaults: Typography,
    resolved: BTreeMap<String, Typography>,
}

impl Export {
    pub(super) fn new(doc: &WriterDocument) -> Result<Self, String> {
        let Some(sheet) = doc.professional.styles.as_deref() else {
            return Ok(Self::default());
        };
        let mut result = Self {
            theme: DocumentFonts::new(sheet.theme.clone(), sheet.font_charsets.clone()),
            defaults: sheet.defaults.clone(),
            // Retain inherited document sizes when the emitted heading would
            // otherwise override them. Explicit named styles win below.
            resolved: builtin_headings()
                .map(|(id, style)| (id, style.typography))
                .collect(),
        };
        for id in sheet.named.keys() {
            let mut chain = Vec::new();
            let mut next = Some(id);
            while let Some(ancestor) = next.and_then(|key| sheet.named.get(key)) {
                if chain.len() >= 32 {
                    return Err(format!("DOCX style cycle or excessive depth at {id}"));
                }
                chain.push(&ancestor.typography);
                next = ancestor.parent.as_ref();
            }
            let mut t = Typography::default();
            for item in chain.into_iter().rev() {
                t.overlay(item);
            }
            result.resolved.insert(id.clone(), t);
        }
        if let Some(default) = sheet
            .default_paragraph
            .as_ref()
            .and_then(|k| result.resolved.get(k))
        {
            result.defaults.overlay(default);
        }
        Ok(result)
    }

    pub(super) fn has_theme(&self) -> bool {
        !self.theme.scheme.major.is_empty() || !self.theme.scheme.minor.is_empty()
    }

    pub(super) fn theme_xml(&self) -> String {
        let mut fonts = String::new();
        for (name, faces) in [
            ("major", &self.theme.scheme.major),
            ("minor", &self.theme.scheme.minor),
        ] {
            write!(fonts, "<a:{name}Font>").unwrap();
            for slot in ["latin", "ea", "cs"] {
                let face = faces.get(slot).map_or("", String::as_str);
                write!(fonts, r#"<a:{slot} typeface="{}"/>"#, escape_xml(face)).unwrap();
            }
            for (script, face) in faces {
                if script.len() == 4 && script.bytes().all(|b| b.is_ascii_alphabetic()) {
                    write!(
                        fonts,
                        r#"<a:font script="{script}" typeface="{}"/>"#,
                        escape_xml(face)
                    )
                    .unwrap();
                }
            }
            write!(fonts, "</a:{name}Font>").unwrap();
        }
        let mut palette = String::new();
        for (key, rgb) in syntra_doc_engine::slides::THEME_SLOTS.into_iter().zip([
            "000000", "FFFFFF", "1F497D", "EEECE1", "4F81BD", "C0504D", "9BBB59", "8064A2",
            "4BACC6", "F79646", "0000FF", "800080",
        ]) {
            write!(palette, r#"<a:{key}><a:srgbClr val="{rgb}"/></a:{key}>"#).unwrap();
        }
        crate::drawing_theme::xml("Writer", &palette, &fonts)
    }

    pub(super) fn paragraph<'a>(
        &self,
        format: Option<&'a super::ParagraphFormat>,
    ) -> Option<&'a str> {
        format?
            .style_id
            .as_deref()
            .filter(|id| self.resolved.contains_key(*id))
    }

    pub(super) fn attributes(&self, paragraph: Option<&str>, run: &TextRun) -> Attributes {
        let mut inherited = self.defaults.clone();
        let character = run
            .style
            .as_ref()
            .and_then(|s| s.character.as_deref())
            .filter(|id| self.resolved.contains_key(*id));
        for id in [paragraph, character].into_iter().flatten() {
            if let Some(style) = self.resolved.get(id) {
                inherited.overlay(style);
            }
        }
        let mut direct = run
            .style
            .as_ref()
            .map(|s| s.direct.clone())
            .unwrap_or_default();
        let mut cascade = inherited.clone();
        cascade.overlay(&direct);
        let cs = run.rtl || run.complex_script;
        let fonts = Faces::new(&cascade, &self.theme);
        let first = run.text.chars().next().unwrap_or_default() as u32;
        let selected = if cs {
            fonts.complex
        } else {
            fonts.select(first)
        };
        if run.font_family.as_deref() != selected.and_then(|f| self.theme.name(f)) {
            let explicit = run.font_family.clone().map(Typeface::Named);
            direct.ascii = explicit.clone();
            direct.high_ansi = explicit.clone();
            direct.east_asia = explicit.clone();
            direct.complex = explicit;
        } else if !cs && selected != fonts.latin && selected == fonts.other && !run.text.is_ascii()
        {
            // Readers which collapse Latin and high ANSI still need the
            // selected family. Keep the high ANSI slot inherited.
            direct.ascii = selected.cloned();
        }
        let delta = |old: Option<bool>, local: Option<bool>, now: bool| {
            (local.is_some() || old.unwrap_or(false) != now).then_some(now)
        };
        if cs {
            direct.complex_bold = delta(inherited.complex_bold, direct.complex_bold, run.bold);
            direct.complex_italic =
                delta(inherited.complex_italic, direct.complex_italic, run.italic);
            if direct.complex_size.is_some()
                || run.font_size != inherited.complex_size.or(inherited.size)
            {
                direct.complex_size = run.font_size;
            }
            // Readers may select Latin metrics for numbers in a complex run.
            direct.bold = delta(inherited.bold, None, run.bold);
            direct.italic = delta(inherited.italic, None, run.italic);
            direct.size = run.font_size;
            if run.text.is_ascii() && direct.complex.is_some() {
                direct.ascii = direct.complex.clone();
            }
        } else {
            direct.bold = delta(inherited.bold, direct.bold, run.bold);
            direct.italic = delta(inherited.italic, direct.italic, run.italic);
            if direct.size.is_some() || run.font_size != inherited.size {
                direct.size = run.font_size;
            }
        }
        Attributes {
            character: character.map(str::to_owned),
            direct,
        }
    }
}

#[derive(Default)]
pub(super) struct Attributes {
    character: Option<String>,
    direct: Typography,
}
impl Attributes {
    pub(super) fn empty(&self) -> bool {
        self.character.is_none() && self.direct == Typography::default()
    }
    pub(super) fn faces(&self, xml: &mut String) {
        if let Some(style) = &self.character {
            write!(xml, r#"<w:rStyle w:val="{}"/>"#, escape_xml(style)).unwrap();
        }
        write_faces(xml, &self.direct);
    }
    pub(super) fn language(&self, xml: &mut String) {
        xml.push_str(&language_xml(&self.direct));
    }
    pub(super) fn sizes(&self, xml: &mut String) {
        write_sizes(xml, &self.direct);
    }
}
