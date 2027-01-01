//! Independent office fixture: values, styles, drawing positions and the print
//! path must survive import and ordinary XLSX export without a native cache.
use std::io::{Cursor, Read, Write};
use syntra_doc_engine::calc::{BorderStyle, CellValue, HAlign, format_cell_value};
use syntra_export::{pdf, xlsx};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const FIXTURE: &[u8] = include_bytes!("fixtures/render-audit.xlsx");

#[test]
fn external_dates_formats_and_drawing_anchors_survive_standard_round_trip() {
    let original = xlsx::xlsx_to_workbook(FIXTURE).unwrap();
    let sheet = &original.sheets[0];
    for (row, col) in [(4, 1), (4, 2), (9, 4)] {
        assert_eq!(
            sheet.effective_format(row, col).horizontal_align,
            HAlign::Right
        );
    }
    let date = sheet.get_cell(4, 1).unwrap();
    assert!(matches!(date.value, CellValue::Date(_)));
    assert_eq!(
        format_cell_value(&date.value, date.format.number_format.as_deref()).text,
        "2026-11-01"
    );
    let currency = sheet.get_cell(6, 2).unwrap();
    let display = format_cell_value(&currency.value, currency.format.number_format.as_deref());
    assert_eq!(display.text, "(¥300.00)");
    assert_eq!(display.color.as_deref(), Some("#FF0000"));
    assert_eq!(sheet.images.len(), 1);
    assert!(
        sheet.images[0]
            .data_url
            .starts_with("data:image/png;base64,")
    );
    assert!((sheet.images[0].drawing.width - 260.).abs() < 1.);
    assert!((sheet.images[0].drawing.height - 140.).abs() < 1.);
    assert_eq!(sheet.charts.len(), 1);
    assert!(sheet.charts[0].drawing.is_some());
    let encoded = xlsx::workbook_to_xlsx(&original).unwrap();
    let restored = xlsx::xlsx_to_workbook(&encoded).unwrap();
    let restored = &restored.sheets[0];
    assert_eq!(restored.images.len(), 1);
    assert_eq!(restored.images[0].data_url, sheet.images[0].data_url);
    assert_eq!(restored.charts.len(), 1);
    let before = sheet
        .drawing_layout(original.metadata.date1904)
        .chart_bounds(&sheet.charts[0]);
    let after = restored
        .drawing_layout(original.metadata.date1904)
        .chart_bounds(&restored.charts[0]);
    assert!(
        (before.0 - after.0).abs() < 1.
            && (before.1 - after.1).abs() < 1.
            && (before.2 - after.2).abs() < 1.
            && (before.3 - after.3).abs() < 1.
    );
    assert!(matches!(
        restored.get_cell(4, 1).unwrap().value,
        CellValue::Date(_)
    ));
}

#[test]
fn disjoint_areas_clip_drawings_in_sheet_coordinates_across_page_breaks() {
    let original = xlsx::xlsx_to_workbook(include_bytes!("fixtures/drawing-areas.xlsx")).unwrap();
    let bytes = xlsx::workbook_to_xlsx(&original).unwrap();
    for book in [original, xlsx::xlsx_to_workbook(&bytes).unwrap()] {
        let sheet = &book.sheets[0];
        assert_eq!(sheet.print_areas.len(), 2);
        assert_eq!(sheet.images.len(), 6);
        assert_eq!(sheet.charts.len(), 1);
        let print =
            pdf::document_to_print_html(&serde_json::to_value(&book).unwrap(), "calc").unwrap();
        let pages = print
            .html
            .split("class=\"sheet-page\"")
            .skip(1)
            .collect::<Vec<_>>();
        assert_eq!(pages.len(), 3);
        for (page, labels) in pages.iter().zip([
            vec!["corner", "enter", "leave", "pagebreak"],
            vec!["corner", "pagebreak"],
            vec!["corner", "second"],
        ]) {
            assert_eq!(
                page.matches("sheet-drawing sheet-image").count(),
                labels.len()
            );
            for name in labels {
                assert!(page.contains(&format!("aria-label=\"{name}\"")));
            }
            assert!(!page.contains("OMITTED"));
        }
        assert_eq!(print.html.matches("sheet-drawing sheet-chart").count(), 1);
        assert!(pages[2].contains("Regional sales"));
        assert!(pages[0].contains("left:-20px;top:-12px;width:60px;height:36px"));
        assert!(pages[1].contains("top:-24px;width:40px;height:64px"));
        assert!(pages[2].contains("left:-20px;top:0px;width:210px;height:94px"));
    }
}

#[test]
fn print_uses_pixel_widths_all_columns_and_anchored_images_and_charts() {
    let book = xlsx::xlsx_to_workbook(FIXTURE).unwrap();
    let print = pdf::document_to_print_html(&serde_json::to_value(&book).unwrap(), "calc").unwrap();
    assert_eq!(print.html.matches("<section class=\"sheet\"").count(), 2);
    assert!(print.html.contains("width:133px"));
    assert!(!print.html.contains("width:705px"));
    assert!(print.html.contains("(¥300.00)"));
    assert!(print.html.contains("2026-11-01"));
    assert!(print.html.contains("5.0%"));
    assert!(print.html.contains("10,792.59"));
    assert!(print.html.contains("sheet-drawing sheet-image"));
    assert!(print.html.contains("data:image/png;base64,"));
    assert!(print.html.contains("sheet-drawing sheet-chart"));
    assert!(print.html.contains("worksheet-chart-background"));
    assert!(print.html.contains("每月活动数量"));
    assert!(print.html.contains("white-space:pre-wrap"));
    assert!(print.html.contains("border-bottom:2pt double"));
}

