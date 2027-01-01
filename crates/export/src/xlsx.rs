//! XLSX export for Calc workbooks.
//!
//! Converts a [`Workbook`] into a `.xlsx` byte vector (a ZIP archive
//! containing Open XML Spreadsheet files).  The output is compatible with
//! Microsoft Excel, LibreOffice Calc, and other spreadsheet applications that
//! support the OOXML format.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write};

use crate::package::PackageWriter;
use serde::Serialize;
use syntra_doc_engine::calc::{
    ArrayFormula, AutoFilter, Cell, CellRef, CellValue, Comparison, ConditionalRule, FilterRule,
    Sheet, SheetChart, SheetChartType, SheetVisibility, ValidationRule, Workbook, excel_formula,
    is_sequence_formula,
};

// One XLDAPR record is shared by all dynamic anchors. cm and t are
// one-based, whereas rc.v indexes the zero-based futureMetadata blocks.
const DYNAMIC_METADATA: &str = r#"<metadata xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:xda="http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray">
<metadataTypes count="1"><metadataType name="XLDAPR" minSupportedVersion="120000" cellMeta="1" copy="1" pasteAll="1" pasteValues="1" merge="1" splitFirst="1" rowColShift="1" clearFormats="1" clearComments="1" assign="1" coerce="1"/></metadataTypes>
<futureMetadata name="XLDAPR" count="1"><bk><extLst><ext uri="{bdbb8cdc-fa1e-496e-a857-3c3f30c029c3}"><xda:dynamicArrayProperties fDynamic="1" fCollapsed="0"/></ext></extLst></bk></futureMetadata>
<cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata></metadata>"#;

fn dynamic_anchor(cell: &Cell) -> bool {
    match cell.array {
        Some(ArrayFormula::Dynamic { .. }) => true,
        Some(_) => false,
        None => cell.formula.as_deref().is_some_and(is_sequence_formula),
    }
}

#[path = "xlsx_comments.rs"]
mod comments;
#[path = "xlsx_import.rs"]
mod external_import;
#[path = "xlsx_threads.rs"]
mod threads;
use external_import::ChartReferences;
#[path = "xlsx_pivots.rs"]
mod pivots;
#[path = "xlsx_styles.rs"]
mod styles;

/// Actual cell iteration and coordinate-lookup events in XLSX export.
///
/// A visit counts one source-map entry consumed by the named pass, or one
/// chart/pivot coordinate lookup including an absent coordinate. Repeated
/// passes count separately. Sorting, XML text processing,
/// metadata, ZIP compression and allocation are outside these counters.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct XlsxExportStats {
    pub model_budget_cell_visits: usize,
    pub coordinate_cell_visits: usize,
    pub shared_string_cell_visits: usize,
    pub style_cell_visits: usize,
    pub worksheet_grouping_cell_visits: usize,
    pub worksheet_cell_visits: usize,
    pub chart_cell_lookups: usize,
    pub pivot_cell_lookups: usize,
    /// Number of actual worksheet `<c>` elements emitted, including explicitly
    /// stored empty cells. Absent coordinates emit no element.
    pub emitted_cells: usize,
    /// Rows with two causes of hiding but only one SpreadsheetML hidden flag.
    pub overlapping_hidden_rows: usize,
    /// First affected worksheet and row, both one-based.
    pub first_hidden_overlap: Option<(usize, u32)>,
}

impl XlsxExportStats {
    /// Sum of the measured source-cell pass events and coordinate lookups.
    pub fn source_cell_visits(&self) -> usize {
        self.model_budget_cell_visits
            + self.coordinate_cell_visits
            + self.shared_string_cell_visits
            + self.style_cell_visits
            + self.worksheet_grouping_cell_visits
            + self.worksheet_cell_visits
            + self.chart_cell_lookups
            + self.pivot_cell_lookups
    }
}

/// Convert a [`Workbook`] to a `.xlsx` byte vector (ZIP archive with Open XML).
pub fn workbook_to_xlsx(wb: &Workbook) -> Result<Vec<u8>, String> {
    workbook_to_xlsx_with_stats(wb).map(|(bytes, _)| bytes)
}

