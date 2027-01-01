//! Resolve script-specific faces for imported text and live page fields.
use super::{FontCharset, FontScheme, Typeface, Typography};
use std::collections::{BTreeMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;

fn chinese_charset(value: &FontCharset) -> bool {
    match value {
        FontCharset::Windows(code) => matches!(*code, 0x86 | 0x88),
        FontCharset::Iana(name) => matches!(
            name.trim().to_ascii_lowercase().as_str(),
            "gb2312"
                | "csgb2312"
                | "gbk"
                | "cp936"
                | "ms936"
                | "windows-936"
                | "csgbk"
                | "big5"
                | "csbig5"
        ),
    }
}

#[derive(Default)]
pub struct DocumentFonts {
    pub charsets: BTreeMap<String, FontCharset>,
    chinese_faces: HashSet<String>,
    pub scheme: FontScheme,
    east: &'static str,
    bidi: Option<&'static str>,
}
impl DocumentFonts {
    pub fn new(scheme: FontScheme, charsets: BTreeMap<String, FontCharset>) -> Self {
        let chinese_faces = charsets
            .iter()
            .filter(|(_, value)| chinese_charset(value))
            .map(|(name, _)| name.to_lowercase())
            .collect();
        let lang = scheme
            .east_asia_language
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let language = scheme
            .bidi_language
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        let bidi = match language.split('-').next() {
            Some("ar" | "ur" | "fa" | "ps") => Some("Arab"),
            Some("he" | "yi") => Some("Hebr"),
            Some("hi" | "mr" | "ne") => Some("Deva"),
            Some("th") => Some("Thai"),
            _ => None,
        };
        let east = if lang.starts_with("ja") {
            "Jpan"
        } else if lang.starts_with("ko") {
            "Hang"
        } else if lang.starts_with("zh-tw")
            || lang.starts_with("zh-hk")
            || lang.starts_with("zh-mo")
            || lang.starts_with("zh-hant")
        {
            "Hant"
        } else {
            "Hans"
        };
        Self {
            scheme,
            east,
            bidi,
            charsets,
            chinese_faces,
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        let (group, slot) = if let Some(slot) = key.strip_prefix("major") {
            (&self.scheme.major, slot)
        } else {
            (&self.scheme.minor, key.strip_prefix("minor")?)
        };
        match slot {
            "Ascii" | "HAnsi" => group.get("latin"),
            "EastAsia" => group.get(self.east).or_else(|| group.get("ea")),
            "Bidi" => self
                .bidi
                .and_then(|s| group.get(s))
                .or_else(|| group.get("cs")),
            _ => None,
        }
        .map(String::as_str)
    }
    pub fn name<'a>(&'a self, face: &'a Typeface) -> Option<&'a str> {
        match face {
            Typeface::Theme(key) => self.get(key),
            Typeface::Named(name) => Some(name),
        }
    }
    pub fn latin(&self, format: &Typography) -> Option<String> {
        format
            .ascii
            .as_ref()
            .or(format.high_ansi.as_ref())
            .or(format.east_asia.as_ref())
            .and_then(|f| self.name(f))
            .map(str::to_owned)
    }
}

fn hints(t: &Typography) -> (bool, bool) {
    let hinted = t.east_asia_hint == Some(true);
    let chinese = hinted
        && t.east_asia_language
            .as_deref()
            .or(t.language.as_deref())
            .and_then(|lang| lang.split('-').next())
            .is_some_and(|lang| lang.eq_ignore_ascii_case("zh"));
    (hinted, chinese)
}

pub struct Faces<'a> {
    hinted: bool,
    chinese: bool,
    extended_latin: bool,
    pub latin: Option<&'a Typeface>,
    pub other: Option<&'a Typeface>,
    pub cjk: Option<&'a Typeface>,
    pub complex: Option<&'a Typeface>,
}

impl<'a> Faces<'a> {
    pub fn new(style: &'a Typography, theme: &DocumentFonts) -> Self {
        let latin = style
            .ascii
            .as_ref()
            .or(style.high_ansi.as_ref())
            .or(style.east_asia.as_ref());
        let other = style.high_ansi.as_ref().or(latin);
        let mut cjk = style.east_asia.as_ref().or(latin);
        if latin == other && cjk.and_then(|f| theme.name(f)) == Some("Times New Roman") {
            cjk = latin;
        }
        let (hinted, chinese) = hints(style);
        // MS-OI29500 rFonts. The charset exception is confined to Latin
        // Extended A/B and IPA. It does not imply a Chinese language tag.
        let extended_latin = chinese
            || (hinted
                && !theme.chinese_faces.is_empty()
                && style
                    .east_asia
                    .as_ref()
                    .and_then(|f| theme.name(f))
                    .is_some_and(|name| theme.chinese_faces.contains(&name.to_lowercase())));
        Self {
            hinted,
            chinese,
            extended_latin,
            latin,
            other,
            cjk,
            complex: style.complex.as_ref().or(latin),
        }
    }
    fn uniform(&self) -> bool {
        self.latin == self.other && self.latin == self.cjk
    }
    pub fn select(&self, code: u32) -> Option<&'a Typeface> {
        let Self {
            latin,
            other,
            cjk,
            hinted,
            chinese,
            extended_latin,
            ..
        } = *self;
        match code {
            0..=0x7f | 0x590..=0x7bf | 0xfb1d..=0xfdff | 0xfe70..=0xfefe => latin,
            0x1100..=0x11ff
            | 0x2f00..=0x2fdf
            | 0x2ff0..=0xa4cf
            | 0xac00..=0xd7af
            | 0xf900..=0xfaff
            | 0xfe30..=0xfe6f
            | 0xff00..=0xffef
            | 0x10000.. => cjk,
            0xa1
            | 0xa4
            | 0xa7..=0xa8
            | 0xaa
            | 0xad
            | 0xaf..=0xb4
            | 0xb6..=0xba
            | 0xbc..=0xbf
            | 0xd7
            | 0xf7
            | 0x2b0..=0x3cf
            | 0x400..=0x4ff
            | 0x2000..=0x27bf
            | 0x2e80..=0x2eff
            | 0xe000..=0xf8ff
            | 0xfb00..=0xfb1c
                if hinted =>
            {
                cjk
            }
            0x100..=0x2af if extended_latin => cjk,
            0xe0..=0xe1
            | 0xe8..=0xea
            | 0xec..=0xed
            | 0xf2..=0xf3
            | 0xf9..=0xfa
            | 0xfc
            | 0x1e00..=0x1eff
                if chinese =>
            {
                cjk
            }
            _ => other,
        }
    }
}