#[test]
fn renamed_chart_title_overrides_the_imported_presentation_in_all_render_paths() {
    let mut book = xlsx::xlsx_to_workbook(FIXTURE).unwrap();
    book.sheets[0].charts[0].title = "Updated chart title".into();
    let data = book
        .chart_data(&book.sheets[0], &book.sheets[0].charts[0], 10_000)
        .unwrap()
        .data;
    assert_eq!(
        data.presentation.as_ref().unwrap().title.as_deref(),
        Some("Updated chart title")
    );
    let print = pdf::document_to_print_html(&serde_json::to_value(&book).unwrap(), "calc").unwrap();
    assert!(print.html.contains("Updated chart title"));
    assert!(!print.html.contains("每月活动数量"));
    let exported = xlsx::workbook_to_xlsx(&book).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(exported)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("xl/charts/chart1.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("Updated chart title"));
    assert!(!xml.contains("每月活动数量"));
}

#[test]
fn merged_cell_print_borders_include_the_hidden_edge_cells_without_mutating_them() {
    let book = xlsx::xlsx_to_workbook(FIXTURE).unwrap();
    let sheet = &book.sheets[1];
    let original = serde_json::to_value(sheet).unwrap();
    let anchor = &sheet.get_cell(8, 0).unwrap().format;
    assert!(anchor.borders.right.is_none() && anchor.borders.bottom.is_none());
    let effective = sheet.effective_format(8, 0);
    for edge in [
        &effective.borders.top,
        &effective.borders.left,
        &effective.borders.right,
        &effective.borders.bottom,
    ] {
        let edge = edge.as_ref().unwrap();
        assert_eq!(edge.style, BorderStyle::Medium);
        assert_eq!(edge.color, "#B45309");
    }
    assert_eq!(serde_json::to_value(sheet).unwrap(), original);
    let printed =
        pdf::document_to_print_html(&serde_json::to_value(&book).unwrap(), "calc").unwrap();
    assert!(printed.html.contains("border-right:1pt solid #B45309"));
    assert!(printed.html.contains("border-bottom:1pt solid #B45309"));
}

#[test]
fn conditional_fills_export_rgb_for_both_differential_fill_colors() {
    let book = xlsx::xlsx_to_workbook(FIXTURE).unwrap();
    let exported = xlsx::workbook_to_xlsx(&book).unwrap();
    let mut zip = ZipArchive::new(Cursor::new(exported)).unwrap();
    let mut xml = String::new();
    zip.by_name("xl/styles.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let differential = xml.split("<dxfs").nth(1).unwrap();
    assert!(
        differential.contains("<fgColor rgb=\"FFDCFCE7\"/>")
            && differential.contains("<bgColor rgb=\"FFDCFCE7\"/>")
    );
    assert!(!differential.contains("<bgColor indexed=\"64\"/>"));
}

fn alignment_fixture(horizontal: Option<&str>) -> Vec<u8> {
    alignment_fixture_inherited(horizontal, None)
}

fn alignment_fixture_inherited(horizontal: Option<&str>, base_horizontal: Option<&str>) -> Vec<u8> {
    let alignment = horizontal
        .map(|value| format!(" horizontal=\"{value}\""))
        .unwrap_or_default();
    let styles = format!(
        r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"><alignment{alignment} vertical="center"/></xf></cellXfs></styleSheet>"#
    );
    let styles = if let Some(value) = base_horizontal {
        styles.replace("<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>",&format!("<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"><alignment horizontal=\"{value}\"/></xf></cellStyleXfs>"))
    } else {
        styles
    };
    let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>123</v></c><c r="B1"><f>1+2</f></c><c r="C1" t="inlineStr"><is><t>123</t></is></c><c r="D1" t="d"><v>2026-11-01T00:00:00.000Z</v></c></row></sheetData></worksheet>"#;
    let mut source = ZipArchive::new(Cursor::new(FIXTURE)).unwrap();
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut part = source.by_index(index).unwrap();
        let name = part.name().unwrap().into_owned();
        if name.starts_with("customXml/") {
            continue;
        }
        let mut bytes = Vec::new();
        part.read_to_end(&mut bytes).unwrap();
        if name == "xl/styles.xml" {
            bytes = styles.as_bytes().to_vec();
        } else if name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml") {
            bytes = sheet.as_bytes().to_vec();
        }
        output
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        output.write_all(&bytes).unwrap();
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn general_alignment_follows_value_type_and_preserves_explicit_alignment() {
    for horizontal in [None, Some("general")] {
        let mut book = xlsx::xlsx_to_workbook(&alignment_fixture(horizontal)).unwrap();
        let sheet = &mut book.sheets[0];
        for col in 0..4 {
            assert_eq!(
                sheet.get_cell(0, col).unwrap().format.horizontal_align,
                HAlign::General
            );
        }
        for col in [0, 3] {
            assert_eq!(
                sheet.effective_format(0, col).horizontal_align,
                HAlign::Right
            );
        }
        assert_eq!(sheet.effective_format(0, 2).horizontal_align, HAlign::Left);
        assert!(matches!(
            sheet.get_cell(0, 2).unwrap().value,
            CellValue::Text(_)
        ));
        sheet.recalculate();
        assert!(matches!(
            sheet.get_cell(0, 1).unwrap().value,
            CellValue::Number(3.)
        ));
        assert_eq!(sheet.effective_format(0, 1).horizontal_align, HAlign::Right);
    }
    for (horizontal, expected) in [
        ("left", HAlign::Left),
        ("center", HAlign::Center),
        ("right", HAlign::Right),
    ] {
        let book = xlsx::xlsx_to_workbook(&alignment_fixture(Some(horizontal))).unwrap();
        for col in [0, 1, 2, 3] {
            assert_eq!(
                book.sheets[0]
                    .get_cell(0, col)
                    .unwrap()
                    .format
                    .horizontal_align,
                expected
            );
        }
    }
    for (horizontal, expected) in [(None, HAlign::Left), (Some("center"), HAlign::Center)] {
        let book =
            xlsx::xlsx_to_workbook(&alignment_fixture_inherited(horizontal, Some("left"))).unwrap();
        assert_eq!(
            book.sheets[0]
                .get_cell(0, 0)
                .unwrap()
                .format
                .horizontal_align,
            expected
        );
    }
}

#[test]
fn excessive_drawing_placements_and_far_anchor_print_expansion_are_bounded() {
    let mut source = ZipArchive::new(Cursor::new(FIXTURE)).unwrap();
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut part = source.by_index(index).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        part.read_to_end(&mut bytes).unwrap();
        if name == "xl/drawings/drawing1.xml" {
            let mut xml = String::from_utf8(bytes).unwrap();
            let end = xml.rfind("</").unwrap();
            let placements="<audit:oneCellAnchor xmlns:audit=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\"><audit:pic/></audit:oneCellAnchor>".repeat(1001);
            xml.insert_str(end, &placements);
            bytes = xml.into_bytes();
        }
        output
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        output.write_all(&bytes).unwrap();
    }
    let error = xlsx::xlsx_to_workbook(&output.finish().unwrap().into_inner()).unwrap_err();
    assert!(error.message.contains("1000-drawing"));
    let mut book = xlsx::xlsx_to_workbook(FIXTURE).unwrap();
    book.sheets[0].images[0].anchor_start.row = 1_000_000;
    let error =
        pdf::document_to_print_html(&serde_json::to_value(&book).unwrap(), "calc").unwrap_err();
    assert!(error.contains("500-page"));
    let picture = book.sheets[0].images[0].clone();
    book.sheets[0].images = vec![picture; 1001];
    assert!(
        xlsx::workbook_to_xlsx(&book)
            .unwrap_err()
            .contains("drawing-count")
    );
}

#[test]
fn date_system_and_numeric_formulas_survive_standard_roundtrip_and_print() {
    use syntra_doc_engine::calc::{Workbook, format_cell_in_system};
    for (date1904, expected) in [
        (
            false,
            [
                "1900-01-00",
                "1900-01-01",
                "1900-02-28",
                "1900-02-29",
                "1900-03-01",
            ],
        ),
        (
            true,
            [
                "1904-01-01",
                "1904-01-02",
                "1904-02-29",
                "1904-03-01",
                "1904-03-02",
            ],
        ),
    ] {
        let mut book = Workbook::new("dates".into());
        book.metadata.date1904 = date1904;
        let values = [0., 1., 59., 60., 61., 61. + 123. / 86_400_000.];
        let sheet = &mut book.sheets[0];
        for (i, value) in values.into_iter().enumerate() {
            let row = i as u32;
            sheet.set_cell(row, 0, CellValue::Number(value));
            sheet.set_formula(row, 1, format!("=A{}+0", row + 1));
            for col in 0..2 {
                sheet
                    .cells
                    .get_mut(&syntra_doc_engine::calc::CellRef::new(row, col))
                    .unwrap()
                    .format
                    .number_format = Some(
                    if i == 5 {
                        "yyyy-mm-dd hh:mm:ss.000"
                    } else {
                        "yyyy-mm-dd"
                    }
                    .into(),
                );
            }
        }
        book.recalculate();
        let mut imported = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
        assert_eq!(imported.metadata.date1904, date1904);
        imported.recalculate();
        let print =
            syntra_export::pdf::document_to_print_html(&serde_json::json!(imported), "calc")
                .unwrap();
        for (i, value) in values.into_iter().enumerate() {
            let text = if i == 5 {
                format!("{} 00:00:00.123", expected[4])
            } else {
                expected[i].into()
            };
            for col in 0..2 {
                let cell = imported.sheets[0].get_cell(i as u32, col).unwrap();
                assert!(matches!(cell.value,CellValue::Number(n) if (value-n).abs()<1e-12));
                assert_eq!(
                    format_cell_in_system(
                        &cell.value,
                        cell.format.number_format.as_deref(),
                        date1904
                    )
                    .text,
                    text
                );
            }
            assert!(print.html.contains(&text), "{text}");
        }
    }
}

const LINKED: &[u8] = include_bytes!("fixtures/linked-series.xlsx");

#[test]
fn linked_series_follow_stable_owners_and_never_retarget_a_deleted_range() {
    use syntra_doc_engine::calc::{AxisEdit, CellRef, SheetAxis, SheetEdit};
    let mut book = xlsx::xlsx_to_workbook(LINKED).unwrap();
    let source = book.sheets[1].id;
    let places = book.sheets[2].id;
    let report = book.sheets[0].id;
    let data = |book: &syntra_doc_engine::Workbook| {
        let s = &book.sheets[0];
        book.chart_data(s, &s.charts[0], 100_000).unwrap().data
    };
    book.sheets[1].set_cell(0, 1, CellValue::Text("Revised".into()));
    book.sheets[1].set_cell(2, 2, CellValue::Number(-3.5));
    book.sheets[2].set_cell(2, 0, CellValue::Text("North".into()));
    let live = data(&book);
    assert_eq!(live.datasets[0].name, "Revised");
    assert_eq!(live.datasets[1].values, [1., -3.5, 3.]);
    assert_eq!(live.labels, ["East", "North", "South"]);
    let html = pdf::document_to_print_html(&serde_json::to_value(&book).unwrap(), "calc")
        .unwrap()
        .html;
    let svg = html
        .split_once("sheet-drawing sheet-chart")
        .unwrap()
        .1
        .split_once("</svg>")
        .unwrap()
        .0;
    for label in ["Revised", "Returns", "North", "-3.5"] {
        assert!(
            svg.contains(&format!(">{label}</text>")),
            "{label} missing from {svg}"
        );
    }
    assert!(book.apply_axis_edit(report, AxisEdit::insert(SheetAxis::Row, 0, 2)));
    assert_eq!(book.sheets[0].charts[0].anchor_start, CellRef::new(3, 1));
    assert_eq!(data(&book).datasets[1].values, [1., -3.5, 3.]);
    assert!(book.apply_axis_edit(source, AxisEdit::delete(SheetAxis::Column, 1, 1)));
    let live = data(&book);
    assert!(live.datasets[0].values.is_empty());
    assert_eq!(live.datasets[0].name, "#REF!");
    assert_eq!(live.datasets[1].values, [1., -3.5, 3.]);
    book.edit_sheet(places, SheetEdit::Delete).unwrap();
    book.add_sheet("Places".into())
        .set_cell(1, 0, CellValue::Text("Wrong".into()));
    book.edit_sheet(source, SheetEdit::Rename("Net's input".into()))
        .unwrap();
    let bytes = xlsx::workbook_to_xlsx(&book).unwrap();
    let restored = xlsx::xlsx_to_workbook(&bytes).unwrap();
    let result = data(&restored);
    assert!(result.labels.is_empty());
    assert!(result.datasets[0].values.is_empty());
    assert_eq!(result.datasets[1].values, [1., -3.5, 3.]);
}

#[test]
fn mixed_literal_series_and_cross_sheet_bindings_keep_their_positions() {
    use syntra_doc_engine::calc::{AxisEdit, CellRef, ChartBinding, SheetAxis};
    let mut book = xlsx::xlsx_to_workbook(LINKED).unwrap();
    let source = book.sheets[1].id;
    let syntra_doc_engine::calc::ChartSource::Series(series) = &mut book.sheets[0].charts[0].source
    else {
        panic!()
    };
    series[0].values = ChartBinding::Literal;
    series[1].labels = ChartBinding::Cells {
        sheet_id: Some(source),
        start: CellRef::new(1, 1),
        end: CellRef::new(3, 1),
    };
    book.sheets[1].set_cell(2, 1, CellValue::Number(500.));
    book.sheets[1].set_cell(2, 2, CellValue::Number(23.));
    let bytes = xlsx::workbook_to_xlsx(&book).unwrap();
    let restored = xlsx::xlsx_to_workbook(&bytes).unwrap();
    let sheet = &restored.sheets[0];
    let plot = restored
        .chart_data(sheet, &sheet.charts[0], 100_000)
        .unwrap();
    assert_eq!(plot.data.datasets[0].values, [10., 20., 5.]);
    assert_eq!(plot.data.datasets[1].values, [1., 23., 3.]);
    assert_eq!(plot.categories[1].as_ref().unwrap(), &["10", "500", "5"]);
    let mut xml = String::new();
    ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name("xl/charts/chart1.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("<c:v>500</c:v>"));
    let syntra_doc_engine::calc::ChartSource::Series(series) = &mut book.sheets[0].charts[0].source
    else {
        panic!()
    };
    if let ChartBinding::Cells { end, .. } = &mut series[1].values {
        end.row = CellRef::WORKSHEET_ROWS - 1;
    } else {
        panic!("lost value binding")
    }
    let before = serde_json::to_value(&book).unwrap();
    assert!(!book.apply_axis_edit(source, AxisEdit::insert(SheetAxis::Row, 0, 1)));
    assert_eq!(serde_json::to_value(&book).unwrap(), before);
}

const NAMED_SERIES: &[u8] = include_bytes!("fixtures/named-series.xlsx");

#[test]
fn named_series_resolve_scopes_after_copy_retarget_and_delete() {
    use syntra_doc_engine::calc::{CellRef, ChartBinding, ChartSource, SheetEdit};
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    assert!(
        !book
            .metadata
            .import_warnings
            .iter()
            .any(|w| w.contains("unsupported chart reference"))
    );
    let report = book.sheets[0].id;
    let source = book.sheets[1].id;
    let data = |book: &syntra_doc_engine::Workbook, index: usize| {
        let owner = &book.sheets[index];
        book.chart_data(owner, &owner.charts[0], 100).unwrap().data
    };
    book.sheets[1].set_cell(1, 1, CellValue::Number(33.));
    book.sheets[1].set_cell(2, 2, CellValue::Number(-7.5));
    book.sheets[2].set_cell(1, 0, CellValue::Text("Center".into()));
    book.sheets[1].set_cell(0, 1, CellValue::Text("First".into()));
    assert_eq!(data(&book, 0).datasets[0].values, [33., 20., 5.]);
    assert_eq!(data(&book, 0).datasets[1].values, [1., -7.5, 3.]);
    let html = pdf::document_to_print_html(&serde_json::json!(book), "calc")
        .unwrap()
        .html;
    let svg = html
        .split_once("sheet-drawing sheet-chart")
        .unwrap()
        .1
        .split_once("</svg>")
        .unwrap()
        .0;
    for label in ["First", "Center", "-7.5"] {
        assert!(svg.contains(&format!(">{label}</text>")));
    }
    let copy = book.edit_sheet(report, SheetEdit::Duplicate).unwrap();
    let copy_id = book.sheets[copy].id;
    let range = book
        .named_ranges
        .iter_mut()
        .find(|r| r.scope_sheet_id == Some(copy_id))
        .unwrap();
    let range = &mut range.reference.area_mut().unwrap().range;
    range.start = CellRef::new(0, 2);
    range.end = range.start.clone();
    assert_eq!(data(&book, 0).datasets[0].name, "First");
    assert_eq!(data(&book, copy).datasets[0].name, "Returns");
    let ChartSource::Series(series) = &book.sheets[copy].charts[0].source else {
        panic!()
    };
    assert!(
        matches!(series[0].name,ChartBinding::Named{scope_sheet_id:Some(id),..} if id==copy_id)
    );
    assert!(
        matches!(series[1].values,ChartBinding::Named{scope_sheet_id:Some(id),..} if id==source)
    );
    let global = book
        .named_ranges
        .iter_mut()
        .find(|r| r.name == "Amounts" && r.scope_sheet_id.is_none())
        .unwrap();
    let global = global.reference.area_mut().unwrap();
    global.range.start = CellRef::new(2, 1);
    // Deleting a local scope must not fall through to a surviving global name.
    global.sheet_id = report;
    book.sheets[0].set_cell(2, 1, CellValue::Number(84.));
    book.sheets[0].set_cell(3, 1, CellValue::Number(99.));
    book.edit_sheet(source, SheetEdit::Delete).unwrap();
    book.add_sheet("Q1's Data".into());
    let saved = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
    for model in [&book, &saved] {
        let d = data(model, 0);
        assert_eq!(d.datasets[0].values, [84., 99.]);
        assert!(d.datasets[1].values.is_empty());
        assert_eq!(d.datasets[0].name, "#REF!");
    }
}

#[test]
fn named_series_cannot_bypass_chart_expansion_limits() {
    use syntra_doc_engine::calc::CellRef;
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    let report = &book.sheets[0];
    let chart = &report.charts[0];
    assert_eq!(book.chart_data(report, chart, 14).unwrap().lookups, 14);
    assert!(book.chart_data(report, chart, 13).is_err());
    book.named_ranges
        .iter_mut()
        .find(|r| r.name == "Regions")
        .unwrap()
        .reference
        .area_mut()
        .unwrap()
        .range
        .end
        .row = CellRef::WORKSHEET_ROWS - 1;
    assert!(
        xlsx::workbook_to_xlsx(&book)
            .unwrap_err()
            .contains("expansion budget")
    );
}

#[test]
fn unresolved_local_chart_names_never_retreat_to_global_or_cached_values() {
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    let source = book.sheets[1].id;
    let invalid = |book: &syntra_doc_engine::Workbook, expected: &str| {
        let owner = &book.sheets[0];
        assert!(
            book.chart_data(owner, &owner.charts[0], 100)
                .err()
                .unwrap()
                .contains(expected)
        );
        assert!(xlsx::workbook_to_xlsx(book).unwrap_err().contains(expected));
    };
    let local = book
        .named_ranges
        .iter_mut()
        .find(|r| r.scope_sheet_id == Some(source))
        .unwrap();
    local.reference.area_mut().unwrap().range.end.col += 1;
    invalid(&book, "row or column");
    book.named_ranges
        .retain(|r| r.scope_sheet_id != Some(source));
    invalid(&book, "Missing chart defined name");
}

#[test]
fn reordered_named_series_ignore_stale_cache_and_follow_the_definition() {
    let source = include_bytes!("fixtures/named-series-last.xlsx");
    let mut book = xlsx::xlsx_to_workbook(source).unwrap();
    assert_eq!(book.sheets[2].name, "Q1's Data");
    book.sheets[2].set_cell(2, 1, CellValue::Number(42.));
    book.sheets[2].set_cell(2, 2, CellValue::Number(-4.5));
    let saved = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
    for model in [book, saved] {
        let report = &model.sheets[0];
        let data = model
            .chart_data(report, &report.charts[0], 100)
            .unwrap()
            .data;
        assert_eq!(data.datasets[0].values, [10., 42., 5.]);
        assert_eq!(data.datasets[1].values, [1., -4.5, 3.]);
    }
}

#[test]
fn dynamic_names_follow_growth_structure_and_order_without_cached_points() {
    use syntra_doc_engine::calc::{AxisEdit, SheetAxis, SheetEdit};
    let mut b = xlsx::xlsx_to_workbook(include_bytes!("fixtures/dynamic-series.xlsx")).unwrap();
    assert_eq!(b.named_ranges.len(), 4, "{:?}", b.metadata.import_warnings);
    let read = |b: &syntra_doc_engine::Workbook, limit| {
        let report = &b.sheets[0];
        b.chart_data(report, &report.charts[0], limit)
    };
    assert!(read(&b, 19).is_err());
    let before = read(&b, 20).unwrap();
    assert_eq!(before.lookups, 20);
    assert_eq!(before.data.datasets[0].values, [10., 20.]);
    assert_eq!(before.data.datasets[1].values, [1., 2., 3.]);
    assert_eq!(before.data.labels, ["East", "West", "South"]);
    let id = b.sheets[1].id;
    b.sheets[1].set_cell(3, 1, CellValue::Number(37.));
    b.sheets[1].set_cell(6, 2, CellValue::Number(-8.));
    b.sheets[0].set_formula(0, 0, "=SUM(Amounts)".into());
    b.sheets[1].set_formula(0, 5, "=SUM(Amounts)".into());
    b.recalculate();
    assert!(matches!(
        b.sheets[0].get_cell(0, 0).unwrap().value,
        CellValue::Number(67.)
    ));
    assert!(matches!(
        b.sheets[1].get_cell(0, 5).unwrap().value,
        CellValue::Number(-5.)
    ));
    assert!(b.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 4, 1)));
    assert!(b.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Column, 1, 1)));
    b.edit_sheet(id, SheetEdit::Rename("Rate, O'Brien".into()))
        .unwrap();
    let bytes = xlsx::workbook_to_xlsx(&b).unwrap();
    let mut saved = xlsx::xlsx_to_workbook(&bytes).unwrap();
    let data = read(&saved, 22).unwrap().data;
    assert_eq!(data.datasets[0].values, [10., 20., 37.]);
    assert_eq!(data.datasets[1].values, [1., 2., -8.]);
    assert_eq!(
        saved.sheets[0].charts[0]
            .cached_data
            .as_ref()
            .unwrap()
            .datasets[0]
            .values,
        [10., 20., 37.]
    );
    let id = saved.sheets[1].id;
    assert!(saved.apply_axis_edit(id, AxisEdit::delete(SheetAxis::Row, 3, 1)));
    assert_eq!(
        read(&saved, 30).unwrap().data.datasets[0].values,
        [10., 20.]
    );
    assert!(saved.apply_axis_edit(id, AxisEdit::delete(SheetAxis::Row, 6, 1)));
    assert!(read(&saved, 30).unwrap().data.datasets[1].values.is_empty());
}

