use std::io::{Cursor, Read};
use syntra_doc_engine::calc::{
    CellRef, CellValue, PivotAggregation, PivotTable, Sheet, SheetChart, SheetChartType, Workbook,
};
use syntra_doc_engine::slides::SlideElement;
use syntra_export::xlsx::{XlsxExportStats, workbook_to_xlsx_with_stats};
use zip::ZipArchive;
fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut xml).unwrap();
    xml
}

#[test]
fn writer_revision_in_a_merged_table_uses_the_owning_cell_and_list_level() {
    use serde_json::json;
    use syntra_doc_engine::writer::{WriterDocument, track_text_changes};
    use syntra_export::docx::writer_to_docx;
    use uuid::Uuid;

    let list = json!({
        "type": "List", "id": Uuid::new_v4(), "ordered": true, "items": [{
            "runs": [{"text":"Parent"}], "children": [{
                "runs": [{"text":"同じ"}, {"text":"同じ", "bold": true}], "children": []
            }]
        }]
    });
    let mut doc = serde_json::to_value(WriterDocument::new("Nested revisions".into())).unwrap();
    doc["body"] = json!([{
        "type":"Table", "id":Uuid::new_v4(), "column_widths":[], "rows":[
            {"cells":[{"col_span":2, "row_span":2, "blocks":[]}]},
            {"cells":[{"col_span":1, "row_span":1, "blocks":[list]}]}
        ]
    }]);
    let mut edited = doc.clone();
    edited["body"][0]["rows"][1]["cells"][0]["blocks"][0]["items"][0]["children"][0]["runs"][1]["text"] =
        json!("同じ字");
    track_text_changes(&doc, &mut edited, Some("Nested reviewer"));
    let bytes = writer_to_docx(&serde_json::from_value(edited).unwrap()).unwrap();
    let xml = part(&bytes, "word/document.xml");
    let (before, insertion) = xml.split_once("<w:ins ").expect("inserted text");
    assert_eq!(
        before.matches("<w:tc>").count(),
        3,
        "skip the merge continuation"
    );
    assert!(
        before
            .rsplit_once("<w:p>")
            .unwrap()
            .1
            .contains("<w:ilvl w:val=\"1\"")
    );
    assert_eq!(xml.matches("<w:ins ").count(), 1);
    let change = insertion.split_once("</w:ins>").unwrap().0;
    assert!(change.contains("w:author=\"Nested reviewer\""));
    assert!(change.contains("<w:b/>"));
    assert!(change.contains(">字</w:t>"));
}

#[test]
fn functional_saved_workbook_csv_recalculates_lazy_conditions_and_lookup_dependencies() {
    let mut book = Workbook::new("Lazy formulas".into());
    let sheet = &mut book.sheets[0];
    sheet.set_formula(0, 0, "=IF(TRUE,3,A1)".into());
    sheet.set_formula(0, 1, "=A1*2".into());
    sheet.set_formula(0, 2, "=SUMIF(A1:A1,3,B1:B1)".into());
    sheet.set_formula(0, 3, "=VLOOKUP(3,A1:B1,2,FALSE)".into());

    // Persisted formula cells have no fresh cache. Match the conversion path:
    // deserialize the saved model, recalculate, then render CSV values.
    let saved = serde_json::to_vec(&book).unwrap();
    let mut loaded: Workbook = serde_json::from_slice(&saved).unwrap();
    loaded.sheets[0].recalculate();
    assert_eq!(
        syntra_export::csv::sheet_to_csv(&loaded.sheets[0]).unwrap(),
        "3,6,6,6\r\n"
    );
    loaded.sheets[0].set_formula(0, 0, "=IF(TRUE,4,A1)".into());
    loaded.sheets[0].set_formula(0, 2, "=SUMIF(A1:A1,4,B1:B1)".into());
    loaded.sheets[0].set_formula(0, 3, "=VLOOKUP(4,A1:B1,2,FALSE)".into());
    loaded.sheets[0].recalculate();
    assert_eq!(
        syntra_export::csv::sheet_to_csv(&loaded.sheets[0]).unwrap(),
        "4,8,8,8\r\n"
    );
}