/// Export through the same production serializer and return measured cell
/// events. Counts describe the passes documented by [`XlsxExportStats`],
/// without imposing a latency, memory or total-CPU guarantee.
pub fn workbook_to_xlsx_with_stats(wb: &Workbook) -> Result<(Vec<u8>, XlsxExportStats), String> {
    if wb.sheets.iter().any(|sheet| {
        sheet.images.len().saturating_add(sheet.charts.len())
            > syntra_doc_engine::calc::MAX_SHEET_DRAWINGS
    }) || wb
        .sheets
        .iter()
        .map(|sheet| sheet.images.len().saturating_add(sheet.charts.len()))
        .sum::<usize>()
        > syntra_doc_engine::calc::MAX_WORKBOOK_DRAWINGS
    {
        return Err("Workbook exceeds the drawing-count budget".into());
    }
    let first_visible = wb.validate_sheets()?;
    if wb.metadata.normal_font.as_ref().is_some_and(|font| {
        font.family.trim().is_empty() || !(1.0..=10000.0).contains(&font.points)
    }) {
        return Err("Invalid Normal style font".into());
    }
    crate::ooxml_import::model_budget(wb)?;
    let mut zip = PackageWriter::new();
    let mut dynamic = false;
    let mut stats = XlsxExportStats {
        model_budget_cell_visits: wb.sheets.iter().map(|s| s.cells.len()).sum(),
        ..Default::default()
    };
    let mut threads = threads::Registry::default();
    let mut notes = Vec::with_capacity(wb.sheets.len());
    for sheet in &wb.sheets {
        let mut sheet_notes = Vec::new();
        let mut threaded = false;
        for (reference, cell) in &sheet.cells {
            stats.coordinate_cell_visits += 1;
            if reference.row >= CellRef::WORKSHEET_ROWS
                || reference.col >= CellRef::WORKSHEET_COLUMNS
            {
                return Err("Cell coordinates exceed XLSX worksheet dimensions".into());
            }
            dynamic |= dynamic_anchor(cell);
            if !cell.valid_text_runs() {
                return Err("Invalid cell text runs".into());
            }
            if let Some(note) = cell.comment.as_deref() {
                if let syntra_doc_engine::calc::CellComment::Thread { messages } = note {
                    threads.validate(&wb.metadata.comment_people, messages)?;
                    threaded = true;
                }
                sheet_notes.push((reference, note));
            }
        }
        sheet_notes.sort_unstable_by_key(|(address, _)| (address.row, address.col));
        notes.push((sheet_notes, threaded));
        sheet.validate_arrays()?;
    }
    let mut names = HashMap::new();
    for range in &wb.named_ranges {
        if names
            .insert((range.scope_sheet_id, range.name.to_lowercase()), range)
            .is_some()
        {
            return Err("Duplicate defined name in one scope".into());
        }
    }
    let lookup = |scope, name: &str| names.get(&(scope, name.to_lowercase())).copied().cloned();
    let mut points_remaining = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 200;
    let pivot_parts = pivots::build(wb, &mut stats)?;
    let chart_count: usize = wb.sheets.iter().map(|sheet| sheet.charts.len()).sum();

    // Build the shared strings table across all sheets.
    let (string_count, ss_index) = build_shared_strings(wb, &mut stats);
    let styles = styles::Styles::new(wb, &mut stats);

    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>"#,
    );
    if styles.required {
        ct.push_str(r#"  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>"#);
    }
    if threads.has_threads() {
        ct.push_str(threads::PERSON_TYPE);
    }
    for (i, (sheet_notes, threaded)) in notes.iter().enumerate() {
        if *threaded {
            ct.push_str(&threads::content_type(i + 1));
        }
        if !sheet_notes.is_empty() {
            ct.push_str(&comments::types(i + 1));
        }
        ct.push_str(&format!(
            "\n  <Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            i + 1
        ));
        if !wb.sheets[i].charts.is_empty() || !wb.sheets[i].images.is_empty() {
            ct.push_str(&format!(
                "\n  <Override PartName=\"/xl/drawings/drawing{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/>",
                i + 1
            ));
        }
    }
    for chart_number in 1..=chart_count {
        ct.push_str(&format!(
            "\n  <Override PartName=\"/xl/charts/chart{chart_number}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>"
        ));
    }
    ct.push_str("<Default Extension=\"png\" ContentType=\"image/png\"/>");
    if dynamic {
        ct.push_str(r#"<Override PartName="/xl/metadata.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml"/>"#);
    }
    ct.push_str(&pivots::content_types(&pivot_parts));
    zip.manifest(&ct, crate::package::Document::Calc(wb))?;

    // xl/workbook.xml
    zip.start_file("xl/workbook.xml")?;
    let mut wbxml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<workbookPr date1904="{}"/><bookViews><workbookView activeTab="{first_visible}"/></bookViews><sheets>"#,
        u8::from(wb.metadata.date1904),
    );
    for (i, sheet) in wb.sheets.iter().enumerate() {
        let state = match sheet.visibility {
            SheetVisibility::Visible => "",
            SheetVisibility::Hidden => r#" state="hidden""#,
            SheetVisibility::VeryHidden => r#" state="veryHidden""#,
        };
        wbxml.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"{state}/>",
            escape_xml(&sheet.name),
            i + 1,
            i + 1
        ));
    }
    wbxml.push_str("</sheets>");
    if !wb.named_ranges.is_empty()
        || wb.sheets.iter().any(|s| {
            s.auto_filter.is_some()
                || !s.print_areas.is_empty()
                || s.print_title_rows.is_some()
                || s.print_title_columns.is_some()
        })
    {
        wbxml.push_str("<definedNames>");
        let positions: HashMap<_, _> = wb
            .sheets
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id, i))
            .collect();
        for range in &wb.named_ranges {
            let scope = if let Some(id) = range.scope_sheet_id {
                let index = positions.get(&id).ok_or("Missing defined name scope")?;
                format!(" localSheetId=\"{index}\"")
            } else {
                String::new()
            };
            let reference = range.definition(|id| {
                positions
                    .get(&id)
                    .map(|&index| wb.sheets[index].name.as_str())
            })?;
            wbxml.push_str(&format!(
                "<definedName name=\"{}\"{scope}>{}</definedName>",
                escape_xml(&range.name),
                escape_xml(&reference)
            ));
        }
        for (index, sheet) in wb.sheets.iter().enumerate() {
            let prefix = format!("'{}'!", escape_xml(&sheet.name.replace('\'', "''")));
            if let Some(filter) = &sheet.auto_filter {
                wbxml.push_str(&format!(r#"<definedName name="_xlnm._FilterDatabase" localSheetId="{index}" hidden="1">{prefix}{}:{}</definedName>"#,
                    filter.range.start.to_a1_with_anchors(true,true),filter.range.end.to_a1_with_anchors(true,true)));
            }
            let mut write_name = |key: &str, spans: Vec<String>| {
                if !spans.is_empty() {
                    wbxml.push_str(&format!("<definedName name=\"_xlnm.{key}\" localSheetId=\"{index}\">{}</definedName>",spans.join(",")));
                }
            };
            write_name(
                "Print_Area",
                sheet
                    .print_areas
                    .iter()
                    .map(|r| {
                        format!(
                            "{prefix}{}:{}",
                            r.start.to_a1_with_anchors(true, true),
                            r.end.to_a1_with_anchors(true, true)
                        )
                    })
                    .collect(),
            );
            let mut titles = Vec::new();
            if let Some([a, b]) = sheet.print_title_columns {
                let label = |c| CellRef::new(0, c).to_a1().trim_end_matches('1').to_string();
                titles.push(format!("{prefix}${}:${}", label(a), label(b)));
            }
            if let Some([a, b]) = sheet.print_title_rows {
                titles.push(format!(
                    "{prefix}${}:${}",
                    u64::from(a) + 1,
                    u64::from(b) + 1
                ));
            }
            write_name("Print_Titles", titles);
        }
        wbxml.push_str("</definedNames>");
    }
    wbxml.push_str(&pivots::workbook_caches(&pivot_parts));
    wbxml.push_str("</workbook>");
    write!(zip, "{}", wbxml).map_err(|e| e.to_string())?;

    // xl/_rels/workbook.xml.rels
    zip.start_file("xl/_rels/workbook.xml.rels")?;
    let mut wbrels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (i, _) in wb.sheets.iter().enumerate() {
        wbrels.push_str(&format!(
            "\n  <Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>",
            i + 1,
            i + 1
        ));
    }
    let ss_rid = wb.sheets.len() + 2;
    if styles.required {
        let styles_rid = wb.sheets.len() + 1;
        wbrels.push_str(&format!(
        "\n  <Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
        styles_rid
    ));
    }
    wbrels.push_str(&format!(
        "\n  <Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/>",
        ss_rid
    ));
    if dynamic {
        wbrels.push_str(r#"<Relationship Id="rIdDynamic" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sheetMetadata" Target="metadata.xml"/>"#);
    }
    if threads.has_threads() {
        wbrels.push_str(threads::PERSON_LINK);
    }
    wbrels.push_str(&pivots::workbook_rels(&pivot_parts));
    wbrels.push_str("\n</Relationships>");
    write!(zip, "{}", wbrels).map_err(|e| e.to_string())?;

    if threads.has_threads() {
        threads
            .write_people(&mut zip, &wb.metadata.comment_people)
            .map_err(|err| err.to_string())?;
    }
    if dynamic {
        zip.start_file("xl/metadata.xml")?;
        zip.write_all(DYNAMIC_METADATA.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    if styles.required {
        zip.start_file("xl/styles.xml")?;
        write!(zip, "{}", styles.xml(wb)).map_err(|e| e.to_string())?;
    }

    // xl/sharedStrings.xml
    zip.start_file("xl/sharedStrings.xml")?;
    let mut ssxml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{}" uniqueCount="{}">"#,
        string_count,
        ss_index.len()
    );
    for s in ss_index.keys() {
        let preserve = if s.trim() != *s {
            r#" xml:space="preserve""#
        } else {
            ""
        };
        ssxml.push_str(&format!(
            "<si><t{preserve}>{}</t></si>",
            escape_xml(&external_import::encode(s))
        ));
    }
    ssxml.push_str("</sst>");
    write!(zip, "{}", ssxml).map_err(|e| e.to_string())?;

    // xl/worksheets/sheetN.xml — one per sheet
    let mut chart_offset = 0usize;
    for (i, sheet) in wb.sheets.iter().enumerate() {
        zip.start_file(format!("xl/worksheets/sheet{}.xml", i + 1))?;
        let (sheet_notes, threaded) = &notes[i];
        let sheet_xml = sheet_to_xml(
            sheet,
            &ss_index,
            &styles,
            i + 1,
            wb.metadata.date1904,
            !sheet_notes.is_empty(),
            &mut stats,
        );
        write!(zip, "{}", sheet_xml).map_err(|e| e.to_string())?;

        let mut relationships = pivots::sheet_rels(&pivot_parts, i);
        if !sheet_notes.is_empty() {
            comments::write_parts(&mut zip, i + 1, sheet_notes).map_err(|err| err.to_string())?;
            relationships.push_str(&comments::links(i + 1));
            if *threaded {
                relationships.push_str(&threads::link(i + 1));
            }
        }
        let has_drawing = !sheet.charts.is_empty() || !sheet.images.is_empty();
        if has_drawing {
            relationships.push_str(&format!(
                r#"<Relationship Id="rIdDrawing" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing{}.xml"/>"#,
                i+1
            ));
        }
        if !relationships.is_empty() {
            zip.start_file(format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1))?;
            write!(zip,r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#).map_err(|e| e.to_string())?;
        }
        if has_drawing {
            zip.start_file(format!("xl/drawings/drawing{}.xml", i + 1))?;
            write!(zip, "{}", drawing_xml(sheet, chart_offset)).map_err(|e| e.to_string())?;

            zip.start_file(format!("xl/drawings/_rels/drawing{}.xml.rels", i + 1))?;
            write!(
                zip,
                "{}",
                drawing_relationships_xml(sheet, chart_offset, i + 1)
            )
            .map_err(|e| e.to_string())?;

            for chart in &sheet.charts {
                chart_offset += 1;
                zip.start_file(format!("xl/charts/chart{chart_offset}.xml"))?;
                write!(
                    zip,
                    "{}",
                    sheet_chart_xml(chart, sheet, wb, lookup, &mut stats, &mut points_remaining)?
                )
                .map_err(|e| e.to_string())?;
            }
            for (image_index, image) in sheet.images.iter().enumerate() {
                use base64::Engine;
                let (prefix, data) = image
                    .data_url
                    .split_once(',')
                    .ok_or("Worksheet image must contain embedded bitmap data")?;
                if !matches!(
                    prefix,
                    "data:image/png;base64" | "data:image/jpeg;base64" | "data:image/gif;base64"
                ) || data.len() > 24 * 1024 * 1024
                {
                    return Err("Invalid worksheet image format or size".into());
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|e| e.to_string())?;
                let mut reader = image::ImageReader::new(Cursor::new(&bytes))
                    .with_guessed_format()
                    .map_err(|e| e.to_string())?;
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(16384);
                limits.max_image_height = Some(16384);
                limits.max_alloc = Some(128 * 1024 * 1024);
                reader.limits(limits);
                let decoded = reader.decode().map_err(|e| e.to_string())?;
                let mut png = Cursor::new(Vec::new());
                if prefix == "data:image/png;base64" && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    png.write_all(&bytes).map_err(|e| e.to_string())?;
                } else {
                    decoded
                        .write_to(&mut png, image::ImageFormat::Png)
                        .map_err(|e| e.to_string())?;
                }
                zip.start_file(format!(
                    "xl/media/sheet{}_image{}.png",
                    i + 1,
                    image_index + 1
                ))?;
                zip.write_all(png.get_ref()).map_err(|e| e.to_string())?;
            }
        }
    }

    for pivot in pivot_parts {
        let number = pivot.index;
        for (path, content) in [
            (
                format!("xl/pivotTables/pivotTable{number}.xml"),
                pivot.definition,
            ),
            (
                format!("xl/pivotCache/pivotCacheDefinition{number}.xml"),
                pivot.cache,
            ),
            (
                format!("xl/pivotCache/pivotCacheRecords{number}.xml"),
                pivot.records,
            ),
            (
                format!("xl/pivotTables/_rels/pivotTable{number}.xml.rels"),
                format!(
                    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdCache\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition\" Target=\"../pivotCache/pivotCacheDefinition{number}.xml\"/></Relationships>"
                ),
            ),
            (
                format!("xl/pivotCache/_rels/pivotCacheDefinition{number}.xml.rels"),
                format!(
                    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdRecords\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheRecords\" Target=\"pivotCacheRecords{number}.xml\"/></Relationships>"
                ),
            ),
        ] {
            zip.start_file(path)?;
            zip.write_all(content.as_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    let bytes = zip.finish()?;
    Ok((bytes, stats))
}

/// Build a shared strings table from all text cell values across all sheets.
///
/// Return the total reference count and stable zero-based indices by string.
fn build_shared_strings<'a>(
    wb: &'a Workbook,
    stats: &mut XlsxExportStats,
) -> (usize, BTreeMap<&'a str, usize>) {
    // Only plain text cells reference the shared table. Formula caches are inline.
    let mut strings = BTreeMap::new();
    let mut count = 0;
    for cell in wb.sheets.iter().flat_map(|s| s.cells.values()) {
        stats.shared_string_cell_visits += 1;
        if let CellValue::Text(s) = &cell.value
            && cell.formula.is_none()
            && cell.text_runs.is_empty()
        {
            count += 1;
            strings.insert(s.as_str(), 0);
        }
    }
    for (i, index) in strings.values_mut().enumerate() {
        *index = i;
    }
    (count, strings)
}

const DATE_FIELDS: [&str; 6] = ["year", "month", "day", "hour", "minute", "second"];

fn append_filter(
    xml: &mut String,
    filter: &AutoFilter,
    mask: &syntra_doc_engine::calc::FilterMask,
    styles: &styles::Styles,
) {
    use std::fmt::Write;
    let range = &filter.range;
    write!(
        xml,
        r#"<autoFilter ref="{}:{}">"#,
        range.start.to_a1(),
        range.end.to_a1()
    )
    .unwrap();
    for (&col, rule) in &filter.columns {
        write!(xml, r#"<filterColumn colId="{}">"#, col - range.start.col).unwrap();
        match rule {
            FilterRule::Color(color) => {
                write!(
                    xml,
                    r#"<colorFilter cellColor="{}" dxfId="{}"/>"#,
                    u8::from(!color.font),
                    styles.color_id(*color)
                )
                .unwrap();
            }
            FilterRule::Rank {
                top,
                percent,
                amount,
            } => {
                write!(
                    xml,
                    r#"<top10 top="{}" percent="{}" val="{amount}""#,
                    u8::from(*top),
                    u8::from(*percent)
                )
                .unwrap();
                if let Some(value) = mask.rank_threshold(col) {
                    write!(xml, r#" filterVal="{value}""#).unwrap();
                }
                xml.push_str("/>");
            }
            FilterRule::Values {
                values,
                dates,
                blank,
            } => {
                write!(xml, r#"<filters blank="{}">"#, u8::from(*blank)).unwrap();
                for value in values {
                    write!(xml, r#"<filter val="{}"/>"#, escape_xml(value)).unwrap();
                }
                for group in dates {
                    let parts = group.components();
                    write!(
                        xml,
                        r#"<dateGroupItem dateTimeGrouping="{}""#,
                        DATE_FIELDS[parts.len() - 1]
                    )
                    .unwrap();
                    for (key, number) in DATE_FIELDS.iter().zip(parts) {
                        write!(xml, r#" {key}="{number}""#).unwrap();
                    }
                    xml.push_str("/>");
                }
                xml.push_str("</filters>");
            }
            FilterRule::Custom { and, predicates } => {
                write!(xml, r#"<customFilters and="{}">"#, u8::from(*and)).unwrap();
                for predicate in predicates {
                    let op = match predicate.operator {
                        Comparison::Equal => "equal",
                        Comparison::NotEqual => "notEqual",
                        Comparison::LessThan => "lessThan",
                        Comparison::LessThanOrEqual => "lessThanOrEqual",
                        Comparison::GreaterThan => "greaterThan",
                        Comparison::GreaterThanOrEqual => "greaterThanOrEqual",
                    };
                    write!(
                        xml,
                        r#"<customFilter operator="{op}" val="{}"/>"#,
                        escape_xml(&predicate.value)
                    )
                    .unwrap();
                }
                xml.push_str("</customFilters>");
            }
        }
        xml.push_str("</filterColumn>");
    }
    xml.push_str("</autoFilter>");
}

fn sheet_to_xml(
    sheet: &Sheet,
    ss_index: &BTreeMap<&str, usize>,
    styles: &styles::Styles,
    sheet_number: usize,
    date1904: bool,
    has_notes: bool,
    stats: &mut XlsxExportStats,
) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
"#,
    );
    if sheet
        .auto_filter
        .as_ref()
        .is_some_and(|filter| !filter.columns.is_empty())
    {
        xml.push_str(r#"<sheetPr filterMode="1"/>"#);
    }
    xml.push_str("<sheetViews><sheetView workbookViewId=\"0\">");
    if sheet.frozen_rows > 0 || sheet.frozen_cols > 0 {
        let top_left = CellRef::new(sheet.frozen_rows, sheet.frozen_cols).to_a1();
        let pane = if sheet.frozen_rows > 0 && sheet.frozen_cols > 0 {
            "bottomRight"
        } else if sheet.frozen_rows > 0 {
            "bottomLeft"
        } else {
            "topRight"
        };
        xml.push_str(&format!(
            "<pane xSplit=\"{}\" ySplit=\"{}\" topLeftCell=\"{top_left}\" activePane=\"{pane}\" state=\"frozen\"/>",
            sheet.frozen_cols, sheet.frozen_rows
        ));
    }
    xml.push_str("</sheetView></sheetViews>");
    let width = sheet
        .default_column_width
        .filter(|v| v.is_finite() && *v >= 0.);
    let height = sheet
        .default_row_height
        .filter(|v| v.is_finite() && *v >= 0.);
    if width.is_some() || height.is_some() {
        let w = width
            .map(|w| format!(" defaultColWidth=\"{}\"", f64::from(w) / styles.digit_width))
            .unwrap_or_default();
        let h = height.unwrap_or(24.) * 0.75;
        xml.push_str(&format!("<sheetFormatPr defaultRowHeight=\"{h}\"{w}/>"));
    }
    if !sheet.column_widths.is_empty() || !sheet.hidden_columns.is_empty() {
        xml.push_str("<cols>");
        let columns: std::collections::BTreeSet<_> = sheet
            .column_widths
            .keys()
            .chain(&sheet.hidden_columns)
            .copied()
            .collect();
        for col in columns {
            if col >= 16_384 {
                continue;
            }
            let hidden = sheet.hidden_columns.contains(&col);
            let width = sheet.column_widths.get(&col).filter(|w| w.is_finite());
            if hidden || width.is_some() {
                let n = col + 1;
                xml.push_str(&format!("<col min=\"{n}\" max=\"{n}\""));
                if let Some(w) = width {
                    xml.push_str(&format!(
                        " width=\"{}\" customWidth=\"1\"",
                        (f64::from(*w) / styles.digit_width).max(0.)
                    ));
                }
                if hidden {
                    xml.push_str(" hidden=\"1\"");
                }
                xml.push_str("/>");
            }
        }
        xml.push_str("</cols>");
    }
    xml.push_str("<sheetData>");

    let mask = sheet.filter_mask(date1904);
    if sheet.auto_filter.is_some()
        || !sheet.cells.is_empty()
        || !sheet.row_heights.is_empty()
        || !sheet.hidden_rows.is_empty()
    {
        if sheet
            .auto_filter
            .as_ref()
            .is_some_and(|filter| !filter.columns.is_empty())
        {
            stats.worksheet_grouping_cell_visits += sheet.cells.len();
        }
        let mut excluded = mask.hidden_rows().peekable();
        // Stream filtered blank rows separately from stored rows.
        let mut rows: BTreeMap<u32, Vec<(u32, &Cell)>> = BTreeMap::new();
        for &row in &sheet.hidden_rows {
            if mask.hidden(row) {
                stats.overlapping_hidden_rows += 1;
                stats
                    .first_hidden_overlap
                    .get_or_insert((sheet_number, row + 1));
            }
            if row < CellRef::WORKSHEET_ROWS {
                rows.entry(row).or_default();
            }
        }
        for (&row, &height) in &sheet.row_heights {
            if row < CellRef::WORKSHEET_ROWS && height.is_finite() && height >= 0.0 {
                rows.entry(row).or_default();
            }
        }
        for (reference, cell) in &sheet.cells {
            stats.worksheet_grouping_cell_visits += 1;
            rows.entry(reference.row)
                .or_default()
                .push((reference.col, cell));
        }
        let mut emit_blanks = |xml: &mut String, until: u32| {
            use std::fmt::Write;
            while let Some(row) = excluded.next_if(|r| *r < until) {
                write!(xml, r#"<row r="{}" hidden="1"/>"#, row + 1).unwrap();
            }
            excluded.next_if(|r| *r == until);
        };
        for (row, mut row_cells) in rows {
            emit_blanks(&mut xml, row);
            row_cells.sort_by_key(|(col, _)| *col);
            let height = sheet
                .row_heights
                .get(&row)
                .filter(|height| height.is_finite() && **height >= 0.0)
                .map(|height| format!(" ht=\"{}\" customHeight=\"1\"", height * 0.75))
                .unwrap_or_default();
            let hidden = if sheet.hidden_rows.contains(&row) || mask.hidden(row) {
                " hidden=\"1\""
            } else {
                ""
            };
            xml.push_str(&format!("<row r=\"{}\"{height}{hidden}>", row + 1)); // 1-based row number

            for (col, cell) in &row_cells {
                stats.worksheet_cell_visits += 1;
                let cell_ref = CellRef::new(row, *col).to_a1();

                let cell_start = xml.len();
                match (&cell.value, &cell.formula) {
                    // Formula cell — emit <f> and optionally a cached <v>.
                    (_, Some(formula)) => {
                        let value_type = match &cell.value {
                            CellValue::Text(_) | CellValue::Date(_) => " t=\"str\"",
                            CellValue::Boolean(_) => " t=\"b\"",
                            CellValue::Error(_) => " t=\"e\"",
                            _ => "",
                        };
                        let dynamic = dynamic_anchor(cell);
                        let metadata = if dynamic { r#" cm="1""# } else { "" };
                        xml.push_str(&format!(r#"<c r="{cell_ref}"{value_type}{metadata}>"#));
                        if let Some(array) = cell.array.or_else(|| {
                            dynamic.then_some(ArrayFormula::Dynamic { rows: 1, cols: 1 })
                        }) {
                            let end = array
                                .end(&CellRef::new(row, *col))
                                .expect("validated array dimensions")
                                .to_a1();
                            let range = if end == cell_ref {
                                cell_ref.clone()
                            } else {
                                format!("{cell_ref}:{end}")
                            };
                            xml.push_str(&format!(r#"<f t="array" ref="{range}">"#));
                        } else {
                            xml.push_str("<f>");
                        }
                        xml.push_str(&escape_xml(&excel_formula(formula.trim_start_matches('='))));
                        xml.push_str("</f>");
                        // If there is a cached value, emit it.
                        match &cell.value {
                            CellValue::Number(n) => {
                                xml.push_str(&format!("<v>{}</v>", n));
                            }
                            CellValue::Text(s) | CellValue::Date(s) => {
                                // For formula cells with text results, inline the
                                // string rather than using the shared strings table.
                                xml.push_str(&format!(
                                    "<v>{}</v>",
                                    escape_xml(&external_import::encode(s))
                                ));
                            }
                            CellValue::Error(error) => {
                                xml.push_str(&format!("<v>{}</v>", xlsx_error_value(error)));
                            }
                            CellValue::Boolean(value) => {
                                xml.push_str(if *value { "<v>1</v>" } else { "<v>0</v>" })
                            }
                            _ => {}
                        }
                        xml.push_str("</c>");
                    }
                    // Number
                    (CellValue::Number(n), None) => {
                        xml.push_str(&format!("<c r=\"{}\" t=\"n\"><v>{}</v></c>", cell_ref, n));
                    }
                    // Text — reference shared string
                    (CellValue::Text(s), None) if !cell.text_runs.is_empty() => {
                        use syntra_doc_engine::calc::{RunColor, TextRun};
                        xml.push_str(&format!("<c r=\"{cell_ref}\" t=\"inlineStr\"><is>"));
                        for (part, color) in TextRun::parts(s, &cell.text_runs) {
                            xml.push_str("<r>");
                            match color {
                                RunColor::Inherit => (),
                                RunColor::Automatic => {
                                    xml.push_str("<rPr><color auto=\"1\"/></rPr>")
                                }
                                RunColor::Rgb([r, g, b]) => xml.push_str(&format!(
                                    "<rPr><color rgb=\"FF{r:02X}{g:02X}{b:02X}\"/></rPr>"
                                )),
                            }
                            xml.push_str(&format!(
                                "<t xml:space=\"preserve\">{}</t></r>",
                                escape_xml(&external_import::encode(part))
                            ));
                        }
                        xml.push_str("</is></c>");
                    }
                    (CellValue::Text(s), None) => {
                        if let Some(idx) = ss_index.get(s.as_str()) {
                            xml.push_str(&format!(
                                "<c r=\"{}\" t=\"s\"><v>{}</v></c>",
                                cell_ref, idx
                            ));
                        }
                    }
                    // Boolean
                    (CellValue::Boolean(b), None) => {
                        xml.push_str(&format!(
                            "<c r=\"{}\" t=\"b\"><v>{}</v></c>",
                            cell_ref,
                            if *b { 1 } else { 0 }
                        ));
                    }
                    // ISO 8601 dates retain their type and number format.
                    (CellValue::Date(d), None) => {
                        xml.push_str(&format!(
                            "<c r=\"{}\" t=\"d\"><v>{}</v></c>",
                            cell_ref,
                            escape_xml(d)
                        ));
                    }
                    // Error — store as error type
                    (CellValue::Error(e), None) => {
                        xml.push_str(&format!(
                            "<c r=\"{}\" t=\"e\"><v>{}</v></c>",
                            cell_ref,
                            xlsx_error_value(e)
                        ));
                    }
                    // Empty
                    (CellValue::Empty, None) => xml.push_str(&format!("<c r=\"{cell_ref}\"/>")),
                }
                if xml.len() > cell_start {
                    stats.emitted_cells += 1;
                    if let Some(style) = styles.index(&cell.format) {
                        xml.insert_str(cell_start + 2, &format!(" s=\"{style}\""));
                    }
                }
            }

            xml.push_str("</row>");
        }
        emit_blanks(&mut xml, CellRef::WORKSHEET_ROWS);
    }

    xml.push_str("</sheetData>");
    if let Some(filter) = &sheet.auto_filter {
        append_filter(&mut xml, filter, &mask, styles);
    }
    if !sheet.merged_cells.is_empty() {
        xml.push_str(&format!(
            "<mergeCells count=\"{}\">",
            sheet.merged_cells.len()
        ));
        for range in &sheet.merged_cells {
            let start = range.start.to_a1();
            let end = range.end.to_a1();
            xml.push_str(&format!("<mergeCell ref=\"{start}:{end}\"/>"));
        }
        xml.push_str("</mergeCells>");
    }
    // Calc drops duplicate conditionalFormatting blocks with the same sqref.
    // Keep dxf indices workbook-wide but rank rules per worksheet.
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (index, conditional) in sheet.conditional_formats.iter().enumerate().rev() {
        let range = format!(
            "{}:{}",
            conditional.range_start.to_a1(),
            conditional.range_end.to_a1()
        );
        groups
            .entry(range)
            .or_default()
            .push((index, &conditional.rule));
    }
    for (range, rules) in groups {
        xml.push_str(&format!(r#"<conditionalFormatting sqref="{range}">"#));
        for (index, rule) in rules {
            let (rule_type, operator, formulas) = conditional_rule_xml(rule);
            xml.push_str(&format!(
                r#"<cfRule type="{rule_type}" dxfId="{}" priority="{}"{operator}>{formulas}</cfRule>"#,
                styles.conditional_id(&sheet.conditional_formats[index].format),
                sheet.conditional_formats.len() - index
            ));
        }
        xml.push_str("</conditionalFormatting>");
    }
    if !sheet.data_validations.is_empty() {
        xml.push_str(&format!(
            "<dataValidations count=\"{}\">",
            sheet.data_validations.len()
        ));
        for validation in &sheet.data_validations {
            xml.push_str(&data_validation_xml(validation));
        }
        xml.push_str("</dataValidations>");
    }
    if !sheet.charts.is_empty() || !sheet.images.is_empty() {
        xml.push_str("<drawing r:id=\"rIdDrawing\"/>");
    }
    if has_notes {
        xml.push_str(r#"<legacyDrawing r:id="rIdNotes"/>"#);
    }
    xml.push_str("</worksheet>");
    xml
}

fn differential_format_xml(format: &syntra_doc_engine::calc::CellFormat) -> String {
    let mut xml = String::from("<dxf>");
    if format.bold
        || format.italic
        || format.font_family.is_some()
        || format.font_size.is_some()
        || format.text_color.is_some()
    {
        xml.push_str("<font>");
        if format.bold {
            xml.push_str("<b/>");
        }
        if format.italic {
            xml.push_str("<i/>");
        }
        if let Some(font) = &format.font_family {
            xml.push_str(&format!("<name val=\"{}\"/>", escape_xml(font)));
        }
        if let Some(size) = format.font_size {
            xml.push_str(&format!("<sz val=\"{size}\"/>"));
        }
        if let Some(color) = &format.text_color {
            xml.push_str(&format!(
                "<color rgb=\"FF{}\"/>",
                escape_xml(color.trim_start_matches('#'))
            ));
        }
        xml.push_str("</font>");
    }
    if let Some(color) = &format.bg_color {
        xml.push_str(&format!(
            "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{0}\"/><bgColor rgb=\"FF{0}\"/></patternFill></fill>",
            escape_xml(color.trim_start_matches('#'))
        ));
    }
    xml.push_str("</dxf>");
    xml
}

fn conditional_rule_xml(rule: &ConditionalRule) -> (&'static str, String, String) {
    match rule {
        ConditionalRule::GreaterThan(value) => (
            "cellIs",
            " operator=\"greaterThan\"".into(),
            format!("<formula>{value}</formula>"),
        ),
        ConditionalRule::LessThan(value) => (
            "cellIs",
            " operator=\"lessThan\"".into(),
            format!("<formula>{value}</formula>"),
        ),
        ConditionalRule::Between(low, high) => (
            "cellIs",
            " operator=\"between\"".into(),
            format!("<formula>{low}</formula><formula>{high}</formula>"),
        ),
        ConditionalRule::EqualTo(value) => (
            "cellIs",
            " operator=\"equal\"".into(),
            if value.parse::<f64>().is_ok() {
                format!("<formula>{}</formula>", escape_xml(value))
            } else {
                format!("<formula>\"{}\"</formula>", escape_xml(value))
            },
        ),
        ConditionalRule::ContainsText(value) => (
            "containsText",
            format!(" text=\"{}\"", escape_xml(value)),
            format!(
                "<formula>NOT(ISERROR(SEARCH(\"{}\",A1)))</formula>",
                escape_xml(value)
            ),
        ),
        ConditionalRule::IsEmpty => (
            "containsBlanks",
            String::new(),
            "<formula>LEN(TRIM(A1))=0</formula>".into(),
        ),
        ConditionalRule::IsNotEmpty => (
            "notContainsBlanks",
            String::new(),
            "<formula>LEN(TRIM(A1))&gt;0</formula>".into(),
        ),
    }
}

fn data_validation_xml(validation: &syntra_doc_engine::calc::DataValidation) -> String {
    let range = format!(
        "{}:{}",
        validation.range_start.to_a1(),
        validation.range_end.to_a1()
    );
    let (kind, operator, formula1, formula2) = match &validation.rule {
        ValidationRule::WholeNumberBetween(low, high) => {
            ("whole", "between", low.to_string(), Some(high.to_string()))
        }
        ValidationRule::DecimalBetween(low, high) => (
            "decimal",
            "between",
            low.to_string(),
            Some(high.to_string()),
        ),
        ValidationRule::List(values) => (
            "list",
            "between",
            format!("\"{}\"", values.join(",").replace('"', "\"\"")),
            None,
        ),
        ValidationRule::DateBetween(low, high) => {
            ("date", "between", low.to_string(), Some(high.to_string()))
        }
        ValidationRule::TextLengthBetween(low, high) => (
            "textLength",
            "between",
            low.to_string(),
            Some(high.to_string()),
        ),
        ValidationRule::CustomFormula(formula) => (
            "custom",
            "between",
            formula.trim_start_matches('=').to_owned(),
            None,
        ),
    };
    let mut xml = format!(
        "<dataValidation type=\"{kind}\" operator=\"{operator}\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" sqref=\"{range}\""
    );
    if let Some(message) = &validation.input_message {
        xml.push_str(&format!(" prompt=\"{}\"", escape_xml(message)));
    }
    if let Some(message) = &validation.error_message {
        xml.push_str(&format!(" error=\"{}\"", escape_xml(message)));
    }
    xml.push_str(&format!("><formula1>{}</formula1>", escape_xml(&formula1)));
    if let Some(formula) = formula2 {
        xml.push_str(&format!("<formula2>{}</formula2>", escape_xml(&formula)));
    }
    xml.push_str("</dataValidation>");
    xml
}

fn drawing_xml(sheet: &Sheet, chart_offset: usize) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    );
    for (index, chart) in sheet.charts.iter().enumerate() {
        if let Some(position) = &chart.drawing {
            xml.push_str(&drawing_anchor_open(&chart.anchor_start, position));
            xml.push_str(&format!("<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{}\" name=\"{}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart r:id=\"rIdChart{}\"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:oneCellAnchor>",index+2,escape_xml(&chart.title),chart_offset+index+1));
            continue;
        }
        xml.push_str(&format!(
            "<xdr:twoCellAnchor><xdr:from><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{}\" name=\"{}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart r:id=\"rIdChart{}\"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor>",
            chart.anchor_start.col,
            chart.anchor_start.row,
            chart.anchor_end.col,
            chart.anchor_end.row,
            index + 2,
            escape_xml(&chart.title),
            chart_offset + index + 1,
        ));
    }
    for (index, image) in sheet.images.iter().enumerate() {
        xml.push_str(&drawing_anchor_open(&image.anchor_start, &image.drawing));
        let crop = |i: usize| (f64::from(image.crop[i]).clamp(0., 0.99) * 100000.).round() as u32;
        let rotation = if image.rotation.is_finite() {
            (f64::from(image.rotation) * 60000.) as i64
        } else {
            0
        };
        xml.push_str(&format!("<xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"{}\" name=\"{}\"/><xdr:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"rIdImage{}\"/><a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:xfrm rot=\"{rotation}\"><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic><xdr:clientData/></xdr:oneCellAnchor>",sheet.charts.len()+index+2,escape_xml(&image.name),index+1,crop(0),crop(1),crop(2),crop(3),(f64::from(image.drawing.width)*9525.).max(1.) as u64,(f64::from(image.drawing.height)*9525.).max(1.) as u64));
    }
    xml.push_str("</xdr:wsDr>");
    xml
}

fn drawing_anchor_open(
    start: &CellRef,
    position: &syntra_doc_engine::calc::SheetDrawingPosition,
) -> String {
    let emu = |n: f32| {
        if n.is_finite() {
            (f64::from(n).clamp(0., 100000.) * 9525.).round() as u64
        } else {
            0
        }
    };
    format!(
        "<xdr:oneCellAnchor><xdr:from><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:from><xdr:ext cx=\"{}\" cy=\"{}\"/>",
        start.col,
        emu(position.offset_x),
        start.row,
        emu(position.offset_y),
        emu(position.width).max(1),
        emu(position.height).max(1)
    )
}
fn drawing_relationships_xml(sheet: &Sheet, chart_offset: usize, sheet_number: usize) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for index in 0..sheet.charts.len() {
        let chart_number = chart_offset + index + 1;
        xml.push_str(&format!(
            "<Relationship Id=\"rIdChart{chart_number}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" Target=\"../charts/chart{chart_number}.xml\"/>"
        ));
    }
    for index in 0..sheet.images.len() {
        xml.push_str(&format!("<Relationship Id=\"rIdImage{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/sheet{}_image{}.png\"/>",index+1,sheet_number,index+1));
    }
    xml.push_str("</Relationships>");
    xml
}

fn sheet_chart_xml(
    chart: &SheetChart,
    sheet: &Sheet,
    workbook: &Workbook,
    lookup: impl Fn(Option<uuid::Uuid>, &str) -> Option<syntra_doc_engine::calc::NamedRange>,
    stats: &mut XlsxExportStats,
    remaining: &mut usize,
) -> Result<String, String> {
    use syntra_doc_engine::slides::ChartType;
    let resolved = workbook.chart_data_by_name(sheet, chart, (*remaining).min(100_000), lookup)?;
    let cached = chart.cached_data.as_ref().map_or(0, |data| {
        data.datasets.iter().fold(data.labels.len(), |sum, s| {
            sum.saturating_add(s.values.len())
                .saturating_add(s.x_values.as_ref().map_or(0, Vec::len))
        })
    });
    *remaining = remaining
        .checked_sub(resolved.lookups.max(cached))
        .ok_or("Chart point expansion budget exceeded")?;
    stats.chart_cell_lookups += resolved.lookups;
    let kind = match chart.chart_type {
        SheetChartType::Bar => ChartType::Bar,
        SheetChartType::Line => ChartType::Line,
        SheetChartType::Pie => ChartType::Pie,
        SheetChartType::Area => ChartType::Area,
        SheetChartType::Doughnut => ChartType::Doughnut,
        SheetChartType::Scatter => ChartType::Scatter,
    };
    crate::pptx::chart::chart_xml(
        kind,
        &resolved.data,
        crate::pptx::chart::Source::Worksheet {
            owner: Some(&sheet.name),
            workbook,
            bindings: &chart.sources(),
            categories: &resolved.categories,
        },
    )
}

/// SpreadsheetML has no circular-reference error token. Keep the diagnostic
/// in the native workbook and use a portable error for the worksheet cache.
fn xlsx_error_value(error: &str) -> &str {
    // Diagnostics such as parser messages cannot be written as SpreadsheetML error codes.
    match error {
        "#DIV/0!" | "#N/A" | "#NAME?" | "#NULL!" | "#NUM!" | "#REF!" | "#GETTING_DATA" => error,
        _ => "#VALUE!",
    }
}

/// Escape characters that are special in XML.
fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

// ---------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------

/// Parse a `.xlsx` byte vector into a [`Workbook`].
pub fn xlsx_to_workbook(
    bytes: &[u8],
) -> Result<Workbook, syntra_doc_engine::diagnostic::Diagnostic> {
    read_with_chart_references(bytes).map(|(book, _)| book)
}

pub(crate) fn read_with_chart_references(
    bytes: &[u8],
) -> Result<(Workbook, ChartReferences), syntra_doc_engine::diagnostic::Diagnostic> {
    use syntra_doc_engine::diagnostic::{Category, Diagnostic};
    let mut package = crate::ooxml::validate(bytes, crate::ExportFormat::Xlsx)?;
    let (root, links) = package.read_main()?;
    let crate::ooxml::Package {
        mut archive,
        main,
        strict,
        extended_properties,
        ..
    } = package;
    let invalid =
        |location: &str, msg: String| Diagnostic::new(Category::InvalidModel, &main, location, msg);
    if root.name != "workbook" {
        return Err(invalid("/", "Expected workbook root".into()));
    }
    let sheets = root
        .child("sheets")
        .map_or(&[][..], |s| s.children.as_slice());
    if sheets.is_empty() {
        return Err(Diagnostic::new(
            Category::MissingSheet,
            &main,
            "sheets",
            "Workbook contains no worksheets",
        ));
    }
    let mut wb = Workbook {
        id: uuid::Uuid::new_v4(),
        title: String::new(),
        sheets: Vec::with_capacity(sheets.len()),
        named_ranges: Vec::new(),
        pivot_tables: Vec::new(),
        metadata: Default::default(),
    };

    wb.metadata.extended_properties = extended_properties;
    if strict {
        wb.metadata
            .import_warnings
            .push(crate::ooxml::STRICT_CONVERSION.into());
    }
    let mut paths = Vec::with_capacity(sheets.len());
    let mut seen = std::collections::HashSet::new();
    for entry in sheets {
        let name = entry
            .attr("name")
            .filter(|_| entry.name == "sheet")
            .ok_or_else(|| invalid("sheets", "Missing worksheet name".into()))?;
        let mut sheet = Sheet::new(name.into());
        sheet.visibility = match entry.attr("state").unwrap_or("visible") {
            "visible" => SheetVisibility::Visible,
            "hidden" => SheetVisibility::Hidden,
            "veryHidden" => SheetVisibility::VeryHidden,
            state => {
                return Err(invalid(
                    name,
                    format!("Invalid worksheet visibility {state}"),
                ));
            }
        };
        let path = entry
            .attr("r:id")
            .and_then(|id| links.get(id))
            .filter(|r| !r.external && r.kind.ends_with("/worksheet") && seen.insert(&r.target))
            .ok_or_else(|| {
                Diagnostic::new(
                    Category::InvalidRelationship,
                    &main,
                    name,
                    "Unresolved or duplicate worksheet relationship",
                )
            })?;
        if archive.index_for_name(&path.target).is_none() {
            return Err(Diagnostic::new(
                Category::MissingPart,
                &path.target,
                name,
                "Missing worksheet part",
            ));
        }
        paths.push(path.target.as_str());
        wb.sheets.push(sheet);
    }
    let first_visible = wb.validate_sheets().map_err(|msg| invalid("sheets", msg))?;
    wb.title = wb.sheets[first_visible].name.clone();
    let strings = external_import::shared_strings(&mut archive, &main, &links)?;
    let references = external_import::read(&mut archive, &root, &links, &paths, strings, &mut wb)
        .map_err(|msg| invalid("sheets", msg))?;
    crate::ooxml_import::model_budget(&wb)
        .map_err(|msg| Diagnostic::new(Category::ResourceLimit, &main, "workbook", msg))?;
    Ok((wb, references))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use syntra_doc_engine::calc::{CellRef, CellValue, MergedRange, PivotTable, Workbook};
    use zip::ZipArchive;

    #[test]
    fn standard_pivot_roundtrip_recovers_materialized_rows() {
        let mut book = Workbook::new("Saved".into());
        let source = &mut book.sheets[0];
        source.set_cell(0, 0, CellValue::Text("Region".into()));
        source.set_cell(0, 1, CellValue::Text("Amount".into()));
        source.set_cell(1, 0, CellValue::Text("East".into()));
        source.set_cell(1, 1, CellValue::Number(7.));
        let (pivot, mut target) = PivotTable::summary(
            source,
            MergedRange {
                start: CellRef::new(0, 0),
                end: CellRef::new(1, 1),
            },
            "Summary".into(),
        )
        .unwrap();
        target.set_cell(2, 0, CellValue::Text("Keep".into()));
        book.pivot_tables.push(pivot);
        book.sheets.push(target);

        let bytes = workbook_to_xlsx(&book).unwrap();
        let mut restored = xlsx_to_workbook(&bytes).unwrap();
        assert_eq!(restored.pivot_tables[0].output_rows, 1);
        restored.sheets[0].set_cell(1, 1, CellValue::Number(12.));
        restored.refresh_pivot(restored.pivot_tables[0].id).unwrap();
        assert!(matches!(
            restored.sheets[1].get_cell(1, 1).unwrap().value,
            CellValue::Number(12.)
        ));
        assert!(
            matches!(&restored.sheets[1].get_cell(2, 0).unwrap().value, CellValue::Text(s) if s == "Keep")
        );
    }

    #[test]
    fn test_xlsx_generation() {
        let mut wb = Workbook::new("Test".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Text("Hello".into()));
        wb.sheets[0].set_cell(0, 1, CellValue::Number(42.0));
        let bytes = workbook_to_xlsx(&wb).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_xlsx_with_boolean() {
        let mut wb = Workbook::new("Bool Test".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Boolean(true));
        wb.sheets[0].set_cell(1, 0, CellValue::Boolean(false));
        let bytes = workbook_to_xlsx(&wb).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_xlsx_with_formula() {
        let mut wb = Workbook::new("Formula Test".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Number(10.0));
        wb.sheets[0].set_cell(1, 0, CellValue::Number(20.0));
        wb.sheets[0].set_formula(2, 0, "SUM(A1:A2)".to_string());
        wb.sheets[0].set_cell(2, 0, CellValue::Number(30.0));
        let bytes = workbook_to_xlsx(&wb).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_xlsx_multiple_sheets() {
        let mut wb = Workbook::new("Multi Sheet".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Text("Sheet1 Data".into()));
        wb.add_sheet("Sheet2".to_string());
        wb.sheets[1].set_cell(0, 0, CellValue::Text("Sheet2 Data".into()));
        let bytes = workbook_to_xlsx(&wb).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_xlsx_contains_expected_files() {
        let mut wb = Workbook::new("Files Check".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Text("Test".into()));
        let bytes = workbook_to_xlsx(&wb).unwrap();

        let reader = std::io::Cursor::new(&bytes);
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        let expected_files = [
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            "xl/sharedStrings.xml",
            "xl/worksheets/sheet1.xml",
        ];
        for name in expected_files {
            assert!(
                archive.by_name(name).is_ok(),
                "Missing expected file: {}",
                name
            );
        }

        // Verify sharedStrings contains our text
        let mut ss_xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("xl/sharedStrings.xml").unwrap(),
            &mut ss_xml,
        )
        .unwrap();
        assert!(ss_xml.contains("Test"));
    }

    #[test]
    fn test_xlsx_empty_workbook() {
        let wb = Workbook::new("Empty".into());
        let bytes = workbook_to_xlsx(&wb).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_xlsx_roundtrip_multi_sheet() {
        let mut wb = Workbook::new("RT".into());
        wb.sheets[0].name = "Alpha".into();
        wb.sheets[0].set_cell(0, 0, CellValue::Text("Hello".into()));
        wb.sheets[0].set_cell(0, 1, CellValue::Number(42.0));
        wb.sheets[0].set_cell(1, 0, CellValue::Number(314.0 / 100.0));
        wb.add_sheet("Beta".to_string());
        wb.sheets[1].set_cell(0, 0, CellValue::Text("World".into()));
        wb.sheets[1].set_cell(2, 3, CellValue::Number(99.0));

        let bytes = workbook_to_xlsx(&wb).unwrap();
        let parsed = xlsx_to_workbook(&bytes).unwrap();

        assert_eq!(parsed.sheets.len(), 2);
        assert_eq!(parsed.sheets[0].name, "Alpha");
        assert_eq!(parsed.sheets[1].name, "Beta");

        match &parsed.sheets[0].get_cell(0, 0).unwrap().value {
            CellValue::Text(s) => assert_eq!(s, "Hello"),
            v => panic!("expected text, got {:?}", v),
        }
        match parsed.sheets[0].get_cell(0, 1).unwrap().value {
            CellValue::Number(n) => assert_eq!(n, 42.0),
            ref v => panic!("expected number, got {:?}", v),
        }
        match parsed.sheets[0].get_cell(1, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - (314.0 / 100.0)).abs() < 1e-9),
            ref v => panic!("expected number, got {:?}", v),
        }
        match &parsed.sheets[1].get_cell(0, 0).unwrap().value {
            CellValue::Text(s) => assert_eq!(s, "World"),
            v => panic!("expected text, got {:?}", v),
        }
        match parsed.sheets[1].get_cell(2, 3).unwrap().value {
            CellValue::Number(n) => assert_eq!(n, 99.0),
            ref v => panic!("expected number, got {:?}", v),
        }
    }

    #[test]
    fn test_xlsx_merged_cells_round_trip() {
        let mut wb = Workbook::new("Merged".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Text("Heading".into()));
        wb.sheets[0].merged_cells.push(MergedRange {
            start: CellRef::new(0, 0),
            end: CellRef::new(1, 2),
        });

        let bytes = workbook_to_xlsx(&wb).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut sheet_xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("xl/worksheets/sheet1.xml").unwrap(),
            &mut sheet_xml,
        )
        .unwrap();
        assert!(sheet_xml.contains(r#"<mergeCell ref="A1:C2"/>"#));
        drop(archive);

        let parsed = xlsx_to_workbook(&bytes).unwrap();
        assert_eq!(parsed.sheets[0].merged_cells.len(), 1);
        let merged = &parsed.sheets[0].merged_cells[0];
        assert_eq!(merged.start, CellRef::new(0, 0));
        assert_eq!(merged.end, CellRef::new(1, 2));
    }

    #[test]
    fn test_xlsx_to_workbook_from_bytes() {
        let mut wb = Workbook::new("Bytes".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Text("Foo".into()));
        wb.sheets[0].set_cell(0, 1, CellValue::Number(7.0));
        wb.sheets[0].set_cell(1, 1, CellValue::Boolean(true));

        let bytes: Vec<u8> = workbook_to_xlsx(&wb).unwrap();
        let parsed = xlsx_to_workbook(bytes.as_slice()).unwrap();

        assert_eq!(parsed.sheets.len(), 1);
        let s = &parsed.sheets[0];
        match &s.get_cell(0, 0).unwrap().value {
            CellValue::Text(t) => assert_eq!(t, "Foo"),
            v => panic!("expected text, got {:?}", v),
        }
        match s.get_cell(0, 1).unwrap().value {
            CellValue::Number(n) => assert_eq!(n, 7.0),
            ref v => panic!("expected number, got {:?}", v),
        }
    }

    #[test]
    fn test_shared_strings_dedup() {
        let mut wb = Workbook::new("Dedup".into());
        wb.sheets[0].set_cell(0, 0, CellValue::Text("same".into()));
        wb.sheets[0].set_cell(1, 0, CellValue::Text("same".into()));
        wb.sheets[0].set_cell(2, 0, CellValue::Text("different".into()));
        let (count, index) = build_shared_strings(&wb, &mut XlsxExportStats::default());
        assert_eq!(count, 3);
        assert_eq!(index.len(), 2);
        assert!(index.contains_key("same"));
        assert!(index.contains_key("different"));
    }

    #[test]
    fn spreadsheet_tools_are_emitted_and_round_trip() {
        use syntra_doc_engine::calc::{
            ConditionalFormat, DataValidation, NamedRange, SheetChart, SheetChartType,
            ValidationRule,
        };
        let mut wb = Workbook::new("Tools".into());
        let sheet_id = wb.sheets[0].id;
        wb.sheets[0].frozen_rows = 1;
        wb.sheets[0].frozen_cols = 1;
        wb.sheets[0].set_cell(0, 0, CellValue::Number(12.0));
        let format = syntra_doc_engine::calc::CellFormat {
            bg_color: Some("#FEE2E2".into()),
            ..Default::default()
        };
        wb.sheets[0].conditional_formats.push(ConditionalFormat {
            range_start: CellRef::new(0, 0),
            range_end: CellRef::new(9, 0),
            rule: ConditionalRule::GreaterThan(10.0),
            format,
        });
        wb.sheets[0].data_validations.push(DataValidation {
            range_start: CellRef::new(0, 1),
            range_end: CellRef::new(9, 1),
            rule: ValidationRule::List(vec!["Open".into(), "Closed".into()]),
            input_message: Some("Choose a status".into()),
            error_message: Some("Invalid status".into()),
        });
        wb.sheets[0].charts.push(SheetChart {
            drawing: None,
            id: uuid::Uuid::new_v4(),
            title: "Values".into(),
            chart_type: SheetChartType::Bar,
            source: syntra_doc_engine::calc::ChartSource::Selection {
                start: CellRef::new(0, 0),
                end: CellRef::new(9, 0),
            },
            anchor_start: CellRef::new(1, 3),
            anchor_end: CellRef::new(12, 10),
            cached_data: None,
        });
        wb.named_ranges.push(NamedRange::rectangle(
            "Values",
            sheet_id,
            CellRef::new(0, 0),
            CellRef::new(9, 0),
        ));

        let bytes = workbook_to_xlsx(&wb).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        assert!(archive.by_name("xl/charts/chart1.xml").is_ok());
        assert!(archive.by_name("xl/drawings/drawing1.xml").is_ok());
        let mut sheet_xml = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet_xml)
            .unwrap();
        assert!(sheet_xml.contains("state=\"frozen\""));
        assert!(sheet_xml.contains("<conditionalFormatting"));
        assert!(sheet_xml.contains("<dataValidations"));
        drop(archive);

        let imported = xlsx_to_workbook(&bytes).unwrap();
        assert_eq!(imported.named_ranges.len(), 1);
        assert_eq!(imported.sheets[0].conditional_formats.len(), 1);
        assert_eq!(imported.sheets[0].data_validations.len(), 1);
        assert_eq!(imported.sheets[0].charts.len(), 1);
    }
}