#[test]
fn dynamic_names_reject_unsupported_expressions_and_charge_bound_scans() {
    use syntra_doc_engine::calc::NamedRange;
    let mut b = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    for invalid in [
        "Places!A2,Missing!A3",
        "Places!A2,",
        "OFFSET(Places!A2,0,0,0,1)",
        "OFFSET(Places!A2,0.5,0,3,1)",
        "OFFSET(Places!A2,0,0,COUNT(Report!A1:Places!A3),1)",
        "OFFSET(Places!A2,0,0,SUM(Places!A1:A3),1)",
        "'[Other.xlsx]Places'!A2",
        "OFFSET(Places!A2,0,0,2,1)+0",
        "Places!$A$2,Places!A8:A1",
    ] {
        assert!(
            NamedRange::parse("Regions", invalid, &b.sheets).is_none(),
            "{invalid}"
        );
    }
    let index = b
        .named_ranges
        .iter()
        .position(|r| r.name == "Regions")
        .unwrap();
    let read = |b: &syntra_doc_engine::Workbook| {
        let report = &b.sheets[0];
        b.chart_data(report, &report.charts[0], 100)
    };
    b.named_ranges[index] =
        NamedRange::parse("Regions", "Places!A4,Places!A2:A3", &b.sheets).unwrap();
    assert_eq!(read(&b).unwrap().data.labels, ["South", "East", "West"]);
    b.named_ranges[index] =
        NamedRange::parse("Regions", "OFFSET(Places!B3,-1,-1,3,1)", &b.sheets).unwrap();
    assert_eq!(read(&b).unwrap().data.labels, ["East", "West", "South"]);
    b.named_ranges[index] = NamedRange::parse(
        "Regions",
        "OFFSET(Places!A2,0,0,COUNTA(Places!A2:A1048576),1)",
        &b.sheets,
    )
    .unwrap();
    assert!(read(&b).err().unwrap().contains("budget"));
    assert!(xlsx::workbook_to_xlsx(&b).unwrap_err().contains("budget"));
}

