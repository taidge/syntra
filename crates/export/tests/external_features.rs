//! Fixtures are hand-authored standard Office parts, with no syntra cache.
use calamine::{Data, Reader, Xlsx};
use std::io::{Cursor, Read, Write};
use syntra_doc_engine::{calc::*, slides::*};
use zip::{
    ZipArchive,
    write::{SimpleFileOptions, ZipWriter},
};

fn part(bytes: &[u8], path: &str) -> String {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    archive
        .by_name(path)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}
fn replace(bytes: &[u8], path: &str, value: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data).unwrap();
        output
            .start_file(&name, SimpleFileOptions::default())
            .unwrap();
        output
            .write_all(if name == path {
                value.as_bytes()
            } else {
                &data
            })
            .unwrap();
    }
    output.finish().unwrap().into_inner()
}
#[test]
fn cross_sheet_cycle_exports_readable_error_caches_without_losing_formulas() {
    let mut book = Workbook::new("Circular".into());
    book.sheets[0].set_formula(0, 0, "=Other!A1".into());
    book.add_sheet("Other".into())
        .set_formula(0, 0, "=Sheet1!A1".into());
    book.recalculate();
    let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    let standard = syntra_export::xlsx::xlsx_to_workbook(&bytes).unwrap();
    let mut recalculated = standard.clone();
    recalculated.recalculate();
    for (index, formula) in ["=Other!A1", "=Sheet1!A1"].iter().enumerate() {
        let source = recalculated.sheets[index].get_cell(0, 0).unwrap();
        assert!(matches!(&source.value, CellValue::Error(e) if e == "Circular reference"));
        let cell = standard.sheets[index].get_cell(0, 0).unwrap();
        assert_eq!(cell.formula.as_deref(), Some(*formula));
        assert!(matches!(&cell.value, CellValue::Error(e) if e == "#VALUE!"));
    }
}

#[test]
fn imported_general_alignment_uses_formula_results_from_other_sheets() {
    let mut book = Workbook::new("Totals".into());
    book.sheets[0].set_formula(0, 0, "=Data!A1+1".into());
    book.sheets[0].set_formula(1, 0, "=Data!B1".into());
    let data = book.add_sheet("Data".into());
    data.set_cell(0, 0, CellValue::Number(7.0));
    data.set_cell(0, 1, CellValue::Text("label".into()));
    let raw = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    let styles =
        part(&raw, "xl/styles.xml").replace("horizontal=\"left\"", "horizontal=\"general\"");
    let standard = replace(&raw, "xl/styles.xml", &styles);
    let imported = syntra_export::xlsx::xlsx_to_workbook(&standard).unwrap();
    let numeric = imported.sheets[0].get_cell(0, 0).unwrap();
    let text = imported.sheets[0].get_cell(1, 0).unwrap();
    assert_eq!(numeric.format.horizontal_align, HAlign::Right);
    assert_eq!(text.format.horizontal_align, HAlign::Left);
    assert!(matches!(numeric.value, CellValue::Empty));
}

#[test]
fn structural_edits_preserve_names_in_standard_xlsx() {
    let mut book = Workbook::new("References".into());
    let sheet = &mut book.sheets[0];
    let id = sheet.id;
    sheet.name = "Q1's plan!".into();
    sheet.set_cell(0, 0, CellValue::Number(7.0));
    sheet.set_formula(0, 1, "=A1+1".into());
    // A name saved before structural edits tracked invalid references.
    let name: NamedRange = serde_json::from_value(serde_json::json!({
        "name": "Input", "sheet_id": id, "start": {"row":0, "col":0}, "end": {"row":0, "col":0}
    }))
    .unwrap();
    let other = book.add_sheet("Other".into());
    other.set_formula(0, 0, "='Q1''s plan!'!A1+B2".into());
    let other_id = other.id;
    book.named_ranges.push(NamedRange {
        sheet_id: other_id,
        name: "Local".into(),
        ..name.clone()
    });
    book.named_ranges.push(name);

    assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 0, 1)));
    book.sheets[0].recalculate();
    let cached = book.sheets[0].get_cell(1, 1).unwrap();
    assert_eq!(cached.formula.as_deref(), Some("=A2+1"));
    assert!(matches!(cached.value, CellValue::Number(8.0)));
    assert_eq!(
        book.sheets[1].get_cell(0, 0).unwrap().formula.as_deref(),
        Some("='Q1''s plan!'!A2+B2")
    );
    let exported = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    let standard = |bytes: &[u8]| {
        syntra_export::xlsx::xlsx_to_workbook(&replace(bytes, "unused", "")).unwrap()
    };
    let reparsed = standard(&exported);
    assert_eq!(reparsed.named_ranges[0].start, CellRef::new(0, 0));
    assert_eq!(reparsed.named_ranges[1].start, CellRef::new(1, 0));
    assert!(!reparsed.named_ranges[1].invalid_reference);
    assert!(part(&exported, "xl/workbook.xml").contains("!$A$2:$A$2</definedName>"));

    assert!(book.apply_axis_edit(id, AxisEdit::delete(SheetAxis::Column, 0, 1)));
    book.sheets[0].recalculate();
    let exported = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    assert!(part(&exported, "xl/workbook.xml").contains("!#REF!</definedName>"));
    let reparsed = standard(&exported);
    assert!(reparsed.named_ranges[1].invalid_reference);
    assert!(!reparsed.named_ranges[0].invalid_reference);
    let cached = reparsed.sheets[0].get_cell(1, 0).unwrap();
    assert_eq!(cached.formula.as_deref(), Some("=#REF!+1"));
    assert!(matches!(&cached.value, CellValue::Error(error) if error == "#REF!"));
}

#[test]
fn xlsx_preserves_custom_height_on_an_otherwise_empty_row() {
    let mut book = Workbook::new("Row heights".into());
    let last = CellRef::WORKSHEET_ROWS - 1;
    book.sheets[0].row_heights.insert(last, 64.0);
    for populated in [false, true] {
        if populated {
            book.sheets[0].set_cell(0, 0, CellValue::Number(1.0));
        }
        let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
        let path = "xl/worksheets/sheet1.xml";
        let xml = part(&bytes, path);
        assert_eq!(xml.matches("<row ").count(), 1 + usize::from(populated));
        assert_eq!(xml.matches("<c ").count(), usize::from(populated));
        let standard = replace(&bytes, path, &xml);
        let imported = syntra_export::xlsx::xlsx_to_workbook(&standard).unwrap();
        assert_eq!(imported.sheets[0].row_heights.get(&last), Some(&64.0));
    }
}

