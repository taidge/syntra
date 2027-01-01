//! Font declarations remain independent of the resolved text used for editing.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Typeface {
    Named(String),
    Theme(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Typography {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east_asia_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bidi_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ascii: Option<Typeface>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high_ansi: Option<Typeface>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east_asia: Option<Typeface>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex: Option<Typeface>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east_asia_hint: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex_bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex_italic: Option<bool>,
}

impl Typography {
    pub fn overlay(&mut self, other: &Self) {
        macro_rules! merge { ($($field:ident),*) => { $(if other.$field.is_some() { self.$field = other.$field.clone(); })* }; }
        merge!(
            language,
            east_asia_language,
            bidi_language,
            ascii,
            high_ansi,
            east_asia,
            complex,
            east_asia_hint,
            size,
            complex_size,
            bold,
            italic,
            complex_bold,
            complex_italic
        );
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InlineStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character: Option<String>,
    pub direct: Typography,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NamedStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bidi: Option<bool>,
    pub character: bool,
    pub name: String,
    pub parent: Option<String>,
    pub typography: Typography,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FontScheme {
    pub major: BTreeMap<String, String>,
    pub minor: BTreeMap<String, String>,
    pub language: Option<String>,
    pub east_asia_language: Option<String>,
    pub bidi_language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum FontCharset {
    Windows(u8),
    Iana(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WriterStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_bidi: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub font_charsets: BTreeMap<String, FontCharset>,
    pub defaults: Typography,
    pub default_paragraph: Option<String>,
    pub named: BTreeMap<String, NamedStyle>,
    pub theme: FontScheme,
}