#[test]
fn index_and_union_keep_each_area_owner_after_edits_copy_and_deletion() {
    use syntra_doc_engine::calc::{AxisEdit, NamedRange, SheetAxis, SheetEdit};
    let mut b = xlsx::xlsx_to_workbook(include_bytes!("fixtures/index-series.xlsx")).unwrap();
    assert_eq!(b.named_ranges.len(), 4, "{:?}", b.metadata.import_warnings);
    let read = |b: &syntra_doc_engine::Workbook| {
        let report = &b.sheets[0];
        b.chart_data(report, &report.charts[0], 100).unwrap().data
    };
    let data = read(&b);
    assert_eq!(data.datasets[0].values, [10., 20.]);
    assert_eq!(data.datasets[1].values, [1., 2., 3.]);
    assert_eq!(data.labels, ["East", "West", "South"]);
    let input = b.sheets[1].id;
    let other = b.sheets[2].id;
    b.named_ranges.push(
        NamedRange::parse(
            "Chosen",
            "INDEX('Q1''s Data'!B2:C4,COUNT(Places!B2:B8),1)",
            &b.sheets,
        )
        .unwrap(),
    );
    b.sheets[0].set_formula(0, 0, "=Chosen".into());
    b.sheets[0].set_formula(1, 0, "=COUNTIF(Amounts,\">15\")".into());
    b.sheets[1].set_formula(0, 5, "=SUM(Amounts)".into());
    b.sheets[1].set_cell(3, 1, CellValue::Number(25.));
    assert_eq!(read(&b).datasets[0].values, [10., 20.]);
    b.recalculate();
    assert!(matches!(
        b.sheets[0].get_cell(0, 0).unwrap().value,
        CellValue::Number(20.)
    ));
    assert!(matches!(
        b.sheets[0].get_cell(1, 0).unwrap().value,
        CellValue::Number(1.)
    ));
    b.sheets[2].set_cell(3, 1, CellValue::Number(1.));
    b.sheets[2].set_cell(6, 2, CellValue::Number(8.));
    let copy = b.edit_sheet(input, SheetEdit::Duplicate).unwrap();
    b.sheets[copy].set_cell(1, 2, CellValue::Number(11.));
    b.recalculate();
    assert!(matches!(
        b.sheets[0].get_cell(0, 0).unwrap().value,
        CellValue::Number(25.)
    ));
    assert!(matches!(
        b.sheets[0].get_cell(1, 0).unwrap().value,
        CellValue::Number(2.)
    ));
    assert!(matches!(
        b.sheets[1].get_cell(0, 5).unwrap().value,
        CellValue::Number(11.)
    ));
    assert!(matches!(
        b.sheets[copy].get_cell(0, 5).unwrap().value,
        CellValue::Number(21.)
    ));
    assert!(b.apply_axis_edit(other, AxisEdit::insert(SheetAxis::Column, 0, 1)));
    assert!(b.apply_axis_edit(input, AxisEdit::insert(SheetAxis::Row, 0, 2)));
    b.edit_sheet(other, SheetEdit::Rename("List, O'Brien".into()))
        .unwrap();
    b.edit_sheet(other, SheetEdit::MoveTo(1)).unwrap();
    let mut saved = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&b).unwrap()).unwrap();
    let d = read(&saved);
    assert_eq!(d.datasets[0].values, [10., 20., 25.]);
    assert_eq!(d.datasets[1].values, [1., 2., 8.]);
    assert_eq!(d.labels, ["East", "West", "South"]);
    let id = saved.sheets[1].id;
    saved.edit_sheet(id, SheetEdit::Delete).unwrap();
    saved.add_sheet("List, O'Brien".into());
    assert!(read(&saved).datasets.iter().all(|s| s.values.is_empty()));
    assert!(read(&saved).labels.is_empty());
    let reopened = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&saved).unwrap()).unwrap();
    assert!(read(&reopened).datasets.iter().all(|s| s.values.is_empty()));
}

