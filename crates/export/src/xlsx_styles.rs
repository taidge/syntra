//! OOXML style table. Deduplicate whole formats.
use super::{XlsxExportStats, differential_format_xml, escape_xml};
use std::collections::BTreeMap;
use syntra_doc_engine::calc::{
    Border, BorderStyle, CellFormat, ColorFilter, FilterRule, VAlign, Workbook,
};

// SpreadsheetML widths use the maximum digit width of the Normal font.
// SimSun's Latin digits occupy half an em, rounded to device pixels.
pub(super) fn digit_width(workbook: &Workbook) -> f64 {
    if let Some(font) = &workbook.metadata.normal_font
        && (font.family.eq_ignore_ascii_case("SimSun")
            || font.family.eq_ignore_ascii_case("NSimSun")
            || matches!(font.family.as_str(), "宋体" | "新宋体"))
    {
        return ((f64::from(font.points) * 96. / 72.).round() / 2.)
            .round()
            .max(1.);
    }
    7.
}

fn color_xml_dxf(color: ColorFilter) -> String {
    let Some([r, g, b]) = color.rgb else {
        return if color.font {
            r#"<dxf><font><color auto="1"/></font></dxf>"#
        } else {
            r#"<dxf><fill><patternFill patternType="none"/></fill></dxf>"#
        }
        .into();
    };
    // Calc resolves the criterion from the solid swatch even for font filters.
    // The filter's cellColor flag alone selects which cell property to test.
    let hex = format!("#{r:02X}{g:02X}{b:02X}");
    differential_format_xml(&CellFormat {
        text_color: color.font.then(|| hex.clone()),
        bg_color: Some(hex),
        ..Default::default()
    })
}