#[test]
fn external_xlsx_imports_styles_dimensions_names_validations_chart_and_simple_pivot() {
    let bytes = include_bytes!("fixtures/external-rich.xlsx");
    let mut book = syntra_export::xlsx::xlsx_to_workbook(bytes).unwrap();
    let sheet = &book.sheets[0];
    let cell = sheet.get_cell(1, 1).unwrap();
    assert!(cell.format.bold && cell.format.italic && cell.format.underline);
    assert_eq!(cell.format.font_family.as_deref(), Some("Georgia"));
    assert_eq!(cell.format.font_size, Some(16.));
    assert_eq!(cell.format.text_color.as_deref(), Some("#336699"));
    assert_eq!(cell.format.bg_color.as_deref(), Some("#FFEECC"));
    assert_eq!(cell.format.horizontal_align, HAlign::Center);
    assert_eq!(cell.format.vertical_align, VAlign::Top);
    assert!(cell.format.wrap_text);
    assert_eq!(cell.format.number_format.as_deref(), Some("0.00%"));
    assert_eq!(cell.format.borders.left.as_ref().unwrap().color, "#123456");
    assert_eq!(
        cell.format.borders.bottom.as_ref().unwrap().style,
        BorderStyle::Double
    );
    assert_eq!(sheet.frozen_rows, 1);
    assert_eq!(sheet.frozen_cols, 1);
    assert_eq!(sheet.column_widths.get(&0), Some(&140.));
    assert_eq!(sheet.row_heights.get(&0), Some(&40.));
    assert!(
        matches!(&sheet.get_cell(1,3).unwrap().value,CellValue::Number(value) if *value==45292.)
    );
    assert_eq!(book.named_ranges.len(), 1);
    assert_eq!(book.named_ranges[0].name, "SalesValues");
    assert_eq!(sheet.data_validations.len(), 1);
    assert!(
        !sheet.data_validations[0]
            .rule
            .accepts(&CellValue::Number(101.))
    );
    assert_eq!(sheet.conditional_formats.len(), 1);
    assert_eq!(
        sheet.conditional_formats[0].format.text_color.as_deref(),
        Some("#AA0000")
    );
    assert_eq!(sheet.charts.len(), 1);
    let chart = &sheet.charts[0];
    assert_eq!(chart.anchor_start, CellRef::new(1, 4));
    assert_eq!(
        chart.cached_data.as_ref().unwrap().datasets[0].values,
        vec![10., 20., 5.]
    );
    assert_eq!(chart.series_sources.len(), 1);
    assert_eq!(book.pivot_tables.len(), 1);
    assert_eq!(book.pivot_tables[0].source_start, CellRef::new(1, 0));
    assert_eq!(book.pivot_tables[0].target, CellRef::new(1, 0));
    let warnings = book.metadata.import_warnings.join(" ");
    assert!(
        warnings.contains("validation")
            && warnings.contains("conditional")
            && warnings.contains("defined name")
    );
    book.sheets[0].set_cell(1, 1, CellValue::Number(40.));
    let exported = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    let chart = part(&exported, "xl/charts/chart1.xml");
    assert!(chart.contains("<c:numCache>") && chart.contains("<c:v>40</c:v>"));
    assert!(chart.contains("Data&apos;!B2:B4"));
    assert!(part(&exported, "xl/workbook.xml").contains("SalesValues"));
    assert!(part(&exported, "xl/worksheets/sheet1.xml").contains("<dataValidations"));
    assert!(part(&exported, "xl/workbook.xml").contains("<pivotCache cacheId=\"0\""));
    assert!(
        part(&exported, "xl/worksheets/sheet2.xml").contains("<pivotTablePart r:id=\"rIdPivot1\"")
    );
    assert!(part(&exported, "xl/pivotTables/pivotTable1.xml").contains("subtotal=\"sum\""));
    assert!(
        part(&exported, "xl/pivotCache/pivotCacheDefinition1.xml")
            .contains("<worksheetSource ref=\"A1:B4\" sheet=\"Data\"")
    );
    assert!(part(&exported, "xl/pivotCache/pivotCacheRecords1.xml").contains("count=\"3\""));
    let reparsed = syntra_export::xlsx::xlsx_to_workbook(&exported).unwrap();
    assert_eq!(reparsed.pivot_tables.len(), 1);
    assert_eq!(reparsed.named_ranges.len(), 1);
    assert_eq!(reparsed.sheets[0].charts[0].series_sources.len(), 1);
    assert_eq!(
        reparsed.sheets[0].charts[0]
            .cached_data
            .as_ref()
            .unwrap()
            .datasets[0]
            .values,
        vec![40., 20., 5.]
    );
    // A separate reader consumes standard parts, without using native customXml.
    let mut independent = Xlsx::new(Cursor::new(exported)).unwrap();
    assert_eq!(
        independent
            .worksheet_range("Data")
            .unwrap()
            .get_value((1, 1)),
        Some(&Data::Float(40.))
    );
    assert_eq!(
        independent
            .worksheet_formula("Data")
            .unwrap()
            .get_value((0, 2))
            .map(String::as_str),
        Some("SUM(B2:B4)")
    );
}
#[test]
fn external_pptx_imports_actual_coordinates_theme_runs_images_groups_charts_and_timing() {
    let bytes = include_bytes!("fixtures/external-rich.pptx");
    let presentation = syntra_export::pptx::pptx_to_presentation(bytes).unwrap();
    assert_eq!(presentation.metadata.slide_width, 1280.);
    assert_eq!(presentation.metadata.slide_height, 720.);
    let slide = &presentation.slides[0];
    let SlideElement::TextBox(text) = &slide.elements[0] else {
        panic!("title textbox")
    };
    assert_eq!(
        (text.x, text.y, text.width, text.height),
        (80., 60., 1100., 80.)
    );
    assert_eq!(text.content[0].text, "Rich ");
    assert!(text.content[0].bold);
    assert_eq!(text.content[0].font_size, Some(24.));
    assert_eq!(text.content[0].font_family.as_deref(), Some("Georgia"));
    assert_eq!(text.content[0].color.as_deref(), Some("#336699"));
    assert_eq!(
        text.content[0].link.as_deref(),
        Some("https://example.org/safe")
    );
    assert!(text.content[1].italic && text.content[1].underline);
    let SlideElement::Shape(shape) = &slide.elements[1] else {
        panic!("shape")
    };
    assert_eq!(shape.shape_type, ShapeType::RoundedRectangle);
    assert_eq!(shape.rotation, 15.);
    assert_eq!(shape.fill_color.as_deref(), Some("#CC5500"));
    let SlideElement::Image(image) = &slide.elements[2] else {
        panic!("picture")
    };
    assert_eq!(
        (image.x, image.y, image.width, image.height),
        (400., 180., 200., 100.)
    );
    assert!(image.url.starts_with("data:image/png;base64,"));
    assert_eq!(image.alt_text, "Tiny red pixel");
    assert!(image.crop.is_some());
    let SlideElement::Group(group) = &slide.elements[3] else {
        panic!("group")
    };
    let SlideElement::Shape(grouped) = &group.elements[0] else {
        panic!("group child")
    };
    assert_eq!(
        (grouped.x, grouped.y, grouped.width, grouped.height),
        (100., 440., 100., 60.)
    );
    let SlideElement::Chart(chart) = &slide.elements[4] else {
        panic!("chart")
    };
    assert_eq!(
        (chart.x, chart.y, chart.width, chart.height),
        (700., 180., 500., 300.)
    );
    assert_eq!(chart.data.labels, vec!["East", "West", "East"]);
    assert_eq!(chart.data.datasets[0].values, vec![10., 20., 5.]);
    assert_eq!(slide.notes, "Presenter notes");
    assert_eq!(slide.transition.as_ref().unwrap().duration_ms, 750);
    assert_eq!(slide.animations.len(), 1);
    assert_eq!(slide.animations[0].behaviors[0].target_id, shape.id);
    assert_eq!(
        slide.animations[0].behaviors[0].effect,
        AnimationEffect::Fade
    );
    assert_eq!(
        slide.animations[0].behaviors[0].timing.duration_ms,
        Some(TimeValue::Value(600))
    );
    assert_eq!(slide.animations[0].timing.start[0].delay_ms, Some(120));
    let model = serde_json::to_string(&presentation).unwrap();
    assert!(!model.contains("127.0.0.1")); // external media never enters the renderable model.
    assert!(
        presentation
            .metadata
            .import_warnings
            .join(" ")
            .contains("External media")
    );
    assert!(
        presentation
            .metadata
            .import_warnings
            .join(" ")
            .contains("SmartArt")
    );
    let exported = syntra_export::pptx::presentation_to_pptx(&presentation).unwrap();
    assert!(part(&exported, "ppt/presentation.xml").contains("cx=\"12192000\""));
    assert!(part(&exported, "ppt/slides/slide1.xml").contains("<p:pic>"));
    assert!(part(&exported, "ppt/charts/chart1.xml").contains("<c:v>20</c:v>"));
    let reparsed = syntra_export::pptx::pptx_to_presentation(&exported).unwrap();
    assert!(
        reparsed.slides[0]
            .elements
            .iter()
            .any(|e| matches!(e, SlideElement::Image(_)))
    );
    assert!(
        reparsed.slides[0]
            .elements
            .iter()
            .any(|e| matches!(e, SlideElement::Chart(_)))
    );
}
#[test]
fn external_xml_budget_is_enforced_at_public_import_entry() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let deep = format!("{}{}", "<x>".repeat(130), "</x>".repeat(130));
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &deep);
    assert!(
        syntra_export::pptx::pptx_to_presentation(&bytes)
            .unwrap_err()
            .contains("budget")
    );
    let wide = format!("<root>{}</root>", "<item/>".repeat(200_001));
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &wide);
    assert!(
        syntra_export::pptx::pptx_to_presentation(&bytes)
            .unwrap_err()
            .contains("budget")
    );
}