#[test]
fn cross_sheet_name_bounds_are_checked_before_cell_access() {
    use syntra_doc_engine::calc::NamedRange;
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    for expr in [
        "INDEX(Places!A2:A4,,)",
        "INDEX(Places!A2:B4,1,1,0)",
        "INDEX((Places!A2:B4,Report!A2:B4),1,1,2)",
        "INDEX(Places!A2:A4,1,2,3)",
        "INDEX(Places!A2:A4,-1)",
        "Places!A2:INDEX(Report!A2:A4,2)",
        "INDEX(Places!A2:A4,COUNT('[missing.xlsx]Report'!A1))",
        "INDEX(Places!A2:A4,COUNT(Report!A1:Places!A2))",
        "OFFSET(Places!A2,0,0,COUNT('Missing'!A2:A4))",
    ] {
        assert!(
            NamedRange::parse("Regions", expr, &book.sheets).is_none(),
            "{expr}"
        );
    }
    let id = book
        .named_ranges
        .iter()
        .position(|r| r.name == "Regions")
        .unwrap();
    let read = |b: &syntra_doc_engine::Workbook| {
        let report = &b.sheets[0];
        b.chart_data(report, &report.charts[0], 100)
    };
    for (expr, error) in [
        ("Places!A2:INDEX(Places!A2:A4,4)", "INDEX outside source"),
        (
            "Places!A2:INDEX(Places!A2:A4,COUNT(Report!A1:A4)-1)",
            "INDEX outside source",
        ),
        (
            "Places!A2:INDEX(Places!A2:A4,COUNT(Report!A1:A1048576))",
            "budget",
        ),
    ] {
        book.named_ranges[id] = NamedRange::parse("Regions", expr, &book.sheets).unwrap();
        assert!(read(&book).err().unwrap().contains(error));
    }
    book.named_ranges[id] = NamedRange::parse(
        "Regions",
        "OFFSET(Places!A2,0,0,COUNT('Q1''s Data'!B2:B4))",
        &book.sheets,
    )
    .unwrap();
    book.sheets[1].set_cell(3, 1, CellValue::Text("ignored".into()));
    assert_eq!(read(&book).unwrap().data.labels, ["East", "West"]);
    book.named_ranges[id] = NamedRange::parse(
        "Regions",
        "Places!A2:INDEX(Places!A1:A4,COUNTA('Q1''s Data'!B2:B4))",
        &book.sheets,
    )
    .unwrap();
    assert_eq!(read(&book).unwrap().data.labels, ["East", "West"]);
    book.named_ranges[id] =
        NamedRange::parse("Regions", "INDEX('Q1''s Data'!B1:C1,2)", &book.sheets).unwrap();
    assert_eq!(read(&book).unwrap().data.labels, ["Returns"]);
}