pub(super) struct Styles {
    pub digit_width: f64,
    pub required: bool,
    formats: Vec<CellFormat>,
    indices: BTreeMap<String, usize>,
    differentials: BTreeMap<String, usize>,
}
impl Styles {
    pub(super) fn new(workbook: &Workbook, stats: &mut XlsxExportStats) -> Self {
        let plain = CellFormat::default();
        let mut unique = BTreeMap::new();
        for cell in workbook
            .sheets
            .iter()
            .flat_map(|sheet| sheet.cells.values())
        {
            stats.style_cell_visits += 1;
            if cell.format != plain {
                unique
                    .entry(serde_json::to_string(&cell.format).expect("format serializes"))
                    .or_insert(&cell.format);
            }
        }
        let mut indices = BTreeMap::new();
        let mut formats = Vec::with_capacity(unique.len());
        for (key, format) in unique {
            formats.push(format.clone());
            indices.insert(key, formats.len());
        }
        // Deduplicate the serialized DXFs shared by all sheets and filters.
        let mut differentials = BTreeMap::new();
        for sheet in &workbook.sheets {
            for cf in &sheet.conditional_formats {
                differentials.insert(differential_format_xml(&cf.format), 0);
            }
            if let Some(filter) = &sheet.auto_filter {
                for rule in filter.columns.values() {
                    if let FilterRule::Color(color) = rule {
                        differentials.insert(color_xml_dxf(*color), 0);
                    }
                }
            }
        }
        for (i, id) in differentials.values_mut().enumerate() {
            *id = i;
        }
        let required = !formats.is_empty()
            || workbook.metadata.normal_font.is_some()
            || !differentials.is_empty();
        Self {
            formats,
            indices,
            required,
            differentials,
            digit_width: digit_width(workbook),
        }
    }
    pub(super) fn conditional_id(&self, format: &CellFormat) -> usize {
        self.differentials[&differential_format_xml(format)]
    }
    pub(super) fn color_id(&self, color: ColorFilter) -> usize {
        self.differentials[&color_xml_dxf(color)]
    }
    pub(super) fn index(&self, format: &CellFormat) -> Option<usize> {
        if *format == CellFormat::default() {
            return None;
        }
        self.indices
            .get(&serde_json::to_string(format).expect("format serializes"))
            .copied()
    }
    pub(super) fn xml(&self, workbook: &Workbook) -> String {
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        );
        let formats = &self.formats;
        let numbered: Vec<_> = formats
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.localized_short_date)
            .filter_map(|(i, f)| f.number_format.as_ref().map(|code| (i, code)))
            .collect();
        xml.push_str(&format!("<numFmts count=\"{}\">", numbered.len()));
        for (i, code) in &numbered {
            xml.push_str(&format!(
                "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>",
                164 + i,
                escape_xml(number_code(code))
            ));
        }
        xml.push_str("</numFmts>");
        let (family, points) = workbook
            .metadata
            .normal_font
            .as_ref()
            .map_or(("Calibri", 11.), |font| (font.family.as_str(), font.points));
        xml.push_str(&format!("<fonts count=\"{}\">", formats.len() + 1));
        for f in std::iter::once(&CellFormat::default()).chain(formats) {
            xml.push_str("<font>");
            if f.bold {
                xml.push_str("<b/>");
            }
            if f.italic {
                xml.push_str("<i/>");
            }
            if f.underline {
                xml.push_str("<u/>");
            }
            xml.push_str(&format!(
                r#"<sz val="{}"/>"#,
                f.font_size.filter(|n| n.is_finite()).unwrap_or(points)
            ));
            if let Some(color) = &f.text_color {
                xml.push_str(&format!("<color rgb=\"{}\"/>", color_xml(color)));
            }
            xml.push_str(&format!(
                r#"<name val="{}"/></font>"#,
                escape_xml(f.font_family.as_deref().unwrap_or(family))
            ));
        }
        xml.push_str(&format!("</fonts><fills count=\"{}\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>",formats.len()+2));
        for f in formats {
            if let Some(color) = &f.bg_color {
                xml.push_str(&format!("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"{}\"/><bgColor indexed=\"64\"/></patternFill></fill>",color_xml(color)));
            } else {
                xml.push_str("<fill><patternFill patternType=\"none\"/></fill>");
            }
        }
        xml.push_str(&format!("</fills><borders count=\"{}\"><border><left/><right/><top/><bottom/><diagonal/></border>",formats.len()+1));
        for f in formats {
            xml.push_str("<border>");
            for (name, border) in [
                ("left", &f.borders.left),
                ("right", &f.borders.right),
                ("top", &f.borders.top),
                ("bottom", &f.borders.bottom),
            ] {
                xml.push_str(&border_xml(name, border.as_ref()));
            }
            xml.push_str("<diagonal/></border>");
        }
        xml.push_str(&format!("</borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"{}\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>",formats.len()+1));
        for (i, f) in formats.iter().enumerate() {
            let horizontal = f.horizontal_align.as_str();
            let vertical = match f.vertical_align {
                VAlign::Top => "top",
                VAlign::Middle => "center",
                VAlign::Bottom => "bottom",
            };
            let num_fmt = if f.localized_short_date {
                14
            } else if f.number_format.is_some() {
                164 + i
            } else {
                0
            };
            xml.push_str(&format!("<xf numFmtId=\"{num_fmt}\" fontId=\"{}\" fillId=\"{}\" borderId=\"{}\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyNumberFormat=\"1\" applyAlignment=\"1\"><alignment horizontal=\"{horizontal}\" vertical=\"{vertical}\" wrapText=\"{}\"/></xf>",i+1,i+2,i+1,if f.wrap_text {1}else{0}));
        }
        xml.push_str(&format!(r#"</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles><dxfs count="{}">"#, self.differentials.len()));
        for dxf in self.differentials.keys() {
            xml.push_str(dxf);
        }
        xml.push_str("</dxfs></styleSheet>");
        xml
    }
}
fn number_code(code: &str) -> &str {
    match code {
        "general" => "General",
        "number" | "decimal2" => "0.00",
        "decimal0" => "0",
        "currency" => "$#,##0.00",
        "percentage" | "percent" => "0.00%",
        "date" => "yyyy-mm-dd",
        other => other,
    }
}
fn color_xml(color: &str) -> String {
    let color = color.trim_start_matches('#');
    escape_xml(&if color.len() == 6 {
        format!("FF{color}")
    } else {
        color.into()
    })
}
fn border_xml(name: &str, border: Option<&Border>) -> String {
    let Some(border) = border else {
        return format!("<{name}/>");
    };
    let style = match border.style {
        BorderStyle::Thin => "thin",
        BorderStyle::Medium => "medium",
        BorderStyle::Thick => "thick",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Dotted => "dotted",
        BorderStyle::Double => "double",
    };
    format!(
        "<{name} style=\"{style}\"><color rgb=\"{}\"/></{name}>",
        color_xml(&border.color)
    )
}