#[test]
fn vlookup_threshold_result_is_written_to_standard_xlsx_and_csv() {
    let mut book = Workbook::new("Bands".into());
    let sheet = &mut book.sheets[0];
    for (row, key) in [0., 10., 20.].into_iter().enumerate() {
        sheet.set_cell(row as u32, 0, CellValue::Number(key));
        sheet.set_cell(row as u32, 1, CellValue::Number(key + 1.));
    }
    sheet.set_formula(0, 2, "=VLOOKUP(15,A1:B3,2,TRUE)".into());
    sheet.recalculate();
    assert!(
        syntra_export::csv::sheet_to_csv(sheet)
            .unwrap()
            .starts_with("0,1,11\r\n")
    );
    let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    assert!(
        part(&bytes, "xl/worksheets/sheet1.xml")
            .contains("<f>VLOOKUP(15,A1:B3,2,TRUE)</f><v>11</v>")
    );
}

#[test]
fn exact_unicode_lookup_exports_the_recalculated_value() {
    let mut book = Workbook::new("Lookup".into());
    let sheet = &mut book.sheets[0];
    sheet.set_cell(0, 0, CellValue::Text("Été".into()));
    sheet.set_cell(0, 1, CellValue::Number(42.0));
    sheet.set_cell(0, 2, CellValue::Text("ÉTÉ".into()));
    sheet.set_formula(0, 3, "=VLOOKUP(C1,A1:B1,2,FALSE)".into());
    sheet.recalculate();
    assert_eq!(
        syntra_export::csv::sheet_to_csv(sheet).unwrap(),
        "Été,42,ÉTÉ,42\r\n"
    );
    let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    assert!(
        part(&bytes, "xl/worksheets/sheet1.xml")
            .contains("<f>VLOOKUP(C1,A1:B1,2,FALSE)</f><v>42</v>")
    );
}

#[test]
fn external_xlsx_keeps_formulas_and_recalculates_after_edit() {
    let mut book =
        syntra_export::xlsx::xlsx_to_workbook(include_bytes!("fixtures/external-formulas.xlsx"))
            .unwrap();
    assert_eq!(
        book.sheets[0].get_cell(0, 1).unwrap().formula.as_deref(),
        Some("=A1+1")
    );
    book.sheets[0].set_cell(0, 0, CellValue::Number(10.0));
    book.sheets[0].recalculate();
    assert!(matches!(
        book.sheets[0].get_cell(0, 1).unwrap().value,
        CellValue::Number(11.0)
    ));
    let bytes = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    assert!(part(&bytes, "xl/worksheets/sheet1.xml").contains("<f>A1+1</f>"));
}
#[test]
fn sparse_xlsx_visits_only_occupied_cells_and_writes_real_styles() {
    let mut near_stats = None;
    for (row, col) in [(0, 0), (1_048_575, 16_383)] {
        let mut book = Workbook::new("Sparse".into());
        let sheet = &mut book.sheets[0];
        sheet.set_cell(row, col, CellValue::Number(42.0));
        let cell = sheet.cells.get_mut(&CellRef::new(row, col)).unwrap();
        cell.format.bold = true;
        cell.format.text_color = Some("#123456".into());
        cell.format.number_format = Some("0.00%".into());
        let (bytes, stats) = workbook_to_xlsx_with_stats(&book).unwrap();
        assert!(!bytes.is_empty());
        assert_eq!(
            stats,
            XlsxExportStats {
                model_budget_cell_visits: 1,
                coordinate_cell_visits: 1,
                shared_string_cell_visits: 1,
                style_cell_visits: 1,
                worksheet_grouping_cell_visits: 1,
                worksheet_cell_visits: 1,
                emitted_cells: 1,
                ..Default::default()
            }
        );
        assert_eq!(stats.source_cell_visits(), 6);
        if let Some(near) = near_stats {
            assert_eq!(stats, near, "a larger empty rectangle adds no cell visits");
        } else {
            near_stats = Some(stats);
        }
        let xml = part(&bytes, "xl/worksheets/sheet1.xml");
        assert_eq!(xml.matches("<row ").count(), 1);
        assert_eq!(xml.matches("<c ").count(), stats.emitted_cells);
        assert!(xml.contains(&CellRef::new(row, col).to_a1()));
        assert!(xml.contains(" s=\"1\""));
        let styles = part(&bytes, "xl/styles.xml");
        assert!(styles.contains("<b/>"));
        assert!(styles.contains("FF123456"));
        assert!(styles.contains("formatCode=\"0.00%\""));
        assert!(styles.contains("applyNumberFormat=\"1\""));
        let restored = syntra_export::xlsx::xlsx_to_workbook(&bytes).unwrap();
        assert!(matches!(
            restored.sheets[0].get_cell(row, col).unwrap().value,
            CellValue::Number(42.0)
        ));
        let ordinary = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
        assert_eq!(part(&ordinary, "xl/worksheets/sheet1.xml"), xml);
        assert_eq!(part(&ordinary, "xl/styles.xml"), styles);
    }
}