#[test]
fn dynamic_index_and_offset_share_sheet_edits_with_aggregates_and_charts() {
    use syntra_doc_engine::calc::{AxisEdit, NamedRange, SheetAxis, SheetEdit};
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    let src = book.sheets[1].id;
    let config = book.add_sheet("Picker".into());
    let config_id = config.id;
    config.set_cell(0, 0, CellValue::Number(2.));
    config.set_formula(1, 0, "=A1-1".into());
    let defs = [
        (
            "PickArea",
            "INDEX(('Q1''s Data'!B2:B4,'Q1''s Data'!C2:C4),0,1,Picker!A1)",
        ),
        ("PickCol", "INDEX('Q1''s Data'!B2:C4,,Picker!A1)"),
        ("PickRow", "INDEX('Q1''s Data'!B2:C4,Picker!A1,0)"),
        (
            "OffsetCol",
            "OFFSET('Q1''s Data'!B2,0,Picker!A2,COUNTA(Places!A2:A4),1)",
        ),
        (
            "OffsetTail",
            "OFFSET('Q1''s Data'!B2:B4,1,0,COUNTA(Places!A2:A4)-1)",
        ),
        ("RowShort", "INDEX('Q1''s Data'!B2:C4,Picker!A1)"),
        ("ImplicitHeight", "OFFSET('Q1''s Data'!B2:B4,0,0,,1)"),
    ];
    for (i, (name, definition)) in defs.iter().enumerate() {
        book.named_ranges
            .push(NamedRange::parse(name, definition, &book.sheets).unwrap());
        book.sheets[0].set_formula(i as u32, 9, format!("=SUM({name})"));
    }
    for (i, (a, b)) in [(10., 1.), (20., 2.), (30., 3.)].into_iter().enumerate() {
        book.sheets[1].set_cell(i as u32 + 1, 1, CellValue::Number(a));
        book.sheets[1].set_cell(i as u32 + 1, 2, CellValue::Number(b));
    }
    use syntra_doc_engine::calc::{ChartBinding, ChartSource};
    let ChartSource::Series(sources) = &mut book.sheets[0].charts[0].source else {
        panic!()
    };
    for (series, name) in sources.iter_mut().zip(["PickArea", "OffsetCol"]) {
        series.values = ChartBinding::Named {
            scope_sheet_id: None,
            name: name.into(),
        };
    }
    let check = |book: &mut syntra_doc_engine::Workbook, expected: [f64; 7]| {
        assert!(!book.recalculate().budget_exceeded);
        let report = &book.sheets[0];
        let data = book
            .chart_data(report, &report.charts[0], 100)
            .unwrap()
            .data;
        assert_eq!(data.datasets.len(), 2);
        for series in data.datasets {
            assert_eq!(
                series.values,
                if expected[0] == 6. {
                    [1., 2., 3.]
                } else {
                    [10., 20., 30.]
                }
            );
        }
        for (i, n) in expected.into_iter().enumerate() {
            let v = &book.sheets[0].get_cell(i as u32, 9).unwrap().value;
            assert!(
                matches!(v,CellValue::Number(x) if *x==n),
                "{:?} {v:?}",
                defs[i]
            );
        }
    };
    check(&mut book, [6., 6., 22., 6., 50., 22., 60.]);
    assert!(book.apply_axis_edit(config_id, AxisEdit::insert(SheetAxis::Column, 0, 2)));
    assert!(book.apply_axis_edit(src, AxisEdit::insert(SheetAxis::Row, 0, 3)));
    book.edit_sheet(config_id, SheetEdit::Rename("Choose, O'Brien".into()))
        .unwrap();
    book.edit_sheet(config_id, SheetEdit::MoveTo(1)).unwrap();
    let mut book = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
    check(&mut book, [6., 6., 22., 6., 50., 22., 60.]);
    let selector = book.sheets[1].id;
    book.sheets[1].set_cell(0, 2, CellValue::Number(1.));
    check(&mut book, [60., 60., 11., 60., 50., 11., 60.]);
    assert!(book.apply_axis_edit(selector, AxisEdit::delete(SheetAxis::Row, 0, 1)));
    for name in ["PickArea", "PickCol", "PickRow", "RowShort"] {
        assert!(
            book.named_ranges
                .iter()
                .find(|n| n.name == name)
                .unwrap()
                .invalid_reference,
            "{name}"
        );
    }
}