#[test]
fn external_hyperlinks_are_filtered_and_media_is_budgeted_before_base64() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let links = part(fixture, "ppt/slides/_rels/slide1.xml.rels")
        .replace("https://example.org/safe", "javascript:alert(1)");
    let unsafe_file = replace(fixture, "ppt/slides/_rels/slide1.xml.rels", &links);
    let model = syntra_export::pptx::pptx_to_presentation(&unsafe_file).unwrap();
    let SlideElement::TextBox(text) = &model.slides[0].elements[0] else {
        panic!("textbox")
    };
    assert!(text.content[0].link.is_none());
    assert!(model.metadata.import_warnings.join(" ").contains("unsafe"));
    // A media part can fit the package's 64 MiB part budget while exceeding
    // the raster importer's 32 MiB source limit. Reject it before base64 or
    // image decoding; the smaller inline budget applies after optimization.
    let oversized = replace(
        fixture,
        "ppt/media/pixel.png",
        &"x".repeat(32 * 1024 * 1024 + 1),
    );
    let model = syntra_export::pptx::pptx_to_presentation(&oversized).unwrap();
    assert!(
        !model.slides[0]
            .elements
            .iter()
            .any(|e| matches!(e, SlideElement::Image(_)))
    );
    assert!(
        model
            .metadata
            .import_warnings
            .join(" ")
            .contains("bounded source size")
    );
    let slide = part(fixture, "ppt/slides/slide1.xml");
    let begin = slide.find("<p:pic>").unwrap();
    let end = slide[begin..].find("</p:pic>").unwrap() + begin + 8;
    let slide = slide.replacen(&slide[begin..end], &slide[begin..end].repeat(10), 1);
    let repeated = replace(fixture, "ppt/media/pixel.png", &"x".repeat(1024 * 1024));
    let repeated = replace(&repeated, "ppt/slides/slide1.xml", &slide);
    let model = syntra_export::pptx::pptx_to_presentation(&repeated).unwrap();
    assert_eq!(
        model.slides[0]
            .elements
            .iter()
            .filter(|e| matches!(e, SlideElement::Image(_)))
            .count(),
        0,
        "invalid PNG bytes must never become renderable images, even when reused"
    );
    assert!(
        serde_json::to_vec(&model).unwrap().len() <= syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
    );
    assert!(
        model
            .metadata
            .import_warnings
            .join(" ")
            .contains("could not be decoded")
    );
    // Valid reused rasters, optimization and the per-occurrence serialized
    // budget are covered independently by pptx_import::media_tests.
}

#[test]
fn external_import_cannot_create_a_model_larger_than_the_editor_can_save() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide = part(fixture, "ppt/slides/slide1.xml").replace(
        "Rich ",
        &"x".repeat(syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES),
    );
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &slide);
    assert!(
        syntra_export::pptx::pptx_to_presentation(&bytes)
            .unwrap_err()
            .contains("document content budget")
    );
}

#[test]
fn imported_pivot_count_and_average_follow_office_nonempty_numeric_rules() {
    let mut book =
        syntra_export::xlsx::xlsx_to_workbook(include_bytes!("fixtures/external-rich.xlsx"))
            .unwrap();
    let id = book.pivot_tables[0].id;
    book.sheets[0].set_cell(1, 1, CellValue::Number(40.));
    book.sheets[0].set_cell(2, 1, CellValue::Text("not numeric".into()));
    book.sheets[0].set_cell(3, 1, CellValue::Empty);
    book.pivot_tables[0].aggregation = PivotAggregation::Average;
    book.refresh_pivot(id).unwrap();
    assert!(matches!(
        book.sheets[1].get_cell(1, 1).unwrap().value,
        CellValue::Number(40.)
    ));
    book.pivot_tables[0].aggregation = PivotAggregation::Count;
    book.refresh_pivot(id).unwrap();
    assert!(matches!(
        book.sheets[1].get_cell(1, 1).unwrap().value,
        CellValue::Number(1.)
    ));
    assert!(matches!(
        book.sheets[1].get_cell(2, 1).unwrap().value,
        CellValue::Number(1.)
    ));
}