impl Typography {
    pub fn metrics(&self, complex: bool) -> (bool, bool, Option<f32>) {
        let (bold, italic, size) = if complex {
            (
                self.complex_bold,
                self.complex_italic,
                self.complex_size.or(self.size),
            )
        } else {
            (self.bold, self.italic, self.size)
        };
        (bold.unwrap_or(false), italic.unwrap_or(false), size)
    }

    pub fn heap_bytes(&self) -> usize {
        [
            &self.language,
            &self.east_asia_language,
            &self.bidi_language,
        ]
        .into_iter()
        .flatten()
        .map(String::len)
        .sum::<usize>()
            + [&self.ascii, &self.high_ansi, &self.east_asia, &self.complex]
                .into_iter()
                .flatten()
                .map(|f| match f {
                    Typeface::Named(n) | Typeface::Theme(n) => n.len(),
                })
                .sum::<usize>()
    }
}

impl DocumentFonts {
    // Keep combining marks and variation selectors in the base glyph's font.
    // Group adjacent graphemes before allocating any styled text.
    pub fn segments(
        &self,
        format: &Typography,
        complex: bool,
        text: String,
        mut emit: impl FnMut(String, Option<&str>),
    ) {
        let faces = Faces::new(format, self);
        if complex || text.is_ascii() || faces.uniform() {
            let face = if complex { faces.complex } else { faces.latin };
            emit(text, face.and_then(|f| self.name(f)));
            return;
        }
        let mut start = 0;
        let mut current = None;
        for (index, cluster) in text.grapheme_indices(true) {
            let code = cluster.chars().next().unwrap() as u32;
            let font = faces.select(code).and_then(|f| self.name(f));
            if index > 0 && current != font {
                emit(text[start..index].to_owned(), current);
                start = index;
            }
            current = font;
        }
        emit(
            if start == 0 {
                text
            } else {
                text[start..].to_owned()
            },
            current,
        );
    }
}