#[test]
fn nested_names_follow_scope_and_both_index_endpoints_after_roundtrip() {
    use syntra_doc_engine::calc::{
        AxisEdit, ChartBinding, ChartSource, NamedRange, SheetAxis, SheetEdit,
    };
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    let report = book.sheets[0].id;
    let source = book.sheets[1].id;
    for (scope, name, definition) in [
        (None, "ThroughLocal", "Report!LocalWindow"),
        (
            Some(report),
            "LocalWindow",
            "INDEX(Measure,FirstIndex,1):INDEX(Measure,LastIndex,1)",
        ),
        (
            None,
            "GlobalWindow",
            "INDEX(Measure,FirstIndex,1):INDEX(Measure,LastIndex,1)",
        ),
        (None, "FirstIndex", "Report!E8"),
        (None, "LastIndex", "Report!E9"),
        (Some(report), "Measure", "'Q1''s Data'!C2:C4"),
        (None, "Measure", "'Q1''s Data'!B2:B4"),
    ] {
        let mut range = NamedRange::parse(name, definition, &book.sheets).unwrap();
        range.scope_sheet_id = scope;
        book.named_ranges.push(range);
    }
    for (i, n) in [1., 2., 3.].into_iter().enumerate() {
        book.sheets[1].set_cell(i as u32 + 1, 1, CellValue::Number(n * 10.));
        book.sheets[1].set_cell(i as u32 + 1, 2, CellValue::Number(n));
    }
    let owner = &mut book.sheets[0];
    owner.set_formula(0, 9, "=SUM(ThroughLocal)".into());
    owner.set_formula(1, 9, "=SUM(GlobalWindow)".into());
    let ChartSource::Series(series) = &mut owner.charts[0].source else {
        panic!()
    };
    for (s, n) in series.iter_mut().zip(["ThroughLocal", "GlobalWindow"]) {
        s.values = ChartBinding::Named {
            scope_sheet_id: None,
            name: n.into(),
        };
    }
    let check = |b: &mut syntra_doc_engine::Workbook, first: f64, last: f64, expected: &[f64]| {
        b.sheets[0].set_cell(7, 4, CellValue::Number(first));
        b.sheets[0].set_cell(8, 4, CellValue::Number(last));
        assert!(!b.recalculate().budget_exceeded);
        let sheet = &b.sheets[0];
        let data = b.chart_data(sheet, &sheet.charts[0], 100).unwrap().data;
        for (i, k) in [1., 10.].into_iter().enumerate() {
            let ns = expected.iter().map(|v| v * k).collect::<Vec<_>>();
            assert_eq!(data.datasets[i].values, ns);
            let sum = ns.iter().sum::<f64>();
            let value = &sheet.get_cell(i as u32, 9).unwrap().value;
            assert!(matches!(value,CellValue::Number(n) if *n==sum), "{value:?}");
        }
    };
    check(&mut book, 2., 3., &[2., 3.]);
    check(&mut book, 3., 1., &[1., 2., 3.]);
    book.edit_sheet(report, SheetEdit::Rename("Totals, O'Brien".into()))
        .unwrap();
    assert!(book.apply_axis_edit(source, AxisEdit::insert(SheetAxis::Row, 0, 4)));
    assert!(book.apply_axis_edit(source, AxisEdit::insert(SheetAxis::Column, 0, 1)));
    let mut book = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
    check(&mut book, 1., 2., &[1., 2.]);
    check(&mut book, 2., 2., &[2.]);
    let id = book.sheets[0].id;
    let copy = book.edit_sheet(id, SheetEdit::Duplicate).unwrap();
    let copy_id = book.sheets[copy].id;
    let local = book
        .named_ranges
        .iter_mut()
        .find(|n| n.name == "Measure" && n.scope_sheet_id == Some(copy_id))
        .unwrap();
    let r = &mut local.reference.area_mut().unwrap().range;
    r.start.col -= 1;
    r.end.col -= 1;
    book.sheets[copy].set_formula(0, 9, "=SUM(LocalWindow)".into());
    check(&mut book, 1., 3., &[1., 2., 3.]);
    assert!(matches!(
        book.sheets[copy].get_cell(0, 9).unwrap().value,
        CellValue::Number(60.)
    ));
    book.edit_sheet(id, SheetEdit::Delete).unwrap();
    assert!(
        book.named_ranges
            .iter()
            .find(|n| n.name == "ThroughLocal")
            .unwrap()
            .invalid_reference
    );
}