#[test]
fn xlsx_cell_counts_include_stored_empty_cells_and_all_sheets() {
    let empty = Workbook::new("Empty".into());
    let (_, stats) = workbook_to_xlsx_with_stats(&empty).unwrap();
    assert_eq!(stats, XlsxExportStats::default());

    let mut book = Workbook::new("Stored cells".into());
    book.sheets[0].set_cell(0, 0, CellValue::Empty);
    book.sheets.push(Sheet::new("Second".into()));
    book.sheets[1].set_cell(1_048_575, 16_383, CellValue::Text("edge".into()));
    let (bytes, stats) = workbook_to_xlsx_with_stats(&book).unwrap();
    assert_eq!(stats.model_budget_cell_visits, 2);
    assert_eq!(stats.coordinate_cell_visits, 2);
    assert_eq!(stats.shared_string_cell_visits, 2);
    assert_eq!(stats.style_cell_visits, 2);
    assert_eq!(stats.worksheet_grouping_cell_visits, 2);
    assert_eq!(stats.worksheet_cell_visits, 2);
    assert_eq!(stats.source_cell_visits(), 12);
    assert_eq!(stats.emitted_cells, 2);
    let emitted: usize = (1..=2)
        .map(|index| {
            part(&bytes, &format!("xl/worksheets/sheet{index}.xml"))
                .matches("<c ")
                .count()
        })
        .sum();
    assert_eq!(emitted, stats.emitted_cells);
    let restored = syntra_export::xlsx::xlsx_to_workbook(&bytes).unwrap();
    assert!(matches!(
        restored.sheets[0].get_cell(0, 0).unwrap().value,
        CellValue::Empty
    ));
    assert!(matches!(
        &restored.sheets[1].get_cell(1_048_575, 16_383).unwrap().value,
        CellValue::Text(value) if value == "edge"
    ));
}

