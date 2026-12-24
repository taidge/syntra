//! Generate standard Office files for independent-reader smoke verification.
//! Usage: cargo run -p syntra-export --example office_fixture_smoke -- <output-dir>
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args_os()
        .nth(1)
        .ok_or("Pass an explicit output directory")?;
    let output = std::path::PathBuf::from(output);
    std::fs::create_dir_all(&output)?;
    layout_fixture(&output)?;
    rules_fixture(&output)?;
    let fields = syntra_export::csv::csv_to_sheet(
        "001,\"a,\"\"b\"\"\r\nc\",\r\n=1+2,\u{4e2d},last\r\n",
        "Fields",
    )?;
    std::fs::write(
        output.join("fields.csv"),
        syntra_export::csv::sheet_to_csv(&fields)?,
    )?;
    let workbook = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
        "../tests/fixtures/external-rich.xlsx"
    ))?;
    let presentation = syntra_export::pptx::pptx_to_presentation(include_bytes!(
        "../tests/fixtures/external-rich.pptx"
    ))?;
    std::fs::write(
        output.join("imported-standard.xlsx"),
        syntra_export::xlsx::workbook_to_xlsx(&workbook)?,
    )?;
    std::fs::write(
        output.join("imported-standard.pptx"),
        syntra_export::pptx::presentation_to_pptx(&presentation)?,
    )?;
    use syntra_doc_engine::slides::*;
    let mut deck = presentation;
    let mut effect = deck.slides[0].animations.remove(0);
    effect.timing_path = vec![TimingGroup {
        index: 1,
        sequential: false,
        timing: NodeTiming {
            start: vec![TimingCondition::at(80)],
            ..Default::default()
        },
    }];
    for (order, trigger) in [
        AnimationTrigger::OnClick,
        AnimationTrigger::WithPrevious,
        AnimationTrigger::AfterPrevious,
    ]
    .into_iter()
    .enumerate()
    {
        effect.trigger = trigger;
        effect.order = order as u32;
        effect.timing.id = Some(10 + effect.order);
        effect.timing.start = vec![TimingCondition::at(effect.order * 120)];
        effect.behaviors[0].timing.id = Some(20 + effect.order);
        effect.behaviors[0].timing.duration_ms = Some(TimeValue::Value(600 + effect.order * 100));
        deck.slides[0].animations.push(effect.clone());
    }
    let slide = &mut deck.slides[0];
    let SlideElement::TextBox(title) = &slide.elements[0] else {
        return Err("missing title".into());
    };
    let trigger = title.id;
    let effects = &mut slide.animations;
    effects[0].timing.start[0].event = Some("onClick".into());
    effects[0].timing.start[0].source = Some(TimingSource::Shape(trigger));
    let mut motion = effects[0].behaviors[0].clone();
    motion.effect = AnimationEffect::Motion {
        path: Some("M 0 0 L 0.5 0 E".into()),
        vectors: AnimationVectors::default(),
        rotation_center: None,
        origin: MotionOrigin::Layout,
    };
    motion.timing = NodeTiming {
        id: Some(30),
        duration_ms: Some(TimeValue::Value(350)),
        repeat_count: Some(TimeValue::Value(2000)),
        start: vec![TimingCondition::at(75)],
        ..Default::default()
    };
    effects[0].behaviors.push(motion);
    effects[2].timing.start[0].event = Some("onEnd".into());
    effects[2].timing.start[0].source = Some(TimingSource::Node(30));
    std::fs::write(
        output.join("timeline.pptx"),
        syntra_export::pptx::presentation_to_pptx(&deck)?,
    )?;
    let mut playback = Presentation::new("Animation playback".into());
    let slide = &mut playback.slides[0];
    let target = slide.add_shape(288., 432., 192., 216., ShapeType::Rectangle);
    if let SlideElement::Shape(shape) = &mut slide.elements[0] {
        shape.fill_color = Some("#EE1122".into());
    }
    for (i, kind) in [
        AnimationEffect::Motion {
            origin: MotionOrigin::Layout,
            path: Some("M 0 0 L 0.4 0 E".into()),
            vectors: AnimationVectors::default(),
            rotation_center: None,
        },
        AnimationEffect::Scale {
            vectors: AnimationVectors {
                by: Some(AnimationPoint {
                    x: 200000,
                    y: 150000,
                }),
                ..Default::default()
            },
            zoom_contents: Some(true),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = Animation::fade(target, i as u32);
        a.behaviors[0].effect = kind;
        a.behaviors[0].timing.duration_ms = Some(TimeValue::Value(1200));
        slide.animations.push(a);
    }
    std::fs::write(
        output.join("playback.pptx"),
        syntra_export::pptx::presentation_to_pptx(&playback)?,
    )?;
    let mut dependency = playback.clone();
    let chain = &mut dependency.slides[0].animations;
    chain[0].timing.id = Some(50);
    chain[1].trigger = AnimationTrigger::AfterPrevious;
    chain[1].timing.start = vec![TimingCondition {
        event: Some("onEnd".into()),
        source: Some(TimingSource::Node(50)),
        delay_ms: Some(350),
    }];
    let bytes = syntra_export::pptx::presentation_to_pptx(&dependency)?;
    let reopened = syntra_export::pptx::pptx_to_presentation(&bytes)?;
    let effects = &reopened.slides[0].animations;
    assert_eq!(effects.len(), 2);
    assert_eq!(effects[0].timing.id, Some(50));
    assert_eq!(effects[1].trigger, AnimationTrigger::AfterPrevious);
    let mut expected = dependency.slides[0].animations[1].timing.start.clone();
    expected[0].event = Some("end".into());
    assert_eq!(effects[1].timing.start, expected);
    let again = syntra_export::pptx::presentation_to_pptx(&reopened)?;
    let second = syntra_export::pptx::pptx_to_presentation(&again)?;
    assert_eq!(second.slides[0].animations[1].timing.start, expected);
    assert_eq!(effects[0].timing_path, effects[1].timing_path);
    std::fs::write(output.join("dependency.pptx"), bytes)?;
    let mut cascade = dependency;
    let slide = &mut cascade.slides[0];
    slide.animations[1].timing.id = Some(60);
    let marker = slide.add_shape(1488., 486., 96., 108., ShapeType::Rectangle);
    if let Some(SlideElement::Shape(shape)) = slide.elements.last_mut() {
        shape.fill_color = Some("#1133EE".into());
    }
    let mut tail = Animation::fade(marker, 2);
    tail.trigger = AnimationTrigger::AfterPrevious;
    tail.timing.start = vec![TimingCondition {
        event: Some("onEnd".into()),
        source: Some(TimingSource::Node(60)),
        delay_ms: Some(250),
    }];
    tail.behaviors[0].effect = AnimationEffect::Motion {
        origin: MotionOrigin::Layout,
        path: Some("M 0 0 L 0.1 0 E".into()),
        vectors: Default::default(),
        rotation_center: None,
    };
    tail.behaviors[0].timing.duration_ms = Some(TimeValue::Value(800));
    slide.animations.push(tail);
    let bytes = syntra_export::pptx::presentation_to_pptx(&cascade)?;
    let reopened = syntra_export::pptx::pptx_to_presentation(&bytes)?;
    let chain = &reopened.slides[0].animations;
    assert_eq!(chain.len(), 3);
    for pair in chain.windows(2) {
        assert_eq!(
            pair[1].timing.start[0].source,
            pair[0].timing.id.map(TimingSource::Node)
        );
        assert_eq!(pair[1].timing.start[0].event.as_deref(), Some("end"));
        assert_eq!(pair[0].timing_path, pair[1].timing_path);
    }
    std::fs::write(
        output.join("cascade.pptx"),
        syntra_export::pptx::presentation_to_pptx(&reopened)?,
    )?;
    if let AnimationEffect::Motion {
        vectors,
        rotation_center,
        path,
        ..
    } = &mut playback.slides[0].animations[0].behaviors[0].effect
    {
        *path = None;
        vectors.from = Some(AnimationPoint { x: -3000, y: 4000 });
        vectors.to = Some(AnimationPoint {
            x: 12500,
            y: -25000,
        });
        *rotation_center = Some(AnimationPoint { x: -5000, y: 50000 });
    }
    std::fs::write(
        output.join("vectors.pptx"),
        syntra_export::pptx::presentation_to_pptx(&playback)?,
    )?;
    {
        use syntra_doc_engine::calc::{CellRef, CellValue, Workbook};
        let mut values = Workbook::new("Values".into());
        let sheet = &mut values.sheets[0];
        for (column, value) in [
            CellValue::Empty,
            CellValue::Text(String::new()),
            CellValue::Text("00123".into()),
            CellValue::Boolean(true),
            CellValue::Boolean(false),
            CellValue::Error("#N/A".into()),
            CellValue::Number(0.125),
            CellValue::Number(1250000.0),
        ]
        .into_iter()
        .enumerate()
        {
            sheet.set_cell(0, column as u32, value);
        }
        for (col, format) in [(6, "0.00%"), (7, "0.00E+00")] {
            sheet
                .cells
                .get_mut(&CellRef::new(0, col))
                .unwrap()
                .format
                .number_format = Some(format.into());
        }
        let bytes = syntra_export::xlsx::workbook_to_xlsx(&values)?;
        std::fs::write(output.join("values.xlsx"), &bytes)?;
        let restored = syntra_export::xlsx::xlsx_to_workbook(&bytes)?;
        std::fs::write(
            output.join("values-roundtrip.xlsx"),
            syntra_export::xlsx::workbook_to_xlsx(&restored)?,
        )?;
    }
    for date1904 in [false, true] {
        use syntra_doc_engine::calc::{CellRef, CellValue, Workbook};
        let mut dates = Workbook::new("Dates".into());
        dates.metadata.date1904 = date1904;
        let sheet = &mut dates.sheets[0];
        for (row, serial) in [0., 1., 59., 60., 61., 61. + 123. / 86_400_000., 61.5]
            .into_iter()
            .enumerate()
        {
            let row = row as u32;
            sheet.set_cell(row, 0, CellValue::Number(serial));
            sheet.set_formula(row, 1, format!("=A{}+1", row + 1));
            for col in 0..2 {
                let cell = sheet
                    .cells
                    .get_mut(&CellRef::new(row, col))
                    .ok_or("missing date cell")?;
                cell.format.number_format = Some("yyyy-mm-dd hh:mm:ss.000".into());
            }
        }
        dates.recalculate();
        let filename = if date1904 {
            "dates-1904.xlsx"
        } else {
            "dates-1900.xlsx"
        };
        std::fs::write(
            output.join(filename),
            syntra_export::xlsx::workbook_to_xlsx(&dates)?,
        )?;
    }
    let mut writer = syntra_doc_engine::WriterDocument::new("Review changes".into());
    writer.add_heading("Alpha", 1).add_paragraph("Beta");
    let original = serde_json::to_value(&writer)?;
    let mut edited = original.clone();
    edited["body"][0]["runs"][0]["text"] = "Al中pha".into();
    edited["body"][1]["runs"][0]["text"] = "Bet".into();
    syntra_doc_engine::writer::track_text_changes(&original, &mut edited, Some("Reviewer"));
    std::fs::write(
        output.join("tracked-standard.docx"),
        syntra_export::docx::writer_to_docx(&serde_json::from_value(edited)?)?,
    )?;
    let mut changed = original.clone();
    let mut end = changed["body"][1].clone();
    end["id"] = serde_json::json!(uuid::Uuid::new_v4());
    end["runs"][0]["text"] = "Conclusion".into();
    changed["body"][1] = end;
    syntra_doc_engine::writer::track_text_changes(&original, &mut changed, Some("Reviewer"));
    std::fs::write(
        output.join("tracked-paragraphs.docx"),
        syntra_export::docx::writer_to_docx(&serde_json::from_value(changed)?)?,
    )?;
    use syntra_doc_engine::writer::{DocumentSection, RunningText, SectionLayout};
    let text = |s: &str| {
        Some(RunningText {
            text: s.into(),
            ..Default::default()
        })
    };
    let p = &mut writer.professional;
    p.header = "Introduction".into();
    p.first_section.first_header = text("Cover");
    p.different_first_page = true;
    p.even_and_odd_headers = true;
    p.sections.push(DocumentSection {
        start_block: 1,
        page_settings: writer.page_settings.clone(),
        header: text("Chapter"),
        footer: Some(RunningText {
            page_numbers: true,
            ..Default::default()
        }),
        different_first_page: false,
        layout: SectionLayout {
            page_number_start: Some(7),
            even_header: text("Verso"),
            ..Default::default()
        },
    });
    std::fs::write(
        output.join("sections.docx"),
        syntra_export::docx::writer_to_docx(&writer)?,
    )?;
    println!("{}", output.display());
    Ok(())
}