#[test]
fn relationship_attribute_prefixes_and_invalid_non_ascii_colors_are_safe() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide = part(fixture, "ppt/slides/slide1.xml")
        .replace("xmlns:r=", "xmlns:rel=")
        .replace("r:embed=", "rel:embed=")
        .replace("r:id=", "rel:id=")
        .replace("r:link=", "rel:link=")
        .replace("val=\"123456\"", "val=\"中abc\"");
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &slide);
    let model = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    assert!(
        model.slides[0]
            .elements
            .iter()
            .any(|e| matches!(e, SlideElement::Image(_)))
    );
    let SlideElement::Shape(shape) = &model.slides[0].elements[1] else {
        panic!("shape")
    };
    assert_eq!(shape.fill_color.as_deref(), Some("#CC5500"));
    assert_eq!(shape.border.as_ref().unwrap().color, "#000000");
    let fixture = include_bytes!("fixtures/external-rich.xlsx");
    let styles = part(fixture, "xl/styles.xml").replace("FF123456", "中abcde");
    let bytes = replace(fixture, "xl/styles.xml", &styles);
    assert!(syntra_export::xlsx::xlsx_to_workbook(&bytes).is_ok());
}

#[test]
fn sparse_chart_indices_share_a_document_wide_expansion_budget() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let chart = part(fixture, "ppt/charts/chart1.xml");
    let begin = chart.find("<c:ser>").unwrap();
    let end = chart.find("</c:ser>").unwrap() + 8;
    let series = chart[begin..end].replace(
        "<c:pt idx=\"2\"><c:v>5</c:v>",
        "<c:pt idx=\"99999\"><c:v>5</c:v>",
    );
    let chart = chart.replace(&chart[begin..end], &series.repeat(2));
    let bytes = replace(fixture, "ppt/charts/chart1.xml", &chart);
    let model = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    assert!(
        !model.slides[0]
            .elements
            .iter()
            .any(|e| matches!(e, SlideElement::Chart(_)))
    );
    assert!(
        model
            .metadata
            .import_warnings
            .join(" ")
            .contains("point expansion budget")
    );
}

#[test]
fn master_decorations_and_embedded_background_images_are_real_standard_objects() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide = part(fixture, "ppt/slides/slide1.xml");
    let first = slide.find("</p:sp>").unwrap() + 7;
    let begin = slide[first..].find("<p:sp>").unwrap() + first;
    let end = slide[begin..].find("</p:sp>").unwrap() + begin + 7;
    let decoration = slide[begin..end].replace("id=\"3\"", "id=\"30\"");
    let master = part(fixture, "ppt/slideMasters/slideMaster1.xml")
        .replace("<p:spTree/>", &format!("<p:spTree>{decoration}</p:spTree>"));
    let bytes = replace(fixture, "ppt/slideMasters/slideMaster1.xml", &master);
    let slide = slide.replace(
        "<a:solidFill><a:srgbClr val=\"F0F4F8\"/></a:solidFill>",
        "<a:blipFill><a:blip r:embed=\"img\"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>",
    );
    let bytes = replace(&bytes, "ppt/slides/slide1.xml", &slide);
    let model = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    assert!(matches!(&model.slides[0].elements[0],SlideElement::Shape(s) if s.x==80. && s.y==180.));
    assert!(
        matches!(&model.slides[0].background,Background::Image(url) if url.starts_with("data:image/png;base64,"))
    );
    let exported = syntra_export::pptx::presentation_to_pptx(&model).unwrap();
    assert!(part(&exported, "ppt/slides/slide1.xml").contains("<p:bg><p:bgPr><a:blipFill>"));
    let model = syntra_export::pptx::pptx_to_presentation(&exported).unwrap();
    assert!(
        matches!(&model.slides[0].background,Background::Image(url) if url.starts_with("data:image/png;base64,"))
    );
}

#[test]
fn drawingml_numeric_overflow_is_rejected_before_float_model_conversion() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide = part(fixture, "ppt/slides/slide1.xml");
    let invalid_fields=[
        ("border",slide.replace("w=\"19050\"","w=\"1e300\"")),
        ("padding",slide.replacen("<a:bodyPr/>","<a:bodyPr lIns=\"1e300\"/>",1)),
        ("crop",slide.replace("l=\"10000\"","l=\"1e300\"")),
        ("font",slide.replace("sz=\"2400\"","sz=\"1e300\"")),
        ("nonfinite",slide.replace("sz=\"2400\"","sz=\"NaN\"")),
        ("overflowingparse",slide.replace("sz=\"2400\"","sz=\"1e400\"")),
        ("gradient",slide.replace("<p:bgPr>","<p:bgPr><a:gradFill><a:lin ang=\"1e300\"/></a:gradFill>")),
        ("tablewidth",slide.replace("<p:spTree>","<p:spTree><p:graphicFrame><a:graphic><a:graphicData><a:tbl><a:tblGrid><a:gridCol w=\"1e300\"/></a:tblGrid></a:tbl></a:graphicData></a:graphic></p:graphicFrame>")),
        ("tableheight",slide.replace("<p:spTree>","<p:spTree><p:graphicFrame><a:graphic><a:graphicData><a:tbl><a:tr h=\"1e300\"/></a:tbl></a:graphicData></a:graphic></p:graphicFrame>")),
    ];
    for (field, xml) in invalid_fields {
        let bytes = replace(fixture, "ppt/slides/slide1.xml", &xml);
        let error = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap_err();
        assert!(error.contains("finite geometry budget"), "{field}: {error}");
    }
    // Inherited placeholders/themes go through the same bounded part reader.
    let layout = part(fixture, "ppt/slideLayouts/slideLayout1.xml")
        .replace("cx=\"10477500\"", "cx=\"1e300\"");
    assert_ne!(layout, part(fixture, "ppt/slideLayouts/slideLayout1.xml"));
    let bytes = replace(fixture, "ppt/slideLayouts/slideLayout1.xml", &layout);
    assert!(
        syntra_export::pptx::pptx_to_presentation(&bytes)
            .unwrap_err()
            .contains("finite geometry budget")
    );
}