#[test]
fn xlsx_cell_counts_include_chart_and_pivot_coordinate_lookups() {
    let mut book = Workbook::new("Lookup counts".into());
    let sheet = &mut book.sheets[0];
    sheet.set_cell(0, 0, CellValue::Text("Group".into()));
    sheet.set_cell(0, 1, CellValue::Text("Amount".into()));
    sheet.set_cell(1, 0, CellValue::Text("A".into()));
    sheet.set_cell(1, 1, CellValue::Number(10.0));
    sheet.charts.push(SheetChart {
        drawing: None,
        id: uuid::Uuid::new_v4(),
        title: "Reads an absent coordinate too".into(),
        chart_type: SheetChartType::Bar,
        source: syntra_doc_engine::calc::ChartSource::Selection {
            start: CellRef::new(1, 0),
            end: CellRef::new(1, 2),
        },
        anchor_start: CellRef::new(3, 0),
        anchor_end: CellRef::new(10, 4),
        cached_data: None,
    });
    let sheet_id = sheet.id;
    book.pivot_tables.push(PivotTable {
        id: uuid::Uuid::new_v4(),
        name: "Counts".into(),
        source_sheet_id: sheet_id,
        source_start: CellRef::new(1, 0),
        source_end: CellRef::new(1, 1),
        target_sheet_id: sheet_id,
        target: CellRef::new(3, 0),
        row_field_col: 0,
        value_field_col: 1,
        aggregation: PivotAggregation::Sum,
        filters: vec![],
        output_rows: 0,
    });
    let (bytes, stats) = workbook_to_xlsx_with_stats(&book).unwrap();
    assert_eq!(stats.chart_cell_lookups, 3);
    assert_eq!(
        stats.pivot_cell_lookups, 4,
        "two data cells plus two headers"
    );
    assert_eq!(stats.source_cell_visits(), 4 * 6 + 3 + 4);
    assert_eq!(stats.emitted_cells, 4);
    let chart = part(&bytes, "xl/charts/chart1.xml");
    assert_eq!(chart.matches("<c:ser>").count(), 1);
    // The selected row stays live. Only its generated ordinal labels are literals.
    assert!(chart.contains("<c:val><c:numRef><c:f>&apos;Sheet1&apos;!A2:C2</c:f>"));
    let values = chart
        .split_once("<c:numCache>")
        .unwrap()
        .1
        .split_once("</c:numCache></c:numRef></c:val>")
        .unwrap()
        .0;
    assert!(values.contains("<c:formatCode>General</c:formatCode>"));
    assert!(values.contains("<c:ptCount val=\"3\"/>"));
    assert_eq!(values.matches("<c:pt ").count(), 3);
    for (index, value) in [0, 10, 0].into_iter().enumerate() {
        assert!(values.contains(&format!("<c:pt idx=\"{index}\"><c:v>{value}</c:v></c:pt>")));
    }
    let categories = chart
        .split_once("<c:cat><c:strLit>")
        .unwrap()
        .1
        .split_once("</c:strLit></c:cat>")
        .unwrap()
        .0;
    assert!(categories.contains("<c:ptCount val=\"3\"/>"));
    assert_eq!(categories.matches("<c:pt ").count(), 3);
    for (index, label) in [1, 2, 3].into_iter().enumerate() {
        assert!(categories.contains(&format!("<c:pt idx=\"{index}\"><c:v>{label}</c:v></c:pt>")));
    }
    assert!(part(&bytes, "xl/pivotCache/pivotCacheRecords1.xml").contains("count=\"1\""));
    let mut restored = syntra_export::xlsx::xlsx_to_workbook(&bytes).unwrap();
    let sheet = &mut restored.sheets[0];
    assert!(matches!(
        sheet.get_cell(1, 1).unwrap().value,
        CellValue::Number(10.0)
    ));
    assert_eq!(sheet.charts[0].sources().len(), 1);
    sheet.set_cell(1, 1, CellValue::Number(42.0));
    let (changed, _) = workbook_to_xlsx_with_stats(&restored).unwrap();
    let plot = part(&changed, "xl/charts/chart1.xml");
    assert!(plot.contains("<c:val><c:numRef><c:f>&apos;Sheet1&apos;!A2:C2</c:f>"));
    assert!(plot.contains("<c:pt idx=\"1\"><c:v>42</c:v></c:pt>"));
}
#[test]
fn external_pptx_uses_relationship_order_excludes_orphans_and_reports_fidelity() {
    let presentation = syntra_export::pptx::pptx_to_presentation(include_bytes!(
        "fixtures/external-slide-order.pptx"
    ))
    .unwrap();
    assert_eq!(presentation.slides.len(), 2);
    let text = |index: usize| match &presentation.slides[index].elements[0] {
        SlideElement::TextBox(text) => text.content[0].text.clone(),
        _ => panic!("expected text"),
    };
    assert_eq!(text(0), "Second file, first slide");
    assert_eq!(text(1), "First file, second slide");
    assert!(!presentation.metadata.import_warnings.is_empty());
}

#[test]
fn reordered_external_pptx_keeps_rich_elements_and_explicit_degradation_warnings() {
    // The browser uploads and recovers these same independently authored bytes.
    let bytes = include_bytes!("fixtures/external-rich-reordered.pptx");
    let archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert!(archive.file_names().all(|name| {
        !name
            .expect("valid ZIP entry name")
            .starts_with("customXml/")
    }));
    let order = part(bytes, "ppt/presentation.xml");
    assert!(order.find("r:id=\"leading\"").unwrap() < order.find("r:id=\"slide\"").unwrap());
    let presentation = syntra_export::pptx::pptx_to_presentation(bytes).unwrap();
    assert_eq!(presentation.slides.len(), 2);
    assert!(matches!(&presentation.slides[0].elements[0],
        SlideElement::TextBox(text) if text.content[0].text == "Second file, first slide"));
    let rich = &presentation.slides[1];
    assert!(matches!(&rich.elements[0],
        SlideElement::TextBox(text) if text.content[0].text == "Rich "));
    assert!(matches!(&rich.elements[1],
        SlideElement::Shape(shape) if shape.fill_color == Some("accent2".into())));
    let snapshot = serde_json::to_value(&presentation).unwrap();
    let page = &snapshot["slides"][1];
    let colors = syntra_doc_engine::slides::SlideColors::new(&snapshot, page);
    assert_eq!(
        colors.page().element(&page["elements"][1])["fill_color"],
        "#CC5500"
    );
    assert!(matches!(&rich.elements[2],
        SlideElement::Image(image) if image.url.starts_with("data:image/png;base64,")
            && image.alt_text == "Tiny red pixel"));
    assert!(matches!(&rich.elements[4],
        SlideElement::Chart(chart) if chart.data.datasets[0].values == vec![10., 20., 5.]));
    let warnings = presentation.metadata.import_warnings.join(" ");
    assert!(warnings.contains("External media"));
    assert!(warnings.contains("SmartArt"));
}
