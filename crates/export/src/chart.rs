//! DrawingML charts share a single serializer. A worksheet can supply
//! existing ranges; Slides owns a small, editable spreadsheet per chart.
use super::{SlideColor, color_xml, escape_xml, solid_fill_xml};
use crate::package::PackageWriter;
use std::io::Write;
use syntra_doc_engine::calc::{CellRef, CellValue, ChartBinding, SheetChartSource, Workbook};
use syntra_doc_engine::slides::{ChartData, ChartType, Dataset, SlideChart};
#[path = "pptx_chart_style.rs"]
mod chart_style;

pub(crate) enum Source<'a> {
    Worksheet {
        owner: Option<&'a str>,
        workbook: &'a Workbook,
        bindings: &'a [SheetChartSource],
        categories: &'a [Option<Vec<String>>],
    },
    Embedded,
}

#[derive(Default)]
struct References {
    name: Option<String>,
    labels: Option<String>,
    values: Option<String>,
}

const SHEET: &str = "Data";
const MAX_POINTS: usize = 100_000;

fn column(col: u32, n: usize) -> Option<String> {
    if n == 0 {
        return None;
    }
    let first = CellRef::new(1, col).to_a1_with_anchors(true, true);
    let last = CellRef::new(n as u32, col).to_a1_with_anchors(true, true);
    Some(format!("{SHEET}!{first}:{last}"))
}

impl Source<'_> {
    fn references(&self, index: usize, labels: usize, values: usize, scatter: bool) -> References {
        match self {
            Source::Embedded => {
                let (x, col) = columns(index, scatter);
                References {
                    name: Some(format!(
                        "{SHEET}!{}",
                        CellRef::new(0, col).to_a1_with_anchors(true, true)
                    )),
                    labels: column(x, labels),
                    values: column(col, values),
                }
            }
            Source::Worksheet {
                owner,
                workbook,
                bindings,
                ..
            } => {
                let Some(binding) = bindings.get(index) else {
                    return References::default();
                };
                let range = |field: &ChartBinding| match field {
                    ChartBinding::Literal => None,
                    ChartBinding::Broken => Some("#REF!".into()),
                    ChartBinding::Named {
                        scope_sheet_id,
                        name,
                    } => {
                        let prefix = match scope_sheet_id {
                            None => "[0]".to_owned(),
                            Some(id) => match workbook.sheets.iter().find(|s| s.id == *id) {
                                Some(s) => format!("'{}'", s.name.replace('\'', "''")),
                                None => return Some("#REF!".into()),
                            },
                        };
                        Some(format!("{prefix}!{name}"))
                    }
                    ChartBinding::Cells {
                        sheet_id,
                        start,
                        end,
                    } => {
                        let name = match sheet_id {
                            None => (*owner)?,
                            Some(id) => match workbook.sheets.iter().find(|s| s.id == *id) {
                                Some(s) => s.name.as_str(),
                                None => return Some("#REF!".into()),
                            },
                        };
                        let address = |cell: &CellRef| {
                            cell.to_a1_with_anchors(owner.is_none(), owner.is_none())
                        };
                        let prefix = if owner.is_none() && name == SHEET {
                            SHEET.to_owned()
                        } else {
                            format!("'{}'", name.replace('\'', "''"))
                        };
                        let mut formula = format!("{prefix}!{}", address(start));
                        if start != end {
                            formula.push(':');
                            formula.push_str(&address(end));
                        }
                        Some(formula)
                    }
                };
                References {
                    name: range(&binding.name),
                    labels: range(&binding.labels),
                    values: range(&binding.values),
                }
            }
        }
    }

    fn labels<'a>(&'a self, index: usize, data: &'a ChartData) -> &'a [String] {
        if let Self::Worksheet { categories, .. } = self
            && let Some(Some(labels)) = categories.get(index)
        {
            return labels;
        }
        &data.labels
    }
}

fn points(
    xml: &mut String,
    kind: &str,
    reference: Option<&str>,
    format_code: Option<&str>,
    values: impl ExactSizeIterator<Item = Option<String>>,
) {
    let container = if let Some(formula) = reference {
        xml.push_str(&format!("<c:{kind}Ref><c:f>{}</c:f>", escape_xml(formula)));
        "Cache"
    } else {
        "Lit"
    };
    xml.push_str(&format!("<c:{kind}{container}>"));
    if kind == "num" {
        xml.push_str(&format!(
            "<c:formatCode>{}</c:formatCode>",
            escape_xml(format_code.unwrap_or("General"))
        ));
    }
    xml.push_str(&format!("<c:ptCount val=\"{}\"/>", values.len()));
    for (i, value) in values.enumerate() {
        let Some(value) = value else { continue };
        xml.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{value}</c:v></c:pt>"));
    }
    xml.push_str(&format!("</c:{kind}{container}>"));
    if reference.is_some() {
        xml.push_str(&format!("</c:{kind}Ref>"));
    }
}