#[test]
fn bounded_large_drawingml_numbers_still_make_a_reloadable_typed_model() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide=part(fixture,"ppt/slides/slide1.xml")
        .replace("w=\"19050\"","w=\"1000000000000\"")
        .replacen("<a:bodyPr/>","<a:bodyPr lIns=\"1000000000000\"/>",1)
        .replace("sz=\"2400\"","sz=\"1000000000000\"")
        .replace("<p:bgPr><a:solidFill><a:srgbClr val=\"F0F4F8\"/></a:solidFill></p:bgPr>","<p:bgPr><a:gradFill><a:gsLst><a:gs pos=\"0\"><a:srgbClr val=\"FFFFFF\"/></a:gs><a:gs pos=\"100000\"><a:srgbClr val=\"000000\"/></a:gs></a:gsLst><a:lin ang=\"1000000000000\"/></a:gradFill></p:bgPr>");
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &slide);
    let model = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    let reparsed: Presentation =
        serde_json::from_value(serde_json::to_value(&model).unwrap()).unwrap();
    let Background::Gradient(_, _, angle) = reparsed.slides[0].background else {
        panic!("gradient")
    };
    assert!(angle.is_finite() && (0.0..360.0).contains(&angle));
    let SlideElement::TextBox(text) = &reparsed.slides[0].elements[0] else {
        panic!("text")
    };
    assert!(text.padding.is_finite());
    assert_eq!(text.content[0].font_size, Some(10000.));
    // A table is also converted through actual grid/row numeric geometry.
    let slide=part(fixture,"ppt/slides/slide1.xml").replace("<p:spTree>","<p:spTree><p:graphicFrame><p:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"952500\" cy=\"952500\"/></p:xfrm><a:graphic><a:graphicData><a:tbl><a:tblGrid><a:gridCol w=\"1000000000000\"/></a:tblGrid><a:tr h=\"1000000000000\"><a:tc><a:txBody><a:p><a:r><a:t>Large table cell</a:t></a:r></a:p></a:txBody></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
    let model = syntra_export::pptx::pptx_to_presentation(&replace(
        fixture,
        "ppt/slides/slide1.xml",
        &slide,
    ))
    .unwrap();
    let model: Presentation =
        serde_json::from_value(serde_json::to_value(&model).unwrap()).unwrap();
    let SlideElement::Table(table) = &model.slides[0].elements[0] else {
        panic!("table")
    };
    assert!(table.column_widths[0].is_finite() && table.row_heights[0].is_finite());
}

#[test]
fn xlsx_float_metrics_reject_nonfinite_and_out_of_budget_values() {
    let fixture = include_bytes!("fixtures/external-rich.xlsx");
    let styles = part(fixture, "xl/styles.xml").replace("<sz val=\"16\"/>", "<sz val=\"1e300\"/>");
    assert!(
        syntra_export::xlsx::xlsx_to_workbook(&replace(fixture, "xl/styles.xml", &styles)).is_err()
    );
    let sheet = part(fixture, "xl/worksheets/sheet1.xml");
    for (from, to) in [
        ("width=\"20\"", "width=\"1e300\""),
        ("ht=\"30\"", "ht=\"NaN\""),
    ] {
        let bytes = replace(
            fixture,
            "xl/worksheets/sheet1.xml",
            &sheet.replace(from, to),
        );
        assert!(syntra_export::xlsx::xlsx_to_workbook(&bytes).is_err());
    }
}

#[test]
fn external_shared_string_rich_runs_keep_text_and_report_style_downgrade() {
    let fixture = include_bytes!("fixtures/external-shared-rich.xlsx");
    assert!(
        ZipArchive::new(Cursor::new(fixture))
            .unwrap()
            .by_name("customXml/syntra-workbook.json")
            .is_err()
    );
    let model = syntra_export::xlsx::xlsx_to_workbook(fixture).unwrap();
    assert!(
        matches!(&model.sheets[0].get_cell(1,0).unwrap().value,CellValue::Text(text) if text=="East")
    );
    assert!(
        matches!(&model.sheets[0].get_cell(3,0).unwrap().value,CellValue::Text(text) if text=="East")
    );
    assert!(
        model
            .metadata
            .import_warnings
            .join(" ")
            .contains("original per-run formatting")
    );
    // The reference count is two while uniqueCount and actual si are one;
    // shared references are normal and must not be mistaken for an oversized table.
    assert!(part(fixture, "xl/sharedStrings.xml").contains("count=\"2\" uniqueCount=\"1\""));
}

#[test]
fn tiny_external_xlsx_cannot_reserve_from_unbounded_shared_string_headers() {
    let fixture = include_bytes!("fixtures/external-shared-rich.xlsx");
    let table = part(fixture, "xl/sharedStrings.xml");
    for (from, to) in [
        ("uniqueCount=\"1\"", "uniqueCount=\"18446744073709551615\""),
        ("count=\"2\"", "count=\"18446744073709551615\""),
        (
            "uniqueCount=\"1\"",
            "uniqueCount=\"999999999999999999999999999999999999999999999999\"",
        ),
    ] {
        let bytes = replace(fixture, "xl/sharedStrings.xml", &table.replace(from, to));
        assert!(bytes.len() < 100_000);
        let outcome = std::panic::catch_unwind(|| syntra_export::xlsx::xlsx_to_workbook(&bytes));
        assert!(
            outcome.is_ok(),
            "untrusted count must not reach Calamine's reserve"
        );
        assert!(outcome.unwrap().unwrap_err().contains("budget"));
    }
    // Calamine reads this canonical path even if the package relationship is
    // absent. Its actual input must still be protected before construction.
    let links =
        part(fixture, "xl/_rels/workbook.xml.rels").replace("/sharedStrings", "/unknownStrings");
    let bytes = replace(fixture, "xl/_rels/workbook.xml.rels", &links);
    let bytes = replace(
        &bytes,
        "xl/sharedStrings.xml",
        &table.replace("uniqueCount=\"1\"", "uniqueCount=\"18446744073709551615\""),
    );
    assert!(
        syntra_export::xlsx::xlsx_to_workbook(&bytes)
            .unwrap_err()
            .contains("allocation budget")
    );
}

#[test]
fn actual_shared_string_nodes_are_bounded_even_when_headers_understate_them() {
    let fixture = include_bytes!("fixtures/external-shared-rich.xlsx");
    let table = format!(
        "<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"0\" uniqueCount=\"0\">{}</sst>",
        "<si/>".repeat(syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 200 + 1)
    );
    let bytes = replace(fixture, "xl/sharedStrings.xml", &table);
    assert!(
        syntra_export::xlsx::xlsx_to_workbook(&bytes)
            .unwrap_err()
            .contains("actual content exceeds allocation budget")
    );
}

#[test]
fn standard_pptx_page_size_uses_model_pixels_for_landscape_portrait_and_fractional_pages() {
    for (width, height) in [
        (1024., 768.),
        (768., 1024.),
        (1920., 1080.),
        (1280.25, 720.5),
    ] {
        let mut presentation = Presentation::new("Page dimensions".into());
        presentation.metadata.slide_width = width;
        presentation.metadata.slide_height = height;
        let bytes = syntra_export::pptx::presentation_to_pptx(&presentation).unwrap();
        let xml = part(&bytes, "ppt/presentation.xml");
        let expected = format!(
            "<p:sldSz cx=\"{}\" cy=\"{}\"",
            (f64::from(width) * 9525.).round() as i64,
            (f64::from(height) * 9525.).round() as i64
        );
        assert!(xml.contains(&expected), "{xml}");
        assert!(xml.contains("<p:notesSz cx=\"6858000\" cy=\"9144000\"/>"));
        let imported = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
        assert!((imported.metadata.slide_width - width).abs() < 0.001);
        assert!((imported.metadata.slide_height - height).abs() < 0.001);
    }
}