// Break the accidental equivalence of sheet order and physical part numbers.
fn layout_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Cursor, Read, Write};
    use syntra_doc_engine::calc::{
        CellRef, CellValue, MergedRange, NamedRange, SheetEdit, Workbook,
    };
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    use zip::{
        ZipArchive,
        write::{SimpleFileOptions, ZipWriter},
    };
    let mut book = Workbook::new("Layout".into());
    book.sheets[0].name = "Summary".into();
    book.sheets[0].set_formula(0, 0, "=Source!D5000+1".into());
    let source = book.add_sheet("Source".into());
    source.set_cell(0, 0, CellValue::Text("Region".into()));
    source.set_cell(4999, 3, CellValue::Number(42.0));
    source.frozen_rows = 2;
    source.frozen_cols = 1;
    source.merged_cells.push(MergedRange {
        start: CellRef::new(0, 0),
        end: CellRef::new(0, 2),
    });
    let sheet_id = source.id;
    book.named_ranges.push(NamedRange {
        name: "SalesArea".into(),
        sheet_id,
        start: CellRef::new(4999, 3),
        end: CellRef::new(4999, 3),
        invalid_reference: false,
    });
    book.add_sheet("Limit".into())
        .set_cell(1_048_575, 16_383, CellValue::Number(77.0));
    book.recalculate();
    let mut input = ZipArchive::new(Cursor::new(workbook_to_xlsx(&book)?))?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..input.len() {
        let mut file = input.by_index(index)?;
        let name = file.name()?.into_owned();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let path = match name.as_str() {
            "xl/worksheets/sheet1.xml" => "xl/worksheets/sheet2.xml",
            "xl/worksheets/sheet2.xml" => "xl/worksheets/sheet1.xml",
            "xl/_rels/workbook.xml.rels" => {
                bytes = String::from_utf8(bytes)?
                    .replace("sheet1.xml", "hold.xml")
                    .replace("sheet2.xml", "sheet1.xml")
                    .replace("hold.xml", "sheet2.xml")
                    .into_bytes();
                &name
            }
            _ => &name,
        };
        out.start_file(path, SimpleFileOptions::default())?;
        out.write_all(&bytes)?;
    }
    let source = out.finish()?.into_inner();
    std::fs::write(output.join("layout-swapped.xlsx"), &source)?;
    let mut restored = xlsx_to_workbook(&source)?;
    let id = restored.sheets[1].id;
    for command in [SheetEdit::Rename("Sales FY".into()), SheetEdit::MoveTo(0)] {
        restored
            .edit_sheet(id, command)
            .map_err(|e| format!("{e:?}"))?;
    }
    restored.recalculate();
    std::fs::write(
        output.join("layout-edited.xlsx"),
        workbook_to_xlsx(&restored)?,
    )?;
    Ok(())
}