#[test]
fn nested_names_bound_cycles_fanout_and_missing_scopes() {
    use syntra_doc_engine::calc::{ChartBinding, ChartSource, NamedRange};
    let mut book = xlsx::xlsx_to_workbook(NAMED_SERIES).unwrap();
    for (n, v) in [
        ("AnchorPoint", "Report!B2"),
        ("Chain_A", "Chain_B"),
        ("Chain_B", "Chain_A"),
        ("RateKey", "Report!B2"),
        ("KeySet", "Report!B2:B4"),
        ("OtherPoint", "Places!B2"),
    ] {
        book.named_ranges
            .push(NamedRange::parse(n, v, &book.sheets).unwrap());
    }
    let mut prev = "AnchorPoint".to_string();
    for i in 0..12 {
        let name = format!("Branch_{i}");
        let def = format!("{prev}:{prev}");
        book.named_ranges
            .push(NamedRange::parse(&name, &def, &book.sheets).unwrap());
        prev = name;
    }
    book.sheets[0].set_formula(0, 9, "=SUM(WindowSource)".into());
    let ChartSource::Series(series) = &mut book.sheets[0].charts[0].source else {
        panic!()
    };
    series[0].values = ChartBinding::Named {
        scope_sheet_id: None,
        name: "WindowSource".into(),
    };
    for (definition, err) in [
        ("Chain_A", "Circular"),
        ("OFFSET(AnchorPoint,0,WindowSource)", "Circular"),
        ("INDEX(KeySet,1,KeySet)", "single parameter cell"),
        ("Report!RateKey", "Missing"),
        ("NoSuchName", "Missing"),
        ("AnchorPoint:OtherPoint", "spans worksheets"),
        ("Branch_11", "budget"),
    ] {
        book.named_ranges
            .push(NamedRange::parse("WindowSource", definition, &book.sheets).unwrap());
        book.recalculate();
        let sheet = &book.sheets[0];
        assert!(
            matches!(&sheet.get_cell(0,9).unwrap().value,CellValue::Error(e) if e=="#REF!"),
            "{definition}"
        );
        let msg = book.chart_data(sheet, &sheet.charts[0], 100).err().unwrap();
        assert!(msg.contains(err), "{definition} {msg}");
        assert!(xlsx::workbook_to_xlsx(&book).unwrap_err().contains(err));
        book.named_ranges.pop();
    }
}

#[test]
fn bottom_percent_recomputes_tied_cutoffs_after_source_edit() {
    let mut b = xlsx::xlsx_to_workbook(include_bytes!("fixtures/ranked-low.xlsx")).unwrap();
    let mask = b.sheets[0].filter_mask(false);
    assert!((3..=10).filter(|r| !mask.hidden(r - 1)).eq([8, 9, 10]));
    b.sheets[0].set_cell(2, 2, CellValue::Number(1.));
    let saved = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&b).unwrap()).unwrap();
    let mask = saved.sheets[0].filter_mask(false);
    // The bottom quarter now contains scores 1 and 5. Both former ties at 10 drop out.
    assert_eq!(mask.rank_threshold(2), Some(5.));
    assert!((3..=10).filter(|r| !mask.hidden(r - 1)).eq([3, 8]));
}

#[test]
fn date_groups_recompute_across_the_leap_day_boundary() {
    let mut book = xlsx::xlsx_to_workbook(include_bytes!("fixtures/grouped-1900.xlsx")).unwrap();
    assert!(!book.metadata.date1904);
    assert!(
        book.sheets[0]
            .filter_mask(false)
            .hidden_rows()
            .eq([1, 4, 6, 9, 10])
    );
    book.sheets[0].set_cell(3, 1, CellValue::Number(45352.));
    let b = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
    assert!(!b.metadata.date1904);
    assert!(
        b.sheets[0]
            .filter_mask(false)
            .hidden_rows()
            .eq([1, 3, 4, 6, 9, 10])
    );
}

#[test]
fn default_print_area_survives_axis_and_sheet_reordering() {
    use syntra_doc_engine::calc::{AxisEdit, CellRef, SheetAxis, SheetEdit};
    let mut b = xlsx::xlsx_to_workbook(include_bytes!("fixtures/print-default.xlsx")).unwrap();
    let id = b.sheets[0].id;
    assert!(b.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 1, 1)));
    assert!(b.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Column, 1, 1)));
    b.edit_sheet(id, SheetEdit::MoveTo(1)).unwrap();
    let saved = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&b).unwrap()).unwrap();
    let area = &saved.sheets[1].print_areas[0];
    assert_eq!(area.start, CellRef::new(3, 2));
    assert_eq!(area.end, CellRef::new(92, 4));
}