#[test]
fn standard_pptx_export_rejects_invalid_page_size_instead_of_writing_null_or_saturated_geometry() {
    for (width, height) in [
        (f32::NAN, 720.),
        (1280., f32::INFINITY),
        (0., 720.),
        (-1., 720.),
        (100001., 720.),
    ] {
        let mut presentation = Presentation::new("Invalid page dimensions".into());
        presentation.metadata.slide_width = width;
        presentation.metadata.slide_height = height;
        assert!(
            syntra_export::pptx::presentation_to_pptx(&presentation)
                .unwrap_err()
                .contains("page dimensions")
        );
    }
}

#[test]
fn calc_reader_preserves_excel_column_widths_merges_and_short_dates() {
    let fixture = include_bytes!("fixtures/external-rich.xlsx");
    let workbook = replace(
        fixture,
        "xl/styles.xml",
        r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
      <fonts count="1"><font><sz val="11"/><name val="SimSun"/></font></fonts>
      <cellStyleXfs count="1"><xf fontId="0"/></cellStyleXfs>
      <cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs>
      <cellStyles count="1"><cellStyle name="Normal" builtinId="0" xfId="0"/></cellStyles></styleSheet>"#,
    );
    let workbook = replace(
        &workbook,
        "xl/worksheets/sheet1.xml",
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
      <dimension ref="A1:F4"/><sheetFormatPr defaultColWidth="9" defaultRowHeight="18"/>
      <cols><col min="1" max="1" width="17.125"/><col min="2" max="2" width="50.625"/>
      <col min="6" max="6" width="120"/></cols>
      <sheetData><row r="1" ht="48" customHeight="1"><c r="A1" t="inlineStr"><is><t>Title</t></is></c></row>
      <row r="2"><c r="A2" s="1"><v>46266</v></c><c r="C2"><v>42</v></c><c r="F2"><v>6</v></c></row></sheetData>
      <mergeCells count="2"><mergeCell ref="A1:C1"/><mergeCell ref="A2:A4"/></mergeCells></worksheet>"#,
    );
    let book = syntra_export::xlsx::xlsx_to_workbook(&workbook).unwrap();
    let content = serde_json::to_value(&book).unwrap();
    let html = syntra_export::pdf::document_to_reader_html(&content, "calc")
        .unwrap()
        .html;
    for expected in [
        "<col style=\"width:137px\">",
        "<col style=\"width:405px\">",
        "<col style=\"width:72px\">",
        "height:64px",
        "rowspan=\"1\" colspan=\"3\"",
        "rowspan=\"3\" colspan=\"1\" data-short-date",
        ">2026-09-01</td>",
    ] {
        assert!(html.contains(expected), "Missing {expected}");
    }
    let sheets = book.sheets.len();
    assert_eq!(html.matches("<section class=\"sheet\">").count(), sheets);
    let print = syntra_export::pdf::document_to_print_html(&content, "calc").unwrap();
    assert_eq!(
        print.html.matches("<section class=\"sheet\"").count(),
        sheets
    );
    assert!(
        print.html.contains(">6</td>"),
        "The far-right column must remain on the printed page"
    );
}