fn rules_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{
        CellFormat, CellRef, CellValue, ConditionalFormat, ConditionalRule, DataValidation,
        ValidationRule, Workbook,
    };
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = Workbook::new("Rules".into());
    let sheet = &mut book.sheets[0];
    for (row, value) in [15., 25., 5.].into_iter().enumerate() {
        sheet.set_cell(row as u32, 0, CellValue::Number(value));
    }
    for (limit, color) in [(10., "#FFAA00"), (20., "#008844")] {
        sheet.conditional_formats.push(ConditionalFormat {
            range_start: CellRef::new(0, 0),
            range_end: CellRef::new(2, 0),
            rule: ConditionalRule::GreaterThan(limit),
            format: CellFormat {
                bg_color: Some(color.into()),
                ..Default::default()
            },
        });
    }
    for (col, rule) in [
        (
            1,
            ValidationRule::List(vec!["Open".into(), "Closed".into()]),
        ),
        (2, ValidationRule::CustomFormula("=C1>A1".into())),
    ] {
        sheet.data_validations.push(DataValidation {
            range_start: CellRef::new(0, col),
            range_end: CellRef::new(2, col),
            rule,
            input_message: Some("Choose".into()),
            error_message: Some("Invalid".into()),
        });
    }
    let bytes = workbook_to_xlsx(&book)?;
    std::fs::write(output.join("rules.xlsx"), &bytes)?;
    let restored = xlsx_to_workbook(&bytes)?;
    let sheet = &restored.sheets[0];
    for (row, color) in [(0, Some("#FFAA00")), (1, Some("#008844")), (2, None)] {
        assert_eq!(
            sheet
                .conditional_format_for(row, 0)
                .and_then(|f| f.bg_color.as_deref()),
            color
        );
    }
    assert!(
        sheet
            .validate_value(0, 1, &CellValue::Text("Open".into()))
            .is_ok()
    );
    assert!(
        sheet
            .validate_value(2, 1, &CellValue::Text("Unknown".into()))
            .is_err()
    );
    std::fs::write(
        output.join("rules-roundtrip.xlsx"),
        workbook_to_xlsx(&restored)?,
    )?;
    Ok(())
}