// Scatter series own adjacent X and Y columns. Other charts share column A.
fn columns(index: usize, scatter: bool) -> (u32, u32) {
    let i = index as u32;
    if scatter {
        (2 * i, 2 * i + 1)
    } else {
        (0, i + 1)
    }
}

fn scatter_values(dataset: &Dataset) -> impl ExactSizeIterator<Item = Option<f64>> + '_ {
    let xs = dataset.x_values.as_deref();
    (0..xs.map_or(dataset.values.len(), |x| x.len())).map(move |i| match xs {
        Some(x) => x[i],
        None => Some((i + 1) as f64),
    })
}

pub(super) fn write_embedded(
    zip: &mut PackageWriter,
    index: usize,
    chart: &SlideChart,
) -> Result<(), String> {
    let (xml, bytes) = if let Some(source) = &chart.workbook {
        // The deck may have arrived as JSON with stale formula results.
        let mut source = source.clone();
        let projected = source.refresh(chart.chart_type, &chart.data, MAX_POINTS)?;
        let xml = chart_xml(
            chart.chart_type,
            &projected.data,
            Source::Worksheet {
                owner: None,
                workbook: &source.book,
                bindings: &source.bindings,
                categories: &projected.categories,
            },
        )?;
        (xml, crate::xlsx::workbook_to_xlsx(&source.book)?)
    } else {
        let xml = chart_xml(chart.chart_type, &chart.data, Source::Embedded)?;
        (xml, value_table(chart)?)
    };
    zip.start_file(format!("ppt/charts/chart{index}.xml"))?;
    zip.write_all(xml.as_bytes()).map_err(|e| e.to_string())?;
    zip.start_file(format!("ppt/charts/_rels/chart{index}.xml.rels"))?;
    write!(zip,r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdWorkbook" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/package" Target="../embeddings/chart{index}.xlsx"/></Relationships>"#).map_err(|e|e.to_string())?;

    zip.start_file(format!("ppt/embeddings/chart{index}.xlsx"))?;
    zip.write_all(&bytes).map_err(|e| e.to_string())
}

fn value_table(chart: &SlideChart) -> Result<Vec<u8>, String> {
    let data = &chart.data;
    let scatter = chart.chart_type == ChartType::Scatter;
    let width = if scatter {
        data.datasets.len().saturating_mul(2)
    } else {
        data.datasets.len() + 1
    };
    if width > CellRef::WORKSHEET_COLUMNS as usize {
        return Err("Too many chart series for an embedded workbook".into());
    }
    let mut book = Workbook::new("Chart".into());
    book.metadata.date1904 = data
        .presentation
        .as_ref()
        .is_some_and(|style| style.date1904);
    let mut format_budget = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
    let sheet = &mut book.sheets[0];
    sheet.name = SHEET.into();
    if !scatter {
        for (i, label) in data.labels.iter().enumerate() {
            sheet.set_cell(i as u32 + 1, 0, CellValue::Text(label.clone()));
        }
    }
    for (j, series) in data.datasets.iter().enumerate() {
        let (x, col) = columns(j, scatter);
        if scatter {
            for (i, point) in scatter_values(series).enumerate() {
                if let Some(n) = point {
                    sheet.set_cell(i as u32 + 1, x, CellValue::Number(n));
                }
            }
        }
        sheet.set_cell(0, col, CellValue::Text(series.name.clone()));
        for (i, &v) in series.values.iter().enumerate() {
            let row = i as u32 + 1;
            sheet.set_cell(row, col, CellValue::Number(v));
            if let Some(codes) = data
                .presentation
                .as_ref()
                .and_then(|style| style.value_formats.get(j))
                && let Some(code) = codes
                    .get(i)
                    .or_else(|| codes.first())
                    .filter(|c| !c.eq_ignore_ascii_case("General"))
                && let Some(cell) = sheet.cells.get_mut(&CellRef::new(row, col))
            {
                format_budget = format_budget
                    .checked_sub(code.len())
                    .ok_or("Chart number format budget exceeded")?;
                cell.format.number_format = Some(code.clone());
            }
        }
    }
    crate::xlsx::workbook_to_xlsx(&book)
}

pub(crate) fn chart_xml(
    kind: ChartType,
    data: &ChartData,
    source: Source<'_>,
) -> Result<String, String> {
    let scatter = kind == ChartType::Scatter;
    let mut count = data.datasets.len();
    for (index, series) in data.datasets.iter().enumerate() {
        if series.values.iter().any(|v| !v.is_finite())
            || (scatter
                && series
                    .x_values
                    .iter()
                    .flatten()
                    .flatten()
                    .any(|v| !v.is_finite()))
        {
            return Err("Chart values must be finite".into());
        }
        count = count
            .saturating_add(series.values.len())
            .saturating_add(if scatter {
                scatter_values(series).len()
            } else {
                source.labels(index, data).len()
            });
    }
    if count > MAX_POINTS || data.labels.len() > MAX_POINTS {
        return Err("Native chart point budget exceeded".into());
    }
    let style = data.presentation.as_ref();
    let scatter_style = style
        .and_then(|s| s.scatter_style.as_deref())
        .filter(|v| {
            matches!(
                *v,
                "line" | "lineMarker" | "smooth" | "smoothMarker" | "none"
            )
        })
        .unwrap_or("marker");
    let (tag, prefix) = match kind {
        ChartType::Bar => (
            "barChart",
            format!(
                r#"<c:barDir val="{}"/><c:grouping val="{}"/>"#,
                if style.is_some_and(|s| s.horizontal) {
                    "bar"
                } else {
                    "col"
                },
                escape_xml(
                    style
                        .and_then(|s| s.grouping.as_deref())
                        .unwrap_or("clustered")
                )
            ),
        ),
        ChartType::Line | ChartType::Area => (
            if kind == ChartType::Line {
                "lineChart"
            } else {
                "areaChart"
            },
            r#"<c:grouping val="standard"/>"#.into(),
        ),
        ChartType::Pie | ChartType::Doughnut => (
            if kind == ChartType::Pie {
                "pieChart"
            } else {
                "doughnutChart"
            },
            format!(
                r#"<c:varyColors val="{}"/>"#,
                u8::from(style.is_none_or(|s| s.vary_colors))
            ),
        ),
        ChartType::Scatter => (
            "scatterChart",
            format!(r#"<c:scatterStyle val="{scatter_style}"/>"#),
        ),
    };
    let axes = !matches!(kind, ChartType::Pie | ChartType::Doughnut);
    let date_system = if style.is_some_and(|style| style.date1904) {
        r#"<c:date1904 val="1"/>"#
    } else {
        ""
    };
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">{date_system}<c:chart>{}<c:plotArea><c:layout/><c:{tag}>{prefix}"#,
        chart_style::title_xml(style.and_then(|s| s.title.as_deref()), style)
    );
    for (series_index, dataset) in data.datasets.iter().enumerate() {
        let labels = source.labels(series_index, data);
        let refs = source.references(
            series_index,
            if scatter {
                scatter_values(dataset).len()
            } else {
                labels.len()
            },
            dataset.values.len(),
            scatter,
        );
        xml.push_str(&format!(
            r#"<c:ser><c:idx val="{series_index}"/><c:order val="{series_index}"/><c:tx>"#
        ));
        let name = escape_xml(&dataset.name);
        if let Some(formula) = refs.name {
            points(
                &mut xml,
                "str",
                Some(&formula),
                None,
                std::iter::once(Some(name)),
            );
        } else {
            xml.push_str(&format!("<c:v>{name}</c:v>"));
        }
        xml.push_str("</c:tx>");
        // Standalone chart parts must not depend on an application's implicit
        // theme palette. LibreOffice also needs explicit per-point pie fills.
        let series_color = chart_style::series_color(dataset.color.as_ref(), series_index);
        let fill = format!("<a:solidFill>{}</a:solidFill>", color_xml(&series_color));
        if scatter {
            let stroke = if matches!(scatter_style, "marker" | "none") {
                "<a:noFill/>"
            } else {
                &fill
            };
            xml.push_str(&format!("<c:spPr>{fill}<a:ln>{stroke}</a:ln></c:spPr>"));
            if matches!(scatter_style, "marker" | "lineMarker" | "smoothMarker") {
                xml.push_str(&format!(r#"<c:marker><c:symbol val="circle"/><c:size val="7"/><c:spPr>{fill}</c:spPr></c:marker>"#));
            } else {
                xml.push_str(r#"<c:marker><c:symbol val="none"/></c:marker>"#);
            }
        } else {
            xml.push_str(&format!("<c:spPr>{fill}</c:spPr>"));
        }
        let colors = style.and_then(|s| s.point_colors.get(series_index));
        for i in 0..dataset.values.len() {
            let explicit = colors.and_then(|c| c.get(i)).and_then(Option::as_ref);
            if matches!(kind, ChartType::Pie | ChartType::Doughnut) || explicit.is_some() {
                let fallback = if style.map(|s| s.vary_colors).unwrap_or(true) {
                    chart_style::series_color(None, i)
                } else {
                    series_color.clone()
                };
                let color = chart_style::series_color(explicit.or(Some(&fallback)), i);
                xml.push_str(&format!("<c:dPt><c:idx val=\"{i}\"/><c:spPr><a:solidFill>{}</a:solidFill></c:spPr></c:dPt>",color_xml(&color)));
            }
        }
        if let Some(style) = style {
            xml.push_str(&chart_style::labels_xml(
                style,
                Some(series_index),
                &dataset.values,
            ));
        }
        if scatter {
            xml.push_str("<c:xVal>");
            points(
                &mut xml,
                "num",
                refs.labels.as_deref(),
                None,
                scatter_values(dataset).map(|v| v.map(|x| x.to_string())),
            );
            xml.push_str("</c:xVal><c:yVal>");
        } else {
            xml.push_str("<c:cat>");
            points(
                &mut xml,
                "str",
                refs.labels.as_deref(),
                None,
                labels.iter().map(|s| Some(escape_xml(s))),
            );
            xml.push_str("</c:cat><c:val>");
        }
        points(
            &mut xml,
            "num",
            refs.values.as_deref(),
            style
                .and_then(|s| s.value_formats.get(series_index))
                .and_then(|codes| codes.first())
                .map(String::as_str),
            dataset.values.iter().map(|v| Some(v.to_string())),
        );
        xml.push_str(if scatter {
            "</c:yVal></c:ser>"
        } else {
            "</c:val></c:ser>"
        });
        if xml.len() as u64 > crate::ooxml::MAX_PART_BYTES {
            return Err("Native chart XML exceeds the Office part expansion budget".into());
        }
    }
    if let Some(style) = style {
        xml.push_str(&chart_style::labels_xml(style, None, &[]));
    }
    if matches!(kind, ChartType::Bar) {
        xml.push_str(&format!(
            "<c:gapWidth val=\"{}\"/>",
            style
                .and_then(|s| s.gap_width)
                .unwrap_or(150.)
                .clamp(0., 500.)
                .round() as u32
        ));
    }
    if matches!(kind, ChartType::Pie | ChartType::Doughnut)
        && let Some(angle) = style.and_then(|s| s.first_slice_angle)
    {
        xml.push_str(&format!("<c:firstSliceAng val=\"{}\"/>", angle as u32));
    }
    if matches!(kind, ChartType::Doughnut) {
        xml.push_str(&format!(
            "<c:holeSize val=\"{}\"/>",
            style
                .and_then(|s| s.hole_size)
                .unwrap_or(50.)
                .clamp(10., 90.) as u32
        ));
    } else if kind == ChartType::Line {
        xml.push_str(r#"<c:marker val="1"/>"#);
    }
    if axes {
        xml.push_str("<c:axId val=\"123456\"/><c:axId val=\"654321\"/>");
    }
    xml.push_str(&format!("</c:{tag}>"));
    if axes {
        xml.push_str(&chart_style::axis_xml(
            if scatter { "valAx" } else { "catAx" },
            123456,
            654321,
            style.map(|s| &s.category_axis),
            style,
        ));
        xml.push_str(&chart_style::axis_xml(
            "valAx",
            654321,
            123456,
            style.map(|s| &s.value_axis),
            style,
        ));
    }
    xml.push_str("</c:plotArea>");
    if let Some(style) = style.filter(|s| s.show_legend) {
        xml.push_str(&format!(
            "<c:legend><c:legendPos val=\"{}\"/><c:layout/><c:overlay val=\"0\"/></c:legend>",
            escape_xml(match style.legend_position.as_str() {
                "right" => "r",
                "left" => "l",
                "top" => "t",
                "bottom" => "b",
                s => s,
            })
        ));
    }
    xml.push_str(r#"<c:plotVisOnly val="1"/>"#);
    // Without an explicit gap policy, readers can pad shorter series with (0,0).
    if scatter {
        xml.push_str(r#"<c:dispBlanksAs val="gap"/>"#);
    }
    xml.push_str("</c:chart>");
    if let Some(style) = style {
        xml.push_str(&chart_style::text_properties_xml(style));
    }
    if matches!(
        source,
        Source::Embedded | Source::Worksheet { owner: None, .. }
    ) {
        xml.push_str(
            r#"<c:externalData r:id="rIdWorkbook"><c:autoUpdate val="0"/></c:externalData>"#,
        );
    }
    xml.push_str("</c:chartSpace>");
    if xml.len() as u64 > crate::ooxml::MAX_PART_BYTES {
        return Err("Native chart XML exceeds the Office part expansion budget".into());
    }
    Ok(xml)
}