#[test]
fn new_summary_round_trips_through_office_pivot_parts_without_custom_cache() {
    use syntra_doc_engine::calc::{MergedRange, PivotTable, Workbook};
    let mut book = Workbook::new("Totals".into());
    let sheet = &mut book.sheets[0];
    sheet.set_cell(0, 0, CellValue::Text("Group".into()));
    sheet.set_cell(0, 1, CellValue::Text("Amount".into()));
    for (row, label) in [(1, "A"), (2, "B"), (3, "A")] {
        sheet.set_cell(row, 0, CellValue::Text(label.into()));
        sheet.set_cell(row, 1, CellValue::Number(7.));
    }
    let (pivot, result) = PivotTable::summary(
        sheet,
        MergedRange {
            start: CellRef::new(0, 0),
            end: CellRef::new(3, 1),
        },
        "Pivot1".into(),
    )
    .unwrap();
    book.sheets.push(result);
    book.pivot_tables.push(pivot);
    let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    assert!(
        part(&bytes, "xl/pivotCache/pivotCacheDefinition1.xml")
            .contains(r#"<worksheetSource ref="A1:B4""#)
    );
    assert!(part(&bytes, "xl/pivotTables/pivotTable1.xml").contains(r#"<location ref="A1:B3""#));
    let external = replace(&bytes, "unused", "");
    let mut reopened = syntra_export::xlsx::xlsx_to_workbook(&external).unwrap();
    let pivot = &reopened.pivot_tables[0];
    assert_eq!(pivot.output_rows, 2);
    assert_eq!(pivot.target, CellRef::new(1, 0));
    assert_eq!(pivot.source_start, CellRef::new(1, 0));
    let id = pivot.id;
    assert!(matches!(
        reopened.sheets[1].get_cell(1, 1).unwrap().value,
        CellValue::Number(14.)
    ));
    reopened.sheets[0].set_cell(2, 0, CellValue::Text("A".into()));
    reopened.refresh_pivot(id).unwrap();
    assert_eq!(reopened.pivot_tables[0].output_rows, 1);
    assert!(matches!(
        reopened.sheets[1].get_cell(1, 1).unwrap().value,
        CellValue::Number(21.)
    ));
}

#[test]
fn blank_pivot_keys_do_not_grant_ownership_of_the_next_row() {
    for with_group in [true, false] {
        let mut book = Workbook::new("Totals".into());
        let source = &mut book.sheets[0];
        source.set_cell(0, 0, CellValue::Text("Group".into()));
        source.set_cell(0, 1, CellValue::Text("Amount".into()));
        if with_group {
            source.set_cell(1, 0, CellValue::Text("East".into()));
        }
        source.set_cell(1, 1, CellValue::Number(10.));
        source.set_cell(2, 1, CellValue::Number(20.));
        source.set_cell(3, 0, CellValue::Text(String::new()));
        source.set_cell(3, 1, CellValue::Number(30.));
        let (pivot, mut output) = PivotTable::summary(
            source,
            MergedRange {
                start: CellRef::new(0, 0),
                end: CellRef::new(3, 1),
            },
            "Pivot1".into(),
        )
        .unwrap();
        let below = 1 + pivot.output_rows;
        output.set_cell(below, 0, CellValue::Text("Keep".into()));
        output.set_cell(below, 1, CellValue::Number(99.));
        book.sheets.push(output);
        book.pivot_tables.push(pivot);
        let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
        let definition = part(&bytes, "xl/pivotTables/pivotTable1.xml");
        assert!(definition.contains(&format!(r#"<location ref="A1:B{below}""#)));
        assert!(definition.contains(&format!(r#"<rowItems count="{}""#, below - 1)));
        let standard = replace(&bytes, "unused", "");
        let mut reopened = syntra_export::xlsx::xlsx_to_workbook(&standard).unwrap();
        assert_eq!(reopened.pivot_tables[0].output_rows, below - 1);
        reopened.sheets[0].set_cell(1, 0, CellValue::Empty);
        reopened.refresh_pivot(reopened.pivot_tables[0].id).unwrap();
        assert!(
            matches!(&reopened.sheets[1].get_cell(below, 0).unwrap().value, CellValue::Text(v) if v == "Keep")
        );
        assert!(matches!(
            reopened.sheets[1].get_cell(below, 1).unwrap().value,
            CellValue::Number(99.)
        ));
    }
}

#[test]
fn external_edits_are_authoritative_even_with_a_conflicting_private_model() {
    fn with_private_part(bytes: Vec<u8>, path: &str, model: serde_json::Value) -> Vec<u8> {
        use sha2::{Digest, Sha256};
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut hashes = serde_json::Map::new();
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).unwrap();
            let name = file.name().unwrap().into_owned();
            assert!(!name.starts_with("customXml/"));
            let mut content = Vec::new();
            file.read_to_end(&mut content).unwrap();
            hashes.insert(name, format!("{:x}", Sha256::digest(&content)).into());
        }
        let mut zip = ZipWriter::new_append(archive.into_inner()).unwrap();
        zip.start_file(path, SimpleFileOptions::default()).unwrap();
        serde_json::to_writer(&mut zip, &serde_json::json!({"parts":hashes,"model":model}))
            .unwrap();
        zip.finish().unwrap().into_inner()
    }
    let mut book = Workbook::new("Book".into());
    book.sheets[0].set_cell(0, 0, CellValue::Number(12.));
    let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    let path = "xl/worksheets/sheet1.xml";
    let changed = replace(
        &bytes,
        path,
        &part(&bytes, path).replace("<v>12</v>", "<v>42</v>"),
    );
    let bytes = with_private_part(
        changed,
        "customXml/syntra-workbook.json",
        serde_json::json!(book),
    );
    let imported = syntra_export::xlsx::xlsx_to_workbook(&bytes).unwrap();
    assert!(matches!(
        imported.sheets[0].get_cell(0, 0).unwrap().value,
        CellValue::Number(42.)
    ));
    let mut slides = Presentation::new("Slides".into());
    slides.slides[0].add_text_box(0., 0., 120., 50., "before");
    let bytes = syntra_export::pptx::presentation_to_pptx(&slides).unwrap();
    let path = "ppt/slides/slide1.xml";
    let changed = replace(&bytes, path, &part(&bytes, path).replace("before", "after"));
    let bytes = with_private_part(
        changed,
        "customXml/syntra-presentation.json",
        serde_json::json!(slides),
    );
    let imported = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    assert_eq!(imported.find_text("after"), vec![0]);
    assert!(imported.find_text("before").is_empty());
}

#[test]
fn edit_rich_sheets_by_identity() {
    use syntra_export::xlsx::*;
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/external-rich.xlsx")).unwrap();
    let data = book.sheets[0].id;
    let summary = book.sheets[1].id;
    let i = book.edit_sheet(data, SheetEdit::Duplicate).unwrap();
    assert_ne!(book.sheets[i].charts[0].id, book.sheets[0].charts[0].id);
    assert_eq!(
        book.sheets[i].data_validations.len(),
        book.sheets[0].data_validations.len()
    );
    assert_eq!(book.pivot_tables.len(), 1);
    let j = book.edit_sheet(summary, SheetEdit::Duplicate).unwrap();
    let copy = book.sheets[j].id;
    book.edit_sheet(copy, SheetEdit::MoveTo(0)).unwrap();
    book.edit_sheet(data, SheetEdit::Rename("Source data".into()))
        .unwrap();
    assert_eq!(book.pivot_tables[1].target_sheet_id, copy);
    assert_eq!(book.pivot_tables[1].source_sheet_id, data);
    let reopened = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    assert_eq!(reopened.pivot_tables.len(), 2);
    assert_eq!(reopened.sheets[0].name, book.sheets[0].name);
    book.edit_sheet(data, SheetEdit::Delete).unwrap();
    assert!(book.pivot_tables.is_empty());
}

#[test]
fn nested_timeline_preserves_siblings_and_reports_unmapped_behavior() {
    use syntra_export::pptx::*;
    let bytes = include_bytes!("fixtures/external-rich.pptx");
    let path = "ppt/slides/slide1.xml";
    let xml = part(bytes, path);
    let start = xml.find("<p:par><p:cTn id=\"2\"").unwrap();
    let effect = &xml[start..start + xml[start..].find("</p:par>").unwrap() + 8];
    let second = effect
        .replace("withEffect", "afterEffect")
        .replace("120", "340")
        .replace("id=\"2\"", "id=\"7\"")
        .replace("id=\"3\" dur", "id=\"8\" dur");
    let group = format!(
        r#"<p:seq><p:cTn id="4"><p:childTnLst><p:par><p:cTn id="5"><p:stCondLst><p:cond delay="45"/></p:stCondLst><p:childTnLst>{effect}{second}<p:animMotion><p:cBhvr><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animMotion></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq>"#
    );
    let deck = pptx_to_presentation(&replace(bytes, path, &xml.replace(effect, &group))).unwrap();
    assert!(
        deck.metadata
            .import_warnings
            .iter()
            .any(|w| w.contains("Slide 1, shape 3") && w.contains("animMotion"))
    );
    let reopened = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    for model in [&deck, &reopened] {
        let a = &model.slides[0].animations;
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].timing_path, a[1].timing_path);
        assert_eq!(a[0].timing_path.len(), 2);
        assert!(a[0].timing_path[0].sequential);
        assert_eq!(a[0].timing_path[1].timing.start[0].delay_ms, Some(45));
        assert_eq!(a[0].trigger, AnimationTrigger::WithPrevious);
        assert_eq!(a[1].trigger, AnimationTrigger::AfterPrevious);
        assert_eq!(a[1].timing.start[0].delay_ms, Some(340));
    }
}

#[test]
fn relocated_docx_sections_keep_scope_inheritance_and_number_restart() {
    use syntra_export::docx::*;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, xml) in [
        (
            "_rels/.rels",
            r#"<Relationships><Relationship Id="d" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="custom/story.xml"/></Relationships>"#,
        ),
        (
            "custom/_rels/story.xml.rels",
            r#"<Relationships><Relationship Id="a" Type="rel/header" Target="../a.xml"/><Relationship Id="b" Type="rel/header" Target="b.xml"/><Relationship Id="s" Type="rel/settings" Target="opts.xml"/><Relationship Id="sty" Type="rel/styles" Target="style.xml"/></Relationships>"#,
        ),
        (
            "custom/story.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>
 <w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="a"/><w:headerReference w:type="first" r:id="b"/><w:pgSz w:w="10000" w:h="13000"/><w:titlePg/></w:sectPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p>
 <w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="b"/><w:headerReference w:type="even" r:id="a"/><w:type w:val="oddPage"/><w:pgSz w:w="14000" w:h="11000" w:orient="landscape"/><w:pgNumType w:start="9"/></w:sectPr></w:pPr><w:r><w:t>B</w:t></w:r></w:p>
 <w:p><w:r><w:t>C</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#,
        ),
        ("a.xml", "<hdr><p><r><t>Initial</t></r></p></hdr>"),
        ("custom/b.xml", "<hdr><p><r><t>Next</t></r></p></hdr>"),
        (
            "custom/style.xml",
            r#"<styles><docDefaults><lang val="de-DE"/></docDefaults></styles>"#,
        ),
        (
            "custom/opts.xml",
            "<settings><evenAndOddHeaders/></settings>",
        ),
    ] {
        zip.start_file(path, SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let original = docx_to_writer(&bytes).unwrap();
    assert_eq!(original.professional.language.as_deref(), Some("de-DE"));
    let mut model = original;
    for _ in 0..3 {
        let p = &model.professional;
        assert_eq!(model.body.len(), 3);
        assert_eq!(p.header, "Initial");
        assert!(p.different_first_page && p.even_and_odd_headers);
        assert_eq!(p.first_section.first_header.as_ref().unwrap().text, "Next");
        assert_eq!(p.sections.len(), 2);
        let second = &p.sections[0];
        assert_eq!(second.start_block, 1);
        assert!(second.page_settings.width_mm > model.page_settings.width_mm);
        assert_eq!(second.header.as_ref().unwrap().text, "Next");
        assert_eq!(second.layout.even_header.as_ref().unwrap().text, "Initial");
        assert_eq!(second.layout.page_number_start, Some(9));
        assert_eq!(second.layout.break_kind.as_deref(), Some("oddPage"));
        assert_eq!(p.sections[1].start_block, 2);
        assert!(p.sections[1].header.is_none());
        model = docx_to_writer(&writer_to_docx(&model).unwrap()).unwrap();
    }
    let rels = "custom/_rels/story.xml.rels";
    for target in ["style.xml", "b.xml", "opts.xml"] {
        let broken = replace(
            &bytes,
            rels,
            &part(&bytes, rels).replace(target, "missing.xml"),
        );
        assert!(docx_to_writer(&broken).is_err());
    }
}

#[test]
fn compound_effect_keeps_trigger_and_rejects_dangling_sources() {
    use syntra_export::pptx::*;
    let bytes = include_bytes!("fixtures/external-rich.pptx");
    let path = "ppt/slides/slide1.xml";
    let xml=part(bytes,path).replace(r#"<p:cond delay="120"/>"#,r#"<p:cond delay="120" evt="onClick"><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cond>"#)
 .replace("</p:animEffect>",r#"</p:animEffect><p:seq><p:cTn id="6"><p:childTnLst><p:par><p:cTn id="7" repeatDur="800"><p:childTnLst><p:animMotion path="M 0 0 L 1 1 E" origin="parent"><p:cBhvr><p:cTn id="8" dur="330" repeatCount="2500"><p:stCondLst><p:cond evt="onEnd" delay="25"><p:tn val="3"/></p:cond></p:stCondLst><p:endCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:endCondLst></p:cTn><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animMotion></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq>"#);
    let deck = pptx_to_presentation(&replace(bytes, path, &xml)).unwrap();
    let mut reopened = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    for model in [&deck, &reopened] {
        let slide = &model.slides[0];
        let SlideElement::TextBox(text) = &slide.elements[0] else {
            panic!()
        };
        assert_eq!(slide.animations.len(), 1);
        let a = &slide.animations[0];
        assert_eq!(a.timing.start[0].source, Some(TimingSource::Shape(text.id)));
        assert_eq!(a.behaviors.len(), 2);
        let b = &a.behaviors[1];
        assert!(a.behaviors[0].timing_path.is_empty());
        assert_eq!(b.timing_path.len(), 2);
        assert!(b.timing_path[0].sequential);
        assert!(!b.timing_path[1].sequential);
        assert_eq!(
            b.timing_path[1].timing.repeat_duration_ms,
            Some(TimeValue::Value(800))
        );
        assert_eq!(b.target_id, a.behaviors[0].target_id);
        assert_eq!(
            b.effect,
            AnimationEffect::Motion {
                path: Some("M 0 0 L 1 1 E".into()),
                vectors: AnimationVectors::default(),
                rotation_center: None,
                origin: MotionOrigin::Parent
            }
        );
        assert_eq!(b.timing.duration_ms, Some(TimeValue::Value(330)));
        assert_eq!(b.timing.repeat_count, Some(TimeValue::Value(2500)));
        assert_eq!(b.timing.start[0].source, Some(TimingSource::Node(3)));
        assert_eq!(b.timing.start[0].delay_ms, Some(25));
        assert_eq!(b.timing.end[0].source, Some(TimingSource::Slide));
    }
    let mut broken = reopened.clone();
    broken.slides[0].animations[0].behaviors.remove(0);
    assert!(
        presentation_to_pptx(&broken)
            .unwrap_err()
            .contains("time node 3")
    );
    reopened.slides[0].elements.remove(0);
    assert!(
        presentation_to_pptx(&reopened)
            .unwrap_err()
            .contains("event source")
    );
}

#[test]
fn vectors_roundtrip_without_a_motion_path_or_preset_approximation() {
    use syntra_export::pptx::*;
    let bytes = include_bytes!("fixtures/external-rich.pptx");
    let path = "ppt/slides/slide1.xml";
    let xml = part(bytes, path);
    let start = xml.find("<p:animEffect").unwrap();
    let end = xml.find("</p:animEffect>").unwrap() + "</p:animEffect>".len();
    let common =
        &xml[xml.find("<p:cBhvr>").unwrap()..xml.find("</p:cBhvr>").unwrap() + "</p:cBhvr>".len()];
    let xml = format!(
        r#"{}<p:animMotion origin="layout">{}<p:from x="-3000" y="4000"/><p:to x="12500" y="-25000"/><p:rCtr x="-5000" y="50000"/></p:animMotion><p:animScale zoomContents="0">{}<p:by x="200000" y="150000"/></p:animScale>{}"#,
        &xml[..start],
        common,
        common.replacen("id=\"3\"", "id=\"17\"", 1),
        &xml[end..]
    );
    let deck = pptx_to_presentation(&replace(bytes, path, &xml)).unwrap();
    let saved = presentation_to_pptx(&deck).unwrap();
    let second = pptx_to_presentation(&saved).unwrap();
    for doc in [&deck, &second] {
        let behaviors = &doc.slides[0].animations[0].behaviors;
        assert_eq!(behaviors.len(), 2);
        let point = |x, y| Some(AnimationPoint { x, y });
        assert_eq!(
            behaviors[0].effect,
            AnimationEffect::Motion {
                origin: MotionOrigin::Layout,
                path: None,
                vectors: AnimationVectors {
                    by: None,
                    from: point(-3000, 4000),
                    to: point(12500, -25000)
                },
                rotation_center: point(-5000, 50000)
            }
        );
        assert_eq!(
            behaviors[1].effect,
            AnimationEffect::Scale {
                vectors: AnimationVectors {
                    by: point(200000, 150000),
                    ..Default::default()
                },
                zoom_contents: Some(false)
            }
        );
    }
}
