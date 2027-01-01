//! Reopen the actual exports after history replay and remote rebasing.
use super::snapshot_merge_regressions::{book, edit, saved_peer, split_axis_book};
use super::*;
use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};

#[path = "../../../../../tests/office/output.rs"]
mod output;
use output::{TestResult, run};

fn export(output: &std::path::Path, book: &Book, name: &str) {
    let mut doc: syntra_doc_engine::Workbook =
        serde_json::from_value(book.serialize_raw()).unwrap();
    doc.recalculate();
    std::fs::write(output.join(name), workbook_to_xlsx(&doc).unwrap()).unwrap();
}

#[test]
fn relative_validation_after_roundtrip() -> TestResult {
    run(|output| {
        rules_fixture(output)?;
        for name in ["rules.xlsx", "rules-roundtrip.xlsx"] {
            let rules = xlsx_to_workbook(&std::fs::read(output.join(name)).unwrap()).unwrap();
            let mut editor = Book::default();
            editor.hydrate(serde_json::to_value(rules).unwrap());
            for (r, limit) in [15, 25, 5].into_iter().enumerate() {
                let key = (0, r as u32, 2);
                assert_eq!(
                    editor
                        .validate_edits([(key, limit.to_string().as_str())])
                        .unwrap_err(),
                    "Invalid"
                );
                assert!(
                    editor
                        .validate_edits([(key, (limit + 1).to_string().as_str())])
                        .is_ok()
                );
            }
        }
        Ok(())
    })
}

#[test]
fn xlsx_axis_history() -> TestResult {
    run(|output| {
        layout_fixture(output)?;
        let source =
            xlsx_to_workbook(&std::fs::read(output.join("layout-edited.xlsx")).unwrap()).unwrap();
        let mut b = Book::default();
        b.hydrate(serde_json::to_value(source).unwrap());
        let before = b.serialize_raw();
        for edit in [
            AxisEdit::insert(SheetAxis::Row, 0, 2),
            AxisEdit::insert(SheetAxis::Column, 0, 2),
            AxisEdit::delete(SheetAxis::Row, 0, 1),
            AxisEdit::delete(SheetAxis::Column, 0, 1),
        ] {
            b.edit_sheet(0, SheetEdit::Axis(edit)).unwrap();
        }
        let edited = b.serialize_raw();
        export(output, &b, "layout-axis.xlsx");
        for _ in 0..4 {
            b.travel(false);
        }
        assert_eq!(b.serialize_raw(), before);
        export(output, &b, "layout-undo.xlsx");
        for _ in 0..4 {
            b.travel(true);
        }
        assert_eq!(b.serialize_raw(), edited);
        export(output, &b, "layout-redo.xlsx");
        let mut remote = saved_peer(&mut b);
        remote
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 20, 1)))
            .unwrap();
        remote
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 21, 1)))
            .unwrap();
        edit(&mut remote, 20, 2, "9876");
        assert!(b.apply_snapshot(remote.serialize_raw()));
        assert_eq!(b.undo.entries.len(), 4);
        for _ in 0..4 {
            b.travel(false);
        }
        assert_eq!(b.display(0, 19, 1), "9876");
        export(output, &b, "layout-peer-undo.xlsx");
        for _ in 0..4 {
            b.travel(true);
        }
        assert_eq!(b.display(0, 20, 2), "9876");
        export(output, &b, "layout-peer-redo.xlsx");
        Ok(())
    })
}

#[test]
fn split_axis_history() -> TestResult {
    run(|output| {
        for (axis, label) in [(SheetAxis::Row, "row"), (SheetAxis::Column, "col")] {
            let mut split = split_axis_book(axis, &[3, 5, 7]);
            split.travel(false);
            export(output, &split, &format!("split-{label}-undo.xlsx"));
            split.travel(true);
            export(output, &split, &format!("split-{label}-redo.xlsx"));
        }
        Ok(())
    })
}

#[test]
fn sort_fixed_row_history() -> TestResult {
    run(|output| {
        // The sort keeps C in place but the remote deletion removes B and D.
        // Undo must still put A before C, with the peer value attached to C.
        let mut fixed = book();
        for (i, value) in ["10", "20", "30", "40", "50", "60"].iter().enumerate() {
            edit(&mut fixed, i as u32 + 1, 0, value);
        }
        edit(&mut fixed, 0, 2, "=A7+2");
        fixed
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 2, 1)))
            .unwrap();
        fixed.permute_rows(0, HashMap::from([(2, 1), (4, 2), (1, 4)]));
        let mut peer = saved_peer(&mut fixed);
        peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 1, 2)))
            .unwrap();
        edit(&mut peer, 1, 1, "9876");
        assert!(fixed.apply_snapshot(peer.serialize_raw()));
        for redo in [false, true] {
            fixed.travel(redo);
            fixed.travel(redo);
            export(
                output,
                &fixed,
                if redo {
                    "fixed-redo.xlsx"
                } else {
                    "fixed-undo.xlsx"
                },
            );
        }
        Ok(())
    })
}

#[test]
fn sort_insert_history() -> TestResult {
    run(|output| {
        let mut mixed = book();
        for (row, value) in ["111", "222", "333"].into_iter().enumerate() {
            edit(&mut mixed, row as u32 + 1, 1, value);
        }
        edit(&mut mixed, 0, 3, "=SUM(B2:B4)");
        mixed
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        mixed.permute_rows(0, HashMap::from([(2, 3), (3, 4), (4, 2)]));
        let mut peer = saved_peer(&mut mixed);
        peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 3, 1)))
            .unwrap();
        edit(&mut peer, 2, 2, "9876");
        assert!(mixed.apply_snapshot(peer.serialize_raw()));
        for redo in [false, true] {
            mixed.travel(redo);
            mixed.travel(redo);
            export(
                output,
                &mixed,
                if redo {
                    "sorted-redo.xlsx"
                } else {
                    "sorted-undo.xlsx"
                },
            );
        }
        Ok(())
    })
}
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
    book.named_ranges.push(NamedRange::rectangle(
        "SalesArea",
        sheet_id,
        CellRef::new(4999, 3),
        CellRef::new(4999, 3),
    ));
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
