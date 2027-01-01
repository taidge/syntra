//! Fixtures are hand-authored standard Office parts, with no syntra cache.
use calamine::{Data, Reader, Xlsx};
use std::io::{Cursor, Read, Write};
use syntra_doc_engine::{calc::*, slides::*};
use zip::{
    ZipArchive,
    write::{SimpleFileOptions, ZipWriter},
};

#[test]
fn xlsx_threads_keep_identity_topology_mentions_and_retire_unused_parts() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/threads.xlsx");
    let mut book = xlsx_to_workbook(source).unwrap();
    assert_eq!(book.metadata.comment_people.len(), 3);
    let people = &book.metadata.comment_people;
    let comment = book.sheets[0].get_cell(1, 1).unwrap().comment.clone();
    let Some(CellComment::Thread { messages }) = comment.as_deref() else {
        panic!("Expected a conversation")
    };
    let [root, reply, deep] = messages.as_slice() else {
        panic!("Expected three messages")
    };
    assert_eq!(root.text, "See @赵 & <check>");
    assert_eq!(root.done, Some(true));
    assert_eq!(root.created.unwrap().timestamp_subsec_millis(), 123);
    assert_eq!(reply.parent_id, Some(root.id));
    assert_eq!(reply.text, "已审核");
    assert_eq!(deep.parent_id, Some(reply.id));
    assert_eq!(deep.text, " Third\nline ");
    assert_ne!(root.person_id, deep.person_id);
    assert_eq!(
        people[&root.person_id].display_name,
        people[&deep.person_id].display_name
    );
    assert_ne!(
        people[&root.person_id].user_id,
        people[&deep.person_id].user_id
    );
    let [mention] = root.mentions.as_slice() else {
        panic!("Expected mention")
    };
    assert_eq!(
        (mention.start, mention.length, mention.person_id),
        (4, 2, reply.person_id)
    );
    assert!(
        book.metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("threaded comments"))
    );
    book.sheets[0].insert_cols(0, 3);
    book.sheets[0].set_cell(1, 4, CellValue::Number(21.));
    book.sheets.swap(0, 1);
    let mut book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    assert_eq!(book.sheets[1].get_cell(1, 4).unwrap().comment, comment);
    book.sheets[1].delete_cols(4, 1);
    let saved = workbook_to_xlsx(&book).unwrap();
    assert_eq!(
        part(&saved, "xl/persons/person.xml")
            .matches("<person ")
            .count(),
        1
    );
    book.sheets[0].delete_rows(59, 1);
    let saved = workbook_to_xlsx(&book).unwrap();
    assert!(!part(&saved, "[Content_Types].xml").contains("threadedcomments"));
    assert!(!part(&saved, "xl/_rels/workbook.xml.rels").contains("/person"));
    assert!(!part(&saved, "xl/comments2.xml").contains("tc={"));
    assert!(
        xlsx_to_workbook(&saved)
            .unwrap()
            .metadata
            .comment_people
            .is_empty()
    );
}

#[test]
fn xlsx_threads_reject_orphans_cycles_conflicting_owners_and_invalid_mentions() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/threads.xlsx");
    let path = "xl/threadedComments/chain1.xml";
    let original = part(source, path);
    let id = |n: u32| format!("{{ABCDEF00-1111-4222-8333-{n:012}}}");
    for (before, after, reason) in [
        (id(11), id(77), "orphaned"),
        (id(11), id(12), "cyclic"),
        (id(3), id(88), "Unknown threaded comment person"),
        (id(12), id(10), "Duplicate threaded comment"),
        (
            "length=\"2\"".into(),
            "length=\"65\"".into(),
            "Invalid mention",
        ),
        (
            "parentId=".into(),
            "ref=\"A4\" parentId=".into(),
            "changes cell",
        ),
    ] {
        let bytes = replace(source, path, &original.replacen(&before, &after, 1));
        let error = xlsx_to_workbook(&bytes).unwrap_err().to_string();
        assert!(error.contains(path) && error.contains(reason), "{error}");
    }
    let shifted = replace(source, path, &original.replace("ref=\"B2\"", "ref=\"E7\""));
    let book = xlsx_to_workbook(&shifted).unwrap();
    assert!(
        book.metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("placeholder address"))
    );
    assert!(matches!(
        book.sheets[0].get_cell(1, 1).unwrap().comment.as_deref(),
        Some(CellComment::Thread { .. })
    ));
    let missing = replace(source, path, &original.replace(" ref=\"B2\"", ""));
    let mut book = xlsx_to_workbook(&missing).unwrap();
    assert!(matches!(
        book.sheets[0].get_cell(1, 1).unwrap().comment.as_deref(),
        Some(CellComment::Thread { .. })
    ));
    let copy = book.sheets[0].get_cell(1, 1).unwrap().clone();
    book.sheets[1].cells.insert(CellRef::new(1, 1), copy);
    assert!(
        workbook_to_xlsx(&book)
            .unwrap_err()
            .contains("Duplicate threaded comment")
    );
}

#[test]
fn xlsx_notes_follow_cells_and_sheet_local_authors() {
    use syntra_export::xlsx::{workbook_to_xlsx_with_stats, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/sparse-structure.xlsx")).unwrap();
    book.sheets[0].insert_rows(0, 1);
    book.sheets[0].insert_cols(0, 1);
    book.sheets[0].set_cell(60, 27, CellValue::Text("new value".into()));
    book.sheets.swap(0, 1);
    book.add_sheet("No notes".into());
    let (bytes, stats) = workbook_to_xlsx_with_stats(&book).unwrap();
    assert_eq!(stats.coordinate_cell_visits, 5);
    assert_eq!(stats.source_cell_visits(), 30);
    let comments = part(&bytes, "xl/comments2.xml");
    assert_eq!(comments.matches("<author>").count(), 2);
    assert!(!part(&bytes, "xl/worksheets/sheet3.xml").contains("legacyDrawing"));
    let restored = xlsx_to_workbook(&bytes).unwrap();
    for (index, row, col, author, text) in [
        (0, 59, 26, "Pat", "Same address"),
        (1, 1, 1, "Lin & Co.", "Remove with origin"),
        (1, 2, 2, "周", " 空白格\n第二行 "),
        (1, 60, 27, "Lin & Co.", "Keep <0007> & text"),
    ] {
        let note = restored.sheets[index]
            .get_cell(row, col)
            .unwrap()
            .note()
            .unwrap();
        assert_eq!((&*note.author, &*note.text), (author, text));
    }
    let mut data = restored;
    data.sheets[1].delete_rows(1, 1);
    data.sheets[1].delete_cols(1, 1);
    let (saved, _) = workbook_to_xlsx_with_stats(&data).unwrap();
    let comments = part(&saved, "xl/comments2.xml");
    assert!(!comments.contains("Remove with origin"));
    assert_eq!(comments.matches("<comment ").count(), 2);
    assert!(comments.contains(r#"ref="AA60" authorId="1""#));
}

#[test]
fn xlsx_notes_validate_references_and_preserve_drawings() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/drawing-areas.xlsx")).unwrap();
    book.sheets[0].set_comment(1, 1, "Li".into(), "First\r\nline".into());
    book.sheets[0].set_comment(2, 1, "Li".into(), "Next".into());
    let bytes = workbook_to_xlsx(&book).unwrap();
    let restored = xlsx_to_workbook(&bytes).unwrap();
    assert_eq!(restored.sheets[0].images.len(), 6);
    assert_eq!(restored.sheets[0].charts.len(), 1);
    let text = |sheet: &Sheet| sheet.get_cell(1, 1).unwrap().note().unwrap().text.clone();
    assert_eq!(text(&restored.sheets[0]), "First\r\nline");
    let path = "xl/comments1.xml";
    let original = part(&bytes, path);
    for (before, after, reason) in [
        ("authorId=\"0\"", "authorId=\"42\"", "author at B2"),
        ("ref=\"B3\"", "ref=\"B2\"", "Duplicate comment at B2"),
        (
            "ref=\"B2\"",
            "ref=\"XFE1\"",
            "Invalid comment reference XFE1",
        ),
    ] {
        let bad = replace(&bytes, path, &original.replacen(before, after, 1));
        let error = xlsx_to_workbook(&bad).unwrap_err().to_string();
        assert!(error.contains(path) && error.contains(reason), "{error}");
    }
    let rich = original.replace(
        "<t xml:space=\"preserve\">First&#13;\nline</t>",
        "<r><t>East</t></r><r><t>Asia</t></r><rPh sb=\"0\" eb=\"1\"><t>guide</t></rPh>",
    );
    let restored = xlsx_to_workbook(&replace(&bytes, path, &rich)).unwrap();
    assert_eq!(text(&restored.sheets[0]), "EastAsia");
}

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
    edit_part(bytes, path, Some(value))
}

fn edit_part(bytes: &[u8], path: &str, value: Option<&str>) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        if name == path {
            if let Some(xml) = value {
                output
                    .start_file(&name, SimpleFileOptions::default())
                    .unwrap();
                output.write_all(xml.as_bytes()).unwrap();
            }
        } else {
            output
                .start_file(&name, SimpleFileOptions::default())
                .unwrap();
            std::io::copy(&mut file, &mut output).unwrap();
        }
    }
    output.finish().unwrap().into_inner()
}
#[test]
fn cross_sheet_cycle_exports_readable_error_caches_without_losing_formulas() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/formula-errors.xlsx")).unwrap();
    for _ in 0..2 {
        book.recalculate();
        for (tab, col) in [(0, 0), (1, 0), (0, 4)] {
            assert!(
                matches!(&book.sheets[tab].get_cell(0,col).unwrap().value, CellValue::Error(e) if e == "Circular reference")
            );
        }
        book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
        for (index, col, formula, error) in [
            (0, 0, "=Other!A1+1", "#VALUE!"),
            (1, 0, "=Tests!A1+1", "#VALUE!"),
            (0, 4, "=A1*2", "#VALUE!"),
            (0, 1, "=MISSINGFUNC(D1)", "#NAME?"),
        ] {
            let cell = book.sheets[index].get_cell(0, col).unwrap();
            assert_eq!(cell.formula.as_deref(), Some(formula));
            assert!(
                matches!(&cell.value, CellValue::Error(e) if e == error),
                "{cell:?}"
            );
        }
        assert!(matches!(
            book.sheets[0].get_cell(0, 2).unwrap().value,
            CellValue::Number(17.)
        ));
        assert!(matches!(
            book.sheets[0].get_cell(0, 5).unwrap().value,
            CellValue::Number(6.)
        ));
    }
    book.sheets[1].set_cell(0, 0, CellValue::Number(8.));
    book.sheets[0].set_formula(0, 1, "=ABS(D1)".into());
    book.recalculate();
    let saved = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    for (col, expected) in [9., 4., 4., 4., 18., 6.].into_iter().enumerate() {
        assert!(
            matches!(saved.sheets[0].get_cell(0,col as u32).unwrap().value,CellValue::Number(n) if n == expected)
        );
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
    let mut zip = ZipArchive::new(Cursor::new(&raw)).unwrap();
    assert!(zip.by_name("xl/styles.xml").is_err());
    assert!(!part(&raw, "xl/_rels/workbook.xml.rels").contains("/styles"));
    assert!(!part(&raw, "[Content_Types].xml").contains("/xl/styles.xml"));
    assert!(!part(&raw, "xl/worksheets/sheet1.xml").contains(" s=\""));
    let mut imported = syntra_export::xlsx::xlsx_to_workbook(&raw).unwrap();
    let numeric = imported.sheets[0].get_cell(0, 0).unwrap();
    assert_eq!(numeric.format.horizontal_align, HAlign::General);
    assert!(matches!(numeric.value, CellValue::Empty));
    imported.recalculate();
    assert_eq!(
        imported.sheets[0].effective_format(0, 0).horizontal_align,
        HAlign::Right
    );
    assert_eq!(
        imported.sheets[0].effective_format(1, 0).horizontal_align,
        HAlign::Left
    );
    imported.sheets[1].set_cell(0, 1, CellValue::Number(6.0));
    imported.recalculate();
    assert_eq!(
        imported.sheets[0].effective_format(1, 0).horizontal_align,
        HAlign::Right
    );
    assert_eq!(
        imported.sheets[0]
            .get_cell(1, 0)
            .unwrap()
            .format
            .horizontal_align,
        HAlign::General
    );
}

#[test]
fn print_definitions_bind_to_the_owner_and_reject_partial_unions() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let raw = include_bytes!("fixtures/print-settings.xlsx");
    let path = "xl/workbook.xml";
    let xml = part(raw, path);
    let original = "'O''Brien, FY'!$B$3:$D$92";
    let union = format!("{original},'O''Brien, FY'!$F$3:$G$9");
    let imported = xlsx_to_workbook(&replace(raw, path, &xml.replace(original, &union))).unwrap();
    assert_eq!(imported.sheets[0].print_areas.len(), 2);
    assert!(imported.sheets[1].print_areas.is_empty());
    assert_eq!(imported.sheets[0].default_row_height, Some(24.));
    assert_eq!(
        imported.sheets[0]
            .drawing_layout(imported.metadata.date1904)
            .row_offset(4),
        72.
    );
    assert_eq!(
        imported.sheets[0]
            .drawing_layout(imported.metadata.date1904)
            .column_offset(3),
        160.
    );
    let exported = workbook_to_xlsx(&imported).unwrap();
    let restored = xlsx_to_workbook(&exported).unwrap();
    assert_eq!(restored.sheets[0].print_areas[1].end, CellRef::new(8, 6));
    assert_eq!(restored.sheets[0].print_title_rows, Some([0, 0]));
    for suffix in [
        "Other!$F$3:$G$9",
        "'O''Brien, FY'!#REF!",
        "'O''Brien, FY'!$XFE$1",
    ] {
        let invalid = xml.replace(original, &format!("{original},{suffix}"));
        let book = xlsx_to_workbook(&replace(raw, path, &invalid)).unwrap();
        assert!(book.sheets.iter().all(|s| s.print_areas.is_empty()));
        assert!(
            book.metadata
                .import_warnings
                .iter()
                .any(|s| s.contains("reserved defined name"))
        );
    }
}

#[test]
fn hidden_worksheets_retain_their_identity_and_at_least_one_tab_must_remain_visible() {
    use SheetVisibility::*;
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/visibility.xlsx");
    let mut book = xlsx_to_workbook(source).unwrap();
    assert_eq!(book.title, "Overview");
    let states = |book: &Workbook| book.sheets.iter().map(|s| s.visibility).collect::<Vec<_>>();
    assert_eq!(states(&book), [Hidden, Visible, VeryHidden, Visible]);
    let overview = book.sheets[1].id;
    let notes = book.sheets[3].id;
    assert_eq!(
        book.edit_sheet(overview, SheetEdit::Visibility(Hidden)),
        Ok(3)
    );
    for command in [SheetEdit::Delete, SheetEdit::Visibility(VeryHidden)] {
        assert_eq!(
            book.edit_sheet(notes, command),
            Err(SheetEditError::LastSheet)
        );
    }
    assert_eq!(
        book.edit_sheet(overview, SheetEdit::Visibility(Visible)),
        Ok(1)
    );
    assert_eq!(book.edit_sheet(notes, SheetEdit::Delete), Ok(1));
    book.recalculate();
    let mut restored = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    assert_eq!(states(&restored), [Hidden, Visible, VeryHidden]);
    restored.recalculate();
    assert!(matches!(
        restored.sheets[1].get_cell(0, 1).unwrap().value,
        CellValue::Number(18.)
    ));
    restored.sheets[1].visibility = Hidden;
    assert!(
        workbook_to_xlsx(&restored)
            .unwrap_err()
            .contains("visible worksheet")
    );
    let xml = part(source, "xl/workbook.xml");
    for (state, reason) in [("hidden", "visible worksheet"), ("ghost", "ghost")] {
        let invalid = xml.replace(r#"state="visible""#, &format!(r#"state="{state}""#));
        let error = xlsx_to_workbook(&replace(source, "xl/workbook.xml", &invalid)).unwrap_err();
        assert_eq!(error.part, "xl/workbook.xml");
        assert_eq!(
            error.category,
            syntra_doc_engine::diagnostic::Category::InvalidModel
        );
        assert!(error.message.contains(reason), "{error:?}");
    }
}

#[test]
fn normal_font_follows_the_style_xf_and_drives_column_metrics() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/external-rich.xlsx");
    let styles = part(source, "xl/styles.xml")
        .replace("Georgia", "SimSun")
        .replace(
            r#"<cellStyleXfs count="1"><xf numFmtId="0" fontId="0""#,
            r#"<cellStyleXfs count="1"><xf numFmtId="0" fontId="1""#,
        );
    let mut book = xlsx_to_workbook(&replace(source, "xl/styles.xml", &styles)).unwrap();
    for model in [
        &book,
        &xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap(),
    ] {
        let font = model.metadata.normal_font.as_ref().unwrap();
        assert_eq!((font.family.as_str(), font.points), ("SimSun", 16.));
        assert_eq!(model.sheets[0].column_widths[&0], 220.);
    }
    book.metadata.normal_font.as_mut().unwrap().points = f32::NAN;
    assert!(workbook_to_xlsx(&book).is_err());
}

#[test]
fn defined_names_reject_unknown_owners_and_case_insensitive_duplicates() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/scopes.xlsx");
    let xml = part(source, "xl/workbook.xml");
    for (index, reason) in [(3, "localSheetId"), (0, "Duplicate")] {
        let broken = xml.replace(
            r#"name="Rates" localSheetId="1""#,
            &format!(r#"name="rATES" localSheetId="{index}""#),
        );
        assert!(
            xlsx_to_workbook(&replace(source, "xl/workbook.xml", &broken))
                .unwrap_err()
                .message
                .contains(reason)
        );
    }
    let mut book = xlsx_to_workbook(source).unwrap();
    book.named_ranges[2].scope_sheet_id = None;
    assert!(workbook_to_xlsx(&book).unwrap_err().contains("Duplicate"));
    book.named_ranges[2].scope_sheet_id = Some(uuid::Uuid::new_v4());
    assert!(workbook_to_xlsx(&book).unwrap_err().contains("scope"));
}

#[test]
fn qualified_local_name_tracks_rename_and_deleted_target_remains_broken() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/scopes.xlsx")).unwrap();
    let west = book.sheets[0].id;
    let east = book.sheets[1].id;
    book.sheets[2].set_formula(0, 2, "=SUM(West!rATes)+West!OffsetValue".into());
    book.edit_sheet(west, SheetEdit::Rename("Q1's data".into()))
        .unwrap();
    book.recalculate();
    let cell = book.sheets[2].get_cell(0, 2).unwrap();
    assert_eq!(
        cell.formula.as_deref(),
        Some("=SUM('Q1''s data'!rATes)+'Q1''s data'!OffsetValue")
    );
    assert!(matches!(cell.value, CellValue::Number(12.)));
    book.edit_sheet(east, SheetEdit::Delete).unwrap();
    let mut restored = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    restored.recalculate();
    assert_eq!(restored.named_ranges.len(), 3);
    let broken = restored
        .named_ranges
        .iter()
        .find(|r| r.name == "OffsetValue")
        .unwrap();
    assert_eq!(broken.scope_sheet_id, Some(restored.sheets[0].id));
    assert!(broken.invalid_reference);
    for sheet in &restored.sheets {
        assert!(
            matches!(&sheet.get_cell(0, 2).unwrap().value, CellValue::Error(msg) if msg == "#REF!")
        );
    }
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
    book.named_ranges.push(NamedRange::rectangle(
        "Local",
        other_id,
        CellRef::new(0, 0),
        CellRef::new(0, 0),
    ));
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
    assert_eq!(
        reparsed.named_ranges[0]
            .reference
            .area()
            .unwrap()
            .range
            .start,
        CellRef::new(0, 0)
    );
    assert_eq!(
        reparsed.named_ranges[1]
            .reference
            .area()
            .unwrap()
            .range
            .start,
        CellRef::new(1, 0)
    );
    assert!(!reparsed.named_ranges[1].invalid_reference);
    assert!(part(&exported, "xl/workbook.xml").contains("!$A$2</definedName>"));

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
    assert_eq!(book.named_ranges.len(), 2);
    assert_eq!(book.named_ranges[0].name, "SalesValues");
    assert_eq!(book.named_ranges[1].name, "RegionColumn");
    assert_eq!(
        book.named_ranges[1].definition(|_| Some("Data")).unwrap(),
        "OFFSET('Data'!$A$1,0,0,4,1)"
    );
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
    assert_eq!(chart.sources().len(), 1);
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
        part(&exported, "xl/worksheets/_rels/sheet2.xml.rels")
            .contains("../pivotTables/pivotTable1.xml")
    );
    assert!(part(&exported, "xl/pivotTables/pivotTable1.xml").contains("subtotal=\"sum\""));
    assert!(
        part(&exported, "xl/pivotCache/pivotCacheDefinition1.xml")
            .contains("<worksheetSource ref=\"A1:B4\" sheet=\"Data\"")
    );
    assert!(part(&exported, "xl/pivotCache/pivotCacheRecords1.xml").contains("count=\"3\""));
    let reparsed = syntra_export::xlsx::xlsx_to_workbook(&exported).unwrap();
    assert_eq!(reparsed.pivot_tables.len(), 1);
    assert_eq!(reparsed.named_ranges.len(), 2);
    assert_eq!(reparsed.sheets[0].charts[0].sources().len(), 1);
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
fn pptx_transition_sound_distinguishes_continue_stop_and_shared_wave() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/transition-sounds.pptx")).unwrap();
    let first = deck.slides[0].transition.clone().unwrap();
    let Some(TransitionSound::Start {
        ref url,
        ref name,
        looped: true,
        built_in: false,
    }) = first.sound
    else {
        panic!("missing loop")
    };
    assert_eq!(name.as_deref(), Some("Signal & 检查"));
    assert!(url.starts_with("data:audio/wav;base64,UklGR"));
    assert!(deck.slides[1].transition.is_none());
    assert_eq!(
        deck.slides[2].transition.as_ref().unwrap().sound,
        Some(TransitionSound::Stop)
    );
    assert!(
        matches!(&deck.slides[3].transition.as_ref().unwrap().sound,Some(TransitionSound::Start{url:other,looped:false,..}) if other==url)
    );
    let cleared = Transition::change_effect(Some(first.clone()), "none").unwrap();
    assert_eq!(cleared.sound, first.sound);
    deck.slides[0].transition = Transition::change_effect(Some(cleared), "flip");
    let data = presentation_to_pptx(&deck).unwrap();
    assert_eq!(
        part(&data, "ppt/slides/slide1.xml")
            .matches("<p:sndAc>")
            .count(),
        2
    );
    let mut archive = ZipArchive::new(Cursor::new(&data)).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(Result::unwrap)
            .filter(|s| s.ends_with(".wav"))
            .count(),
        1
    );
    assert!(archive.by_name("ppt/media/audio1.wav").is_ok());
    let copy = pptx_to_presentation(&data).unwrap();
    for (slide, other) in deck.slides.iter().zip(copy.slides.iter()) {
        assert_eq!(slide.transition, other.transition);
    }
    deck.apply_transition_all(first);
    let data = presentation_to_pptx(&deck).unwrap();
    assert_eq!(
        ZipArchive::new(Cursor::new(&data))
            .unwrap()
            .file_names()
            .map(Result::unwrap)
            .filter(|s| s.ends_with(".wav"))
            .count(),
        1
    );
    for page in &mut deck.slides {
        page.transition.as_mut().unwrap().sound = None;
    }
    let data = presentation_to_pptx(&deck).unwrap();
    assert!(!part(&data, "[Content_Types].xml").contains("audio/wav"));
    assert!(!part(&data, "ppt/slides/_rels/slide1.xml.rels").contains("/audio"));
}

#[test]
fn pptx_transition_sound_rejects_broken_media_without_losing_navigation() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let src = include_bytes!("fixtures/transition-sounds.pptx");
    let rel = "ppt/slides/_rels/slide1.xml.rels";
    let link = part(src, rel);
    let page = "ppt/slides/slide1.xml";
    for corrupt in [
        replace(
            src,
            rel,
            &link.replace("relationships/audio", "relationships/image"),
        ),
        replace(
            src,
            rel,
            &link.replace(
                "Target=\"../media/pulse.wav\"",
                "TargetMode=\"External\" Target=\"https://invalid.example/pulse.wav\"",
            ),
        ),
        replace(src, page, &part(src, page).replace("pulse1", "missing")),
        replace(
            src,
            page,
            &part(src, page).replace("loop=\"1\"", "loop=\"bad\""),
        ),
        replace(src, "ppt/media/pulse.wav", "RIFFxxxxWAVE"),
        edit_part(src, "ppt/media/pulse.wav", None),
    ] {
        let deck = pptx_to_presentation(&corrupt).unwrap();
        let t = deck.slides[0].transition.as_ref().unwrap();
        assert_eq!(t.sound, None);
        assert_eq!(t.advance_after_ms, Some(3000));
        assert!(
            deck.metadata
                .import_warnings
                .iter()
                .any(|w| w.contains("transition sound"))
        );
    }
    let mut deck = pptx_to_presentation(src).unwrap();
    for value in [
        "data:audio/wav;base64,UklGRg==",
        "https://invalid.example/clip.wav",
    ] {
        let Some(TransitionSound::Start { url, .. }) =
            deck.slides[0].transition.as_mut().unwrap().sound.as_mut()
        else {
            panic!()
        };
        *url = value.into();
        assert!(presentation_to_pptx(&deck).is_err());
    }
}

#[test]
fn pptx_transition_choices_preserve_navigation_and_distinct_effects() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/external-rich.pptx");
    let file = "ppt/slides/slide1.xml";
    let original = part(bytes, file);
    let load = |xml: &str| {
        let s = original.replace(
            r#"<p:transition p14:dur="750"><p:fade/></p:transition>"#,
            xml,
        );
        assert_ne!(s, original);
        pptx_to_presentation(&replace(bytes, file, &s)).unwrap()
    };
    for (effect, expected) in [
        (
            r#"<p:push dir="d"/>"#,
            TransitionEffect::Push {
                dir: SideDirection::Down,
            },
        ),
        (
            r#"<p:wipe dir="u"/>"#,
            TransitionEffect::Wipe {
                dir: SideDirection::Up,
            },
        ),
        (
            r#"<p:cover dir="rd"/>"#,
            TransitionEffect::Cover {
                dir: EightDirection::Corner(CornerDirection::BottomRight),
            },
        ),
        (
            r#"<p:pull dir="lu"/>"#,
            TransitionEffect::Pull {
                dir: EightDirection::Corner(CornerDirection::TopLeft),
            },
        ),
        (
            r#"<p:split dir="out" orient="vert"/>"#,
            TransitionEffect::Split {
                dir: InOut::Out,
                orient: Orientation::Vertical,
            },
        ),
        ("<p:wheel/>", TransitionEffect::Wheel { spokes: 4 }),
        (
            r#"<p:cut thruBlk="true"/>"#,
            TransitionEffect::Cut {
                through_black: true,
            },
        ),
        (
            "",
            TransitionEffect::Cut {
                through_black: false,
            },
        ),
    ] {
        let input = load(&format!(
            r#"<p:transition spd="slow" advTm="0" advClick="false">{effect}</p:transition>"#
        ));
        let expected = Transition {
            sound: None,
            effect: expected,
            speed: Some(TransitionSpeed::Slow),
            advance_after_ms: Some(0),
            advance_on_click: false,
            duration_ms: None,
        };
        assert_eq!(input.slides[0].transition.as_ref(), Some(&expected));
        let saved = presentation_to_pptx(&input).unwrap();
        assert!(!part(&saved, file).contains("p14:dur"));
        let reopened = pptx_to_presentation(&saved).unwrap();
        assert_eq!(reopened.slides[0].transition.as_ref(), Some(&expected));
        let no_effect = Transition::change_effect(Some(expected), "none").unwrap();
        assert!(!no_effect.advance_on_click);
        assert_eq!(no_effect.advance_after_ms, Some(0));
    }
    let choice = |kind: &str| {
        load(&format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <mc:Choice Requires="p14"><p:transition p14:dur="1275" advTm="5100"><p14:{kind} dir="r"/></p:transition></mc:Choice>
        <mc:Fallback><p:transition spd="med" advTm="4800"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#
        ))
    };
    let flip = choice("flip");
    assert_eq!(
        flip.slides[0].transition,
        Some(Transition {
            effect: TransitionEffect::Flip {
                dir: HorizontalDirection::Right
            },
            duration_ms: Some(1275),
            advance_after_ms: Some(5100),
            ..Default::default()
        })
    );
    let fallback = choice("unavailable");
    assert!(
        fallback
            .metadata
            .import_warnings
            .join(" ")
            .contains("fallback")
    );
    assert_eq!(
        fallback.slides[0].transition,
        Some(Transition {
            effect: TransitionEffect::Fade {
                through_black: false
            },
            speed: Some(TransitionSpeed::Med),
            advance_after_ms: Some(4800),
            ..Default::default()
        })
    );
    let bad = load(
        r#"<p:transition advTm="-1" advClick="no" p14:dur="1.5" spd="unknown"><p:push dir="rd"/><p:sndAc><p:endSnd/></p:sndAc></p:transition>"#,
    );
    assert_eq!(
        bad.slides[0].transition,
        Some(Transition {
            sound: Some(TransitionSound::Stop),
            ..Default::default()
        })
    );
    for key in ["advTm", "advClick", "dur", "spd", "push"] {
        assert!(
            bad.metadata.import_warnings.iter().any(|w| w.contains(key)),
            "{key}"
        );
    }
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
    assert_eq!(shape.fill_color, Some("accent2".into()));
    let snapshot = serde_json::to_value(&presentation).unwrap();
    let colors = syntra_doc_engine::slides::SlideColors::new(&snapshot, &snapshot["slides"][0]);
    assert_eq!(
        colors.resolve(shape.fill_color.as_ref().unwrap().base()),
        "#CC5500"
    );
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
        (10., 20., 50., 30.)
    );
    assert_eq!(
        group.transform.unwrap().matrix(),
        [2., 0., 0., 2., 80., 400.]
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
    assert_eq!(slide.transition.as_ref().unwrap().duration_ms, Some(750));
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
            .message
            .contains("budget")
    );
    let wide = format!("<root>{}</root>", "<item/>".repeat(200_001));
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &wide);
    assert!(
        syntra_export::pptx::pptx_to_presentation(&bytes)
            .unwrap_err()
            .message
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
            .message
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
    assert_eq!(shape.fill_color, Some("accent2".into()));
    let snapshot = serde_json::to_value(&model).unwrap();
    let colors = syntra_doc_engine::slides::SlideColors::new(&snapshot, &snapshot["slides"][0]);
    assert_eq!(
        colors.resolve(shape.fill_color.as_ref().unwrap().base()),
        "#CC5500"
    );
    assert_eq!(shape.border.as_ref().unwrap().color, "#000000".into());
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
fn pptx_unlisted_layout_keeps_master_decorations_and_embedded_background_images() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide = part(fixture, "ppt/slides/slide1.xml");
    let first = slide.find("</p:sp>").unwrap() + 7;
    let begin = slide[first..].find("<p:sp>").unwrap() + first;
    let end = slide[begin..].find("</p:sp>").unwrap() + begin + 7;
    let decoration = slide[begin..end].replace("id=\"3\"", "id=\"30\"");
    let master = part(fixture, "ppt/slideMasters/slideMaster1.xml")
        .replace("</p:spTree>", &format!("{decoration}</p:spTree>"))
        .replace(r#"<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="layout"/></p:sldLayoutIdLst>"#, "");
    assert!(!master.contains("sldLayoutIdLst"));
    let bytes = replace(fixture, "ppt/slideMasters/slideMaster1.xml", &master);
    let slide = slide.replace(
        "<a:solidFill><a:srgbClr val=\"F0F4F8\"/></a:solidFill>",
        "<a:blipFill><a:blip r:embed=\"img\"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>",
    );
    let bytes = replace(&bytes, "ppt/slides/slide1.xml", &slide);
    let model = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    assert!(
        matches!(&model.masters[0].decorations[0],SlideElement::Shape(s) if s.x==80. && s.y==180.)
    );
    assert!(
        matches!(&model.slides[0].background,Background::Image(fill) if fill.url.starts_with("data:image/png;base64,"))
    );
    let exported = syntra_export::pptx::presentation_to_pptx(&model).unwrap();
    assert!(part(&exported, "ppt/slides/slide1.xml").contains("<p:bg><p:bgPr><a:blipFill>"));
    assert_eq!(model.masters[0].layouts.len(), 1);
    assert_eq!(
        model.slides[0].layout_id,
        Some(model.masters[0].layouts[0].id)
    );
    assert_eq!(
        syntra_export::pptx::pptx_to_presentation(&exported)
            .unwrap()
            .masters[0]
            .decorations
            .len(),
        1
    );
    let model = syntra_export::pptx::pptx_to_presentation(&exported).unwrap();
    assert!(
        matches!(&model.slides[0].background,Background::Image(fill) if fill.url.starts_with("data:image/png;base64,"))
    );
}

#[test]
fn invalid_qualified_measures_do_not_fall_back_to_default_geometry() {
    let bad = |bytes: &[u8], name: &str, from: &str, to: &str| {
        let xml = part(bytes, name);
        assert_eq!(xml.matches(from).count(), 1, "{from}");
        replace(bytes, name, &xml.replace(from, to))
    };
    let doc = include_bytes!("fixtures/strict-units.docx");
    for (from, to) in [
        ("180mm", "-1mm"),
        ("10.5pt", "1e2pt"),
        ("1.27cm", "5px"),
        ("2in", "1.2.3in"),
        ("-0.75in", "1%"),
    ] {
        let data = bad(doc, "word/document.xml", from, to);
        assert!(syntra_export::docx::docx_to_writer(&data).is_err(), "{to}");
    }
    let sheet = include_bytes!("fixtures/strict-units.xlsx");
    for (from, to) in [("0.25in", "5%"), ("6pt", "12px"), ("12.5%", "2mm")] {
        let data = bad(sheet, "xl/drawings/drawing1.xml", from, to);
        assert!(
            syntra_export::xlsx::xlsx_to_workbook(&data).is_err(),
            "{to}"
        );
    }
    let deck = include_bytes!("fixtures/strict-units.pptx");
    for (from, to) in [
        ("75pt", "5%"),
        ("3810000", "5pt"),
        ("1pc", "1px"),
        ("125%", "5pt"),
    ] {
        let data = bad(deck, "ppt/slides/slide1.xml", from, to);
        assert!(
            syntra_export::pptx::pptx_to_presentation(&data).is_err(),
            "{to}"
        );
    }
}

#[test]
fn drawingml_numeric_overflow_is_rejected_before_float_model_conversion() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide = part(fixture, "ppt/slides/slide1.xml");
    let invalid_fields=[
        ("border",slide.replace("w=\"19050\"","w=\"1e300\"")),
        ("padding",slide.replacen("<a:bodyPr/>","<a:bodyPr lIns=\"1e300\"/>",1)),
        ("padding-outside-coordinate32",slide.replacen("<a:bodyPr/>","<a:bodyPr lIns=\"2147483648\"/>",1)),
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
        assert!(
            error.message.contains("finite geometry budget"),
            "{field}: {error}"
        );
    }
    // Inherited placeholders/themes go through the same bounded part reader.
    let layout = part(fixture, "ppt/slideLayouts/slideLayout1.xml")
        .replace("cx=\"10477500\"", "cx=\"1e300\"");
    assert_ne!(layout, part(fixture, "ppt/slideLayouts/slideLayout1.xml"));
    let bytes = replace(fixture, "ppt/slideLayouts/slideLayout1.xml", &layout);
    assert!(
        syntra_export::pptx::pptx_to_presentation(&bytes)
            .unwrap_err()
            .message
            .contains("finite geometry budget")
    );
}

#[test]
fn bounded_large_drawingml_numbers_still_make_a_reloadable_typed_model() {
    let fixture = include_bytes!("fixtures/external-rich.pptx");
    let slide=part(fixture,"ppt/slides/slide1.xml")
        .replace("w=\"19050\"","w=\"1000000000000\"")
        .replacen("<a:bodyPr/>","<a:bodyPr lIns=\"2147483647\"/>",1)
        .replace("sz=\"2400\"","sz=\"1000000000000\"")
        .replace("<p:bgPr><a:solidFill><a:srgbClr val=\"F0F4F8\"/></a:solidFill></p:bgPr>","<p:bgPr><a:gradFill><a:gsLst><a:gs pos=\"0\"><a:srgbClr val=\"FFFFFF\"/></a:gs><a:gs pos=\"100000\"><a:srgbClr val=\"000000\"/></a:gs></a:gsLst><a:lin ang=\"1000000000000\"/></a:gradFill></p:bgPr>");
    let bytes = replace(fixture, "ppt/slides/slide1.xml", &slide);
    let model = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    let reparsed: Presentation =
        serde_json::from_value(serde_json::to_value(&model).unwrap()).unwrap();
    let Background::Gradient(fill) = &reparsed.slides[0].background else {
        panic!("gradient")
    };
    assert!(matches!(
        fill.geometry,
        syntra_doc_engine::slides::GradientGeometry::Linear {
            angle: 0..21600000,
            ..
        }
    ));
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
            "untrusted header must never size an allocation"
        );
        let error = outcome.unwrap().unwrap_err();
        assert_eq!(
            error.category,
            syntra_doc_engine::diagnostic::Category::ResourceLimit
        );
        assert_eq!(error.part, "xl/sharedStrings.xml");
        assert_eq!(error.location, from.split_once('=').unwrap().0);
    }
    // An unlinked table at the conventional path must never supply cell values
    // or affect the allocation budget of the selected workbook.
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
            .message
            .contains("Unresolved shared string index")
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
            .message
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
        assert_eq!(a[0].timing_path[0].kind, TimingGroupKind::Sequence);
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
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/custom/story.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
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
            r#"<styles><docDefaults><rPrDefault><rPr><lang val="de-DE"/></rPr></rPrDefault></docDefaults></styles>"#,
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
        let runs = |s: &str| {
            syntra_doc_engine::writer::RunningText::from(s)
                .paragraphs
                .remove(0)
                .runs
        };
        assert_eq!(
            p.first_section.header.as_ref().unwrap().paragraphs[0].runs,
            runs("Initial")
        );
        assert!(p.first_section.different_first_page && p.even_and_odd_headers);
        assert_eq!(
            p.first_section.first_header.as_ref().unwrap().paragraphs[0].runs,
            runs("Next")
        );
        assert_eq!(p.sections.len(), 2);
        let second = &p.sections[0];
        assert_eq!(second.start_block, 1);
        assert!(second.page_settings.width_mm > model.page_settings.width_mm);
        assert_eq!(
            second.layout.header.as_ref().unwrap().paragraphs[0].runs,
            runs("Next")
        );
        assert_eq!(
            second.layout.even_header.as_ref().unwrap().paragraphs[0].runs,
            runs("Initial")
        );
        assert_eq!(second.layout.page_number_start, Some(9));
        assert_eq!(second.layout.break_kind.as_deref(), Some("oddPage"));
        assert_eq!(p.sections[1].start_block, 2);
        assert!(p.sections[1].layout.header.is_none());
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
fn interactive_sequences_remain_siblings_and_lose_only_the_deleted_listener() {
    use syntra_export::pptx::*;
    let file = include_bytes!("fixtures/external-rich.pptx");
    let path = "ppt/slides/slide1.xml";
    let xml = part(file, path);
    let i = xml.find("<p:par><p:cTn id=\"2\"").unwrap();
    let effect = &xml[i..i + xml[i..].find("</p:par>").unwrap() + 8];
    let interactive = |id: u32, spid: u32| {
        let body = effect
            .replace("id=\"2\"", &format!("id=\"{}\"", id + 1))
            .replace("id=\"3\" dur", &format!("id=\"{}\" dur", id + 2));
        format!(
            r#"<p:seq><p:cTn id="{id}" nodeType="interactiveSeq" restart="never" evtFilter="cancelBubble"><p:stCondLst><p:cond evt="onClick" delay="125"><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cond></p:stCondLst><p:childTnLst>{body}</p:childTnLst></p:cTn></p:seq>"#
        )
    };
    let seqs = format!(
        "{}{}{}",
        interactive(10, 2),
        interactive(20, 4),
        interactive(30, 99)
    );
    let bytes = replace(file, path, &xml.replace(effect, &seqs));
    let doc = pptx_to_presentation(&bytes).unwrap();
    assert!(
        doc.metadata
            .import_warnings
            .iter()
            .any(|w| w.contains("Missing event shape"))
    );
    assert_eq!(doc.slides[0].animations.len(), 2);
    let output = presentation_to_pptx(&doc).unwrap();
    let xml = part(&output, path);
    assert_eq!(xml.matches("nodeType=\"interactiveSeq\"").count(), 2);
    assert!(xml.find("</p:seq>").unwrap() < xml.find("interactiveSeq").unwrap());
    let mut saved = pptx_to_presentation(&output).unwrap();
    let slide = &mut saved.slides[0];
    let title = slide.elements[0].id();
    let picture = slide.elements[2].id();
    let shape = slide.elements[1].id();
    for (effect, source) in slide.animations.iter().zip([title, picture]) {
        let group = &effect.timing_path[0];
        assert_eq!(
            group.kind,
            TimingGroupKind::Interactive {
                restart: Some("never".into()),
                event_filter: Some("cancelBubble".into())
            }
        );
        assert_eq!(
            group.timing.start[0].source,
            Some(TimingSource::Shape(source))
        );
        assert_eq!(group.timing.start[0].delay_ms, Some(125));
        assert_eq!(effect.behaviors[0].target_id, shape);
    }
    assert!(slide.remove_element(title));
    assert_eq!(slide.animations.len(), 1);
    assert_eq!(slide.animations[0].timing_path[0].timing.id, Some(20));
    let bytes = presentation_to_pptx(&saved).unwrap();
    let mut copy = pptx_to_presentation(&bytes).unwrap();
    let slide = &mut copy.slides[0];
    assert_eq!(
        slide.animations[0].timing_path[0].timing.start[0].source,
        Some(TimingSource::Shape(slide.elements[1].id()))
    );
    let nested = slide.animations[0].timing_path.remove(0);
    slide.animations[0].behaviors[0].timing_path.push(nested);
    assert!(
        presentation_to_pptx(&copy)
            .unwrap_err()
            .contains("must be a root group")
    );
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
        assert_eq!(b.timing_path[0].kind, TimingGroupKind::Sequence);
        assert_eq!(b.timing_path[1].kind, TimingGroupKind::Parallel);
        assert_eq!(
            b.timing_path[1].timing.repeat_duration_ms,
            Some(TimeValue::Value(800))
        );
        assert_eq!(b.target_id, a.behaviors[0].target_id);
        assert_eq!(
            b.effect,
            AnimationEffect::Motion(MotionPath {
                path: Some("M 0 0 L 1 1 E".into()),
                origin: MotionOrigin::Parent,
                ..Default::default()
            })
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
fn vectors_roundtrip_as_editable_offsets_with_an_equivalent_path() {
    use syntra_export::pptx::*;
    let bytes = include_bytes!("fixtures/external-rich.pptx");
    let path = "ppt/slides/slide1.xml";
    let xml = part(bytes, path);
    let start = xml.find("<p:animEffect").unwrap();
    let end = xml.find("</p:animEffect>").unwrap() + "</p:animEffect>".len();
    let common =
        &xml[xml.find("<p:cBhvr>").unwrap()..xml.find("</p:cBhvr>").unwrap() + "</p:cBhvr>".len()];
    let xml = format!(
        r#"{}<p:animMotion origin="layout" rAng="-5400000" pathEditMode="fixed" ptsTypes="Aa">{}<p:from x="-3%" y="4000"/><p:to x="12.5%" y="-25000"/><p:rCtr x="-5%" y="50000"/></p:animMotion><p:animScale zoomContents="0">{}<p:by x="200%" y="150000"/></p:animScale>{}"#,
        &xml[..start],
        common,
        common.replacen("id=\"3\"", "id=\"17\"", 1),
        &xml[end..]
    );
    let deck = pptx_to_presentation(&replace(bytes, path, &xml)).unwrap();
    let saved = presentation_to_pptx(&deck).unwrap();
    let line = r#"path="M -0.03 0.04 L 0.125 -0.25 E""#;
    assert!(part(&saved, path).contains(line));
    let malformed = xml
        .replace("fixed", "rotate")
        .replace("-5400000", "bad")
        .replace("-5%", "2147483.648%")
        .replace("-3%", "NaN%")
        .replace("200%", "0.5");
    let invalid = pptx_to_presentation(&replace(bytes, path, &malformed)).unwrap();
    let warnings = invalid.metadata.import_warnings.join(" ");
    for problem in [
        "Invalid animation vector",
        "Invalid motion pathEditMode",
        "Invalid motion rAng",
        "Missing animation path or destination",
    ] {
        assert!(warnings.contains(problem), "{warnings}");
    }
    let curve = r#"path="M -0.03 0.04 C 0 0 0.2 -0.1 0.125 -0.25 E""#;
    let curved = xml
        .replace(r#"origin="layout""#, &format!(r#"origin="layout" {curve}"#))
        .replace("fixed", "relative")
        .replace("Aa", "Af");
    let authored = pptx_to_presentation(&replace(bytes, path, &curved)).unwrap();
    let output = part(&presentation_to_pptx(&authored).unwrap(), path);
    for expected in [curve, r#"pathEditMode="relative""#, r#"ptsTypes="Af""#] {
        assert!(output.contains(expected));
    }
    assert!(!output.contains(line));
    let second = pptx_to_presentation(&saved).unwrap();
    for doc in [&deck, &second] {
        let behaviors = &doc.slides[0].animations[0].behaviors;
        assert_eq!(behaviors.len(), 2);
        let point = |x, y| Some(AnimationPoint { x, y });
        assert_eq!(
            behaviors[0].effect,
            AnimationEffect::Motion(MotionPath {
                origin: MotionOrigin::Layout,
                path: None,
                vectors: AnimationVectors {
                    by: None,
                    from: point(-3000, 4000),
                    to: point(12500, -25000),
                },
                rotation_center: point(-5000, 50000),
                relative_angle: Some(-5400000),
                edit_mode: Some(MotionEditMode::Fixed),
                point_types: Some("Aa".into()),
            })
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
    let mut edited = second;
    let AnimationEffect::Motion(motion) = &mut edited.slides[0].animations[0].behaviors[0].effect
    else {
        unreachable!()
    };
    motion.vectors.to = None;
    motion.vectors.by = Some(AnimationPoint { x: 10000, y: -1 });
    let output = part(&presentation_to_pptx(&edited).unwrap(), path);
    assert!(output.contains(r#"path="M -0.03 0.04 L 0.07 0.03999 E""#));
    assert!(!output.contains(line));
}

#[test]
fn parent_motion_follows_edited_geometry_and_to_wins_over_by() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = Presentation::new("Parent positions".into());
    deck.metadata.slide_width = 1000.;
    deck.metadata.slide_height = 500.;
    let slide = &mut deck.slides[0];
    let id = slide.add_shape(150., 200., 100., 100., ShapeType::Rectangle);
    slide.animations.push(Animation::fade(id, 0));
    let bytes = presentation_to_pptx(&deck).unwrap();
    let path = "ppt/slides/slide1.xml";
    let xml = part(&bytes, path);
    let start = xml.find("<p:animEffect ").unwrap();
    let behavior = xml[start..].find("<p:cBhvr>").unwrap() + start;
    let xml = format!("{}<p:animMotion>{}", &xml[..start], &xml[behavior..])
        .replace("</p:animEffect>", r#"<p:by x="-5%" y="10%"/><p:from x="27%" y="58%"/><p:to x="52.5%" y="30%"/></p:animMotion>"#);
    let import = |xml: &str| pptx_to_presentation(&replace(&bytes, path, xml)).unwrap();
    let mut deck = import(&xml);
    assert!(
        deck.metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("Slide 1, shape 2: Motion has both to and by"))
    );
    let motion = |deck: &Presentation| {
        let AnimationEffect::Motion(m) = &deck.slides[0].animations[0].behaviors[0].effect else {
            panic!()
        };
        m.clone()
    };
    let source = motion(&deck);
    assert_eq!(source.origin, MotionOrigin::Parent);
    assert_eq!(
        source.vectors.by,
        Some(AnimationPoint { x: -5000, y: 10000 })
    );
    let export = |deck: &Presentation| {
        let saved = presentation_to_pptx(deck).unwrap();
        let xml = part(&saved, path);
        let saved = pptx_to_presentation(&saved).unwrap();
        let m = motion(&saved);
        assert_eq!(m.origin, MotionOrigin::Layout);
        assert!(m.path.is_none());
        assert!(m.vectors.by.is_none());
        assert!(!xml.contains("<p:by "));
        xml
    };
    assert!(export(&deck).contains("M 0.07 0.08 L 0.325 -0.2 E"));
    let SlideElement::Shape(shape) = &mut deck.slides[0].elements[0] else {
        panic!()
    };
    shape.x += 100.;
    shape.y -= 25.;
    shape.rotation = 33.;
    assert!(export(&deck).contains("M -0.03 0.13 L 0.225 -0.15 E"));
    assert_eq!(motion(&deck), source);

    let relative = import(&xml.replace(r#"<p:to x="52.5%" y="30%"/>"#, ""));
    assert!(
        part(&presentation_to_pptx(&relative).unwrap(), path).contains("M 0.07 0.08 L 0.02 0.18 E")
    );
    let overflow = import(&xml.replace("52.5%", "-2147483648"));
    assert!(
        presentation_to_pptx(&overflow)
            .unwrap_err()
            .contains("Motion offset")
    );
    // Reparenting a direct child must preserve the path. An invalid
    // later behavior must not partially convert an earlier one.
    let mut grouped = deck.clone();
    let slide = &mut grouped.slides[0];
    let id = slide.elements[0].id();
    let other = slide.add_shape(720., 90., 120., 60., ShapeType::Rectangle);
    let behavior = &mut slide.animations[0].behaviors;
    let mut invalid = behavior[0].clone();
    invalid.effect = AnimationEffect::Motion(motion(&overflow));
    behavior.push(invalid);
    let before = serde_json::to_value(&*slide).unwrap();
    assert!(slide.group_elements(&[id, other], (1000., 500.)).is_err());
    assert_eq!(before, serde_json::to_value(&*slide).unwrap());
    slide.animations[0].behaviors.pop();
    slide.group_elements(&[id, other], (1000., 500.)).unwrap();
    assert_eq!(motion(&grouped).origin, MotionOrigin::Layout);
    assert!(export(&grouped).contains("M -0.03 0.13 L 0.225 -0.15 E"));
    let curve = r#"origin="parent" path="M 0 0 C 0 1 1 0 1 1 E""#;
    let mut explicit = import(&xml.replace("<p:animMotion>", &format!("<p:animMotion {curve}>")));
    let slide = &mut explicit.slides[0];
    let id = slide.elements[0].id();
    let other = slide.add_shape(20., 10., 120., 60., ShapeType::Rectangle);
    slide.group_elements(&[id, other], (1000., 500.)).unwrap();
    let saved = part(&presentation_to_pptx(&explicit).unwrap(), path);
    assert!(saved.contains(curve));
    assert!(saved.contains(r#"<p:by x="-5000" y="10000"/>"#));
}

#[test]
fn docx_structural_diagnostics_locate_corrupt_and_incomplete_parts() {
    use syntra_doc_engine::diagnostic::Category;
    use syntra_export::docx::docx_to_writer;
    let fixture = include_bytes!("fixtures/render-audit.docx");
    for (path, content, location) in [
        ("word/document.xml", "<document/>", "/document/body"),
        (
            "word/document.xml",
            "<document><body/></document><x/>",
            "byte 28",
        ),
        ("word/document.xml", "<document><body>", "byte 16"),
        ("word/document.xml", "<document><body/></wrong>", "byte 17"),
        ("word/styles.xml", "<styles><style/>", "byte 16"),
        ("word/styles.xml", "", "byte 0"),
    ] {
        assert!(!part(fixture, path).is_empty());
        let error = docx_to_writer(&replace(fixture, path, content)).unwrap_err();
        assert_eq!(error.category, Category::InvalidXml, "{error}");
        assert_eq!(error.part, path);
        assert_eq!(error.location, location, "{content}");
    }
    let deep = format!(
        "<document><body>{}{}</body></document>",
        "<x>".repeat(255),
        "</x>".repeat(255)
    );
    assert_eq!(
        docx_to_writer(&replace(fixture, "word/document.xml", &deep))
            .unwrap_err()
            .category,
        Category::ResourceLimit
    );
}

#[test]
fn packages_cannot_change_family_or_hide_unsupported_variants() {
    use syntra_doc_engine::diagnostic::Category;
    use syntra_export::{docx::docx_to_writer, pptx::pptx_to_presentation, xlsx::xlsx_to_workbook};
    let word = include_bytes!("fixtures/render-audit.docx");
    let excel = include_bytes!("fixtures/external-formulas.xlsx");
    let slides = include_bytes!("fixtures/external-rich.pptx");
    for error in [
        docx_to_writer(excel).unwrap_err(),
        docx_to_writer(slides).unwrap_err(),
        xlsx_to_workbook(word).unwrap_err(),
        xlsx_to_workbook(slides).unwrap_err(),
        pptx_to_presentation(word).unwrap_err(),
        pptx_to_presentation(excel).unwrap_err(),
    ] {
        assert_eq!(error.category, Category::InvalidPackage, "{error}");
        assert_eq!(error.part, "[Content_Types].xml");
    }
    let types = "[Content_Types].xml";
    for (source, path) in [
        (&word[..], "word/document.xml"),
        (&excel[..], "xl/workbook.xml"),
        (&slides[..], "ppt/presentation.xml"),
    ] {
        for (removed, category) in [
            (types, Category::MissingPart),
            ("_rels/.rels", Category::InvalidRelationship),
            (path, Category::MissingPart),
        ] {
            let package = edit_part(source, removed, None);
            let issue = match path {
                "word/document.xml" => docx_to_writer(&package).unwrap_err(),
                "xl/workbook.xml" => xlsx_to_workbook(&package).unwrap_err(),
                _ => pptx_to_presentation(&package).unwrap_err(),
            };
            assert_eq!(
                (issue.category, issue.part.as_str()),
                (category, removed),
                "{path}"
            );
        }
    }
    let declaration = r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#;
    let default = declaration.replace(
        "Override PartName=\"/word/document.xml\"",
        "Default Extension=\"XML\"",
    );
    // Keep the independent app part correctly typed while varying only the main part.
    let app = r#"<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#;
    docx_to_writer(&replace(
        word,
        types,
        &format!("<Types>{default}{app}</Types>"),
    ))
    .unwrap();
    let wrong = r#"<Override PartName="/word/document.xml" ContentType="application/xml"/>"#;
    for body in [
        String::new(),
        format!("{default}{wrong}"),
        default.repeat(2),
        declaration.repeat(2),
        format!(
            "{declaration}{}",
            declaration.replace("document.xml", "other.xml")
        ),
        declaration.replace("Override", "Default"),
    ] {
        let input = replace(word, types, &format!("<Types>{body}{app}</Types>"));
        let error = docx_to_writer(&input).unwrap_err();
        assert_eq!(error.part, types);
        assert_eq!(error.category, Category::InvalidPackage);
    }
    for relationships in [
        "<Relationships/>",
        r#"<Relationships><Relationship Id="a" Type="rel/officeDocument" Target="word/other.xml"/></Relationships>"#,
        r#"<Relationships><Relationship Id="a" Type="rel/officeDocument" TargetMode="External" Target="word/document.xml"/></Relationships>"#,
        r#"<Relationships><Relationship Id="a" Type="rel/officeDocument" Target="word/document.xml"/><Relationship Id="b" Type="rel/officeDocument" Target="word/document.xml"/></Relationships>"#,
    ] {
        let error = docx_to_writer(&replace(word, "_rels/.rels", relationships)).unwrap_err();
        assert_eq!(error.category, Category::InvalidRelationship);
        assert_eq!(error.part, "_rels/.rels");
    }
    let empty = replace(excel, "xl/workbook.xml", "<workbook><sheets/></workbook>");
    assert_eq!(
        xlsx_to_workbook(&empty).unwrap_err().category,
        Category::MissingSheet
    );
    for mime in [
        "application/vnd.ms-word.document.macroEnabled.main+xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
        "application/vnd.ms-office.vbaProject",
        "application/vnd.ms-excel.sheet.binary.macroEnabled.main",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    ] {
        let manifest = format!(
            r#"<Types><Override PartName="/word/document.xml" ContentType="{mime}"/></Types>"#
        );
        let error = docx_to_writer(&replace(word, "[Content_Types].xml", &manifest)).unwrap_err();
        assert_eq!(error.category, Category::Unsupported, "{mime}");
        assert_eq!(error.location, "/word/document.xml");
    }
    let compound = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
    for error in [
        docx_to_writer(compound).unwrap_err(),
        xlsx_to_workbook(compound).unwrap_err(),
        pptx_to_presentation(compound).unwrap_err(),
    ] {
        assert_eq!(error.category, Category::Unsupported);
        assert_eq!(error.location, "container");
    }
}

#[test]
fn binary_workbook_is_readable_but_rejected_as_xlsx_at_the_binary_part() {
    use syntra_doc_engine::diagnostic::Category;
    use syntra_export::xlsx::xlsx_to_workbook;

    let bytes = include_bytes!("fixtures/binary.xlsb");
    let mut reader = calamine::Xlsb::new(Cursor::new(bytes)).unwrap();
    let data = reader.worksheet_range("Data").unwrap();
    // Calamine 0.39 reads the full BrtCellRk record, but skips the two
    // BrtShortRk records. LibreOffice checks the complete row in variants.
    assert_eq!(
        data.get_value((0, 0)).and_then(calamine::DataType::as_f64),
        Some(12.)
    );
    let error = xlsx_to_workbook(bytes).unwrap_err();
    assert_eq!(error.category, Category::Unsupported);
    assert_eq!(error.part, "[Content_Types].xml");
    assert_eq!(error.location, "/xl/workbook.bin");
}

#[test]
fn docx_deleted_image_relationship_and_repeated_media_have_locations() {
    use syntra_doc_engine::diagnostic::Category;
    use syntra_export::docx::docx_to_writer;
    let mut seed = 37u32;
    let pixels = image::RgbImage::from_fn(768, 512, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [_, r, g, b] = seed.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut png = Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    assert!(png.get_ref().len() >= 1024 * 1024);
    let package = |repeats: usize, include_relation: bool| {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        for (name, xml) in [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.start_file("word/document.xml", options).unwrap();
        write!(
            zip,
            "<document><body><p><r>{}</r></p></body></document>",
            r#"<drawing><blip embed="pic"/></drawing>"#.repeat(repeats)
        )
        .unwrap();
        zip.start_file("word/_rels/document.xml.rels", options)
            .unwrap();
        let relation = if include_relation {
            r#"<Relationship Id="pic" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>"#
        } else {
            ""
        };
        write!(zip, "<Relationships>{relation}</Relationships>").unwrap();
        zip.start_file("word/media/image1.png", options).unwrap();
        zip.write_all(png.get_ref()).unwrap();
        zip.finish().unwrap().into_inner()
    };
    let good = docx_to_writer(&package(1, true)).unwrap();
    assert!(good.metadata.import_diagnostics.is_empty());
    assert!(
        good.body
            .iter()
            .any(|b| matches!(b, syntra_doc_engine::writer::Block::Paragraph(p) if p.runs.iter().any(|r|r.picture.is_some())))
    );
    let missing = docx_to_writer(&package(1, false)).unwrap();
    let notices = &missing.metadata.import_diagnostics;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].category, Category::Omission);
    assert_eq!(notices[0].part, "word/document.xml");
    assert_eq!(notices[0].location, "byte 31");
    let limit = docx_to_writer(&package(16, true)).unwrap_err();
    assert_eq!(limit.category, Category::ResourceLimit);
    assert_eq!(limit.part, "word/document.xml");
}

#[test]
#[ignore = "requires the LibreOffice resave from check-writer-revisions-lo.py"]
fn calc_resaved_color_filters_reimport() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let folder = std::path::PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    for (stage, expected) in [
        ("edited", [vec![4, 5, 6], vec![2, 3, 4, 7]]),
        ("defaults", [vec![8], vec![5, 6, 8]]),
        ("replaced", [vec![2, 7], vec![2, 4, 5]]),
    ] {
        let bytes = std::fs::read(folder.join(format!("colored-{stage}-lo.xlsx"))).unwrap();
        let book = xlsx_to_workbook(&bytes).unwrap();
        let after = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
        for b in [book, after] {
            assert_eq!(b.sheets.len(), 2);
            for (sheet, rows) in b.sheets.iter().zip(&expected) {
                assert!(
                    sheet.auto_filter.is_some(),
                    "{stage} {} {:?}",
                    sheet.name,
                    b.metadata.import_warnings
                );
                assert!(
                    sheet.hidden_rows.is_empty(),
                    "{stage} {} {:?}",
                    sheet.name,
                    sheet.hidden_rows
                );
                let mask = sheet.filter_mask(false);
                assert_eq!(
                    &(2..=8).filter(|i| !mask.hidden(i - 1)).collect::<Vec<_>>(),
                    rows,
                    "{stage} {}",
                    sheet.name
                );
            }
        }
    }
}

#[test]
fn worksheet_color_filters_resolve_styles_and_preserve_visibility_on_invalid_rules() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let raw = include_bytes!("fixtures/colored.xlsx");
    let path = "xl/worksheets/sheet1.xml";
    let xml = part(raw, path);
    for broken in [
        xml.replace(r#"<colorFilter dxfId="1""#, r#"<colorFilter dxfId="999""#),
        xml.replace(r#"<colorFilter dxfId="1""#, r#"<colorFilter dxfId="0""#),
        xml.replace("<colorFilter ", r#"<colorFilter cellColor="bogus" "#),
        xml.replace(r#"<colorFilter dxfId="1""#, "<colorFilter"),
    ] {
        assert_ne!(xml, broken);
        let book = xlsx_to_workbook(&replace(raw, path, &broken)).unwrap();
        assert!(
            book.metadata
                .import_warnings
                .iter()
                .any(|msg| msg.contains("Unsupported worksheet filter"))
        );
        assert!(book.sheets[0].auto_filter.is_none());
        assert!(book.sheets[0].hidden_rows.iter().copied().eq([2, 5, 6, 7]));
        assert!(book.sheets[1].auto_filter.is_some());
    }
    let mut book = xlsx_to_workbook(raw).unwrap();
    book.sheets.swap(0, 1);
    for sheet in &mut book.sheets {
        assert!(sheet.hidden_rows.is_empty());
        sheet.insert_cols(1, 1);
        sheet.insert_rows(3, 1);
    }
    let bytes = workbook_to_xlsx(&book).unwrap();
    let mut reopened = xlsx_to_workbook(&bytes).unwrap();
    assert!(reopened.metadata.import_warnings.is_empty());
    for (sheet, visible) in reopened.sheets.iter_mut().zip([[3, 5, 8], [2, 5, 6]]) {
        assert!(
            sheet
                .auto_filter
                .as_ref()
                .unwrap()
                .columns
                .keys()
                .copied()
                .eq([2])
        );
        assert!(sheet.hidden_rows.is_empty());
        let mask = sheet.filter_mask(false);
        assert!((2..=9).filter(|r| !mask.hidden(r - 1)).eq(visible));
        sheet.delete_cols(2, 1);
        assert!(sheet.auto_filter.as_ref().unwrap().columns.is_empty());
        assert_eq!(sheet.filter_mask(false).hidden_rows().count(), 0);
    }
}

#[test]
fn function_catalog_and_cached_results_match_independent_examples() {
    use syntra_doc_engine::calc::{CellValue, SCALAR_FUNCTIONS, Sheet};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../../../tests/office/formulas.json")).unwrap();
    assert_eq!(SCALAR_FUNCTIONS.len(), cases.len());
    let sheet = Sheet::new("Arity".into());
    for (case, &(name, min, max)) in cases.iter().zip(SCALAR_FUNCTIONS) {
        assert_eq!(case["name"], name);
        assert_eq!(case["min"], min);
        assert_eq!(case["max"], max);
        assert!(case["args"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(case["cases"].as_array().unwrap().len(), 4);
        if max == 255 {
            let formula = format!("={name}({})", vec!["1"; max].join(","));
            assert!(
                !matches!(sheet.evaluate_formula(&formula), CellValue::Error(_)),
                "{name}(255 arguments)"
            );
        }
        for n in min.checked_sub(1).into_iter().chain([max + 1]) {
            let formula = format!("={name}({})", vec!["1"; n].join(","));
            assert!(
                matches!(sheet.evaluate_formula(&formula), CellValue::Error(e) if e == if n==256 {"Formula exceeds calculation budget"} else {"#VALUE!"}),
                "{name}({n} arguments)"
            );
        }
    }
    for (epoch, raw) in [
        (
            false,
            include_bytes!("fixtures/functions-1900.xlsx").as_slice(),
        ),
        (
            true,
            include_bytes!("fixtures/functions-1904.xlsx").as_slice(),
        ),
    ] {
        let mut book = xlsx_to_workbook(raw).unwrap();
        assert!(
            book.metadata.import_warnings.is_empty(),
            "{:?}",
            book.metadata.import_warnings
        );
        let formulas: Vec<_> = book.sheets[0]
            .cells
            .values()
            .filter(|cell| cell.formula.is_some())
            .collect();
        assert_eq!(formulas.len(), 4 * cases.len() + 1);
        assert!(
            formulas
                .iter()
                .all(|cell| matches!(cell.value, CellValue::Number(-999.)))
        );
        for edited in [false, true] {
            if edited {
                book.sheets[0].set_cell(1, 0, CellValue::Number(12.));
            }
            assert!(!book.recalculate().budget_exceeded);
            let after = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
            for model in [&book, &after] {
                assert_eq!(model.metadata.date1904, epoch);
                let sheet = &model.sheets[0];
                for (r, case) in cases.iter().enumerate() {
                    for (c, test) in case["cases"].as_array().unwrap().iter().enumerate() {
                        let formula = test[0].as_str().unwrap();
                        assert!(formula.contains(&format!("{}(", case["name"].as_str().unwrap())));
                        let cell = sheet.get_cell(r as u32 + 1, c as u32 + 3).unwrap();
                        assert_eq!(
                            cell.formula.as_deref().unwrap().trim_start_matches('='),
                            formula
                        );
                        let expected = if edited {
                            test.get(2).unwrap_or(&test[1])
                        } else {
                            &test[1]
                        };
                        let matches = match &cell.value {
                            CellValue::Number(n)
                                if matches!(expected.as_str(), Some("@now" | "@today")) =>
                            {
                                n.is_finite() && *n > 40000.
                            }
                            CellValue::Number(n) => {
                                expected.as_f64().is_some_and(|v| (v - n).abs() < 1e-9)
                            }
                            CellValue::Text(s) => !s.starts_with('#') && expected == s,
                            CellValue::Boolean(b) => expected == b,
                            CellValue::Error(e) => e.starts_with('#') && expected == e,
                            _ => false,
                        };
                        assert!(
                            matches,
                            "{formula}: expected {expected}, got {:?}",
                            cell.value
                        );
                    }
                }
            }
            book = after;
        }
    }
}

#[test]
fn rich_color_runs_survive_roundtrip_edits_and_sparse_filters() {
    use syntra_doc_engine::calc::{CellRef, CellValue, ColorFilter, FilterRule, TextRun, Workbook};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let raw = include_bytes!("fixtures/rich-colors.xlsx");
    let mut book = xlsx_to_workbook(raw).unwrap();
    for _ in 0..2 {
        assert!(
            book.metadata.import_warnings.is_empty(),
            "{:?}",
            book.metadata.import_warnings
        );
        let sheet = &mut book.sheets[0];
        let cell = sheet.get_cell(1, 1).unwrap();
        let text = "\u{7532} & blue \u{1f600}";
        assert!(matches!(&cell.value, CellValue::Text(v) if v == text));
        let parts = TextRun::parts(text, &cell.text_runs)
            .map(|(s, c)| (s, c.css()))
            .collect::<Vec<_>>();
        assert_eq!(
            parts,
            [
                ("\u{7532} & ", None),
                ("blue", Some("#3366FF".into())),
                (" \u{1f600}", Some("#DD2233".into()))
            ]
        );
        assert!(sheet.get_cell(2, 1).unwrap().text_runs.is_empty());
        assert_eq!(cell.text_runs, sheet.get_cell(6, 1).unwrap().text_runs);
        assert!(sheet.hidden_rows.is_empty());
        for (color, visible) in [
            ("auto", vec![2, 3, 6, 7, 8]),
            ("000000", vec![5, 6]),
            ("#DD2233", vec![2, 4, 5, 7]),
            ("none", (2..=8).collect()),
            ("3366FF", vec![2, 4, 7]),
        ] {
            let filter = ColorFilter::parse(color != "none", color).unwrap();
            sheet
                .auto_filter
                .as_mut()
                .unwrap()
                .columns
                .insert(1, FilterRule::Color(filter));
            let mask = sheet.filter_mask(false);
            assert_eq!(
                (2..=8).filter(|r| !mask.hidden(r - 1)).collect::<Vec<_>>(),
                visible,
                "{color}"
            );
        }
        book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    }
    let mut broken = book.clone();
    broken.sheets[0]
        .cells
        .get_mut(&CellRef::new(1, 1))
        .unwrap()
        .text_runs[0]
        .end = 1;
    assert!(workbook_to_xlsx(&broken).is_err());
    assert!(serde_json::from_value::<Workbook>(serde_json::to_value(broken).unwrap()).is_err());
    let sheet = &mut book.sheets[0];
    sheet.set_cell(1, 1, CellValue::Text("changed".into()));
    sheet.set_formula(3, 1, "=2".into());
    sheet.insert_rows(1, 1);
    sheet.insert_cols(1, 1);
    assert!(sheet.get_cell(2, 2).unwrap().text_runs.is_empty());
    assert!(sheet.get_cell(4, 2).unwrap().text_runs.is_empty());
    assert_eq!(sheet.get_cell(7, 2).unwrap().text_runs.len(), 3);
    let mask = sheet.filter_mask(false);
    assert!((2..=9).filter(|r| !mask.hidden(r - 1)).eq([8]));
}

#[test]
fn color_filter_is_represented_even_with_no_other_styles() {
    use syntra_doc_engine::calc::{
        AutoFilter, CellRef, CellValue, ColorFilter, FilterRule, MergedRange, Workbook,
    };
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = Workbook::new("Colors".into());
    let sheet = &mut book.sheets[0];
    sheet.set_cell(0, 0, CellValue::Text("Header".into()));
    sheet.set_cell(1, 0, CellValue::Number(42.));
    sheet.auto_filter = Some(AutoFilter {
        range: MergedRange {
            start: CellRef::new(0, 0),
            end: CellRef::new(1, 0),
        },
        columns: [(
            0,
            FilterRule::Color(ColorFilter::parse(false, "#22cc66").unwrap()),
        )]
        .into(),
    });
    let output = workbook_to_xlsx(&book).unwrap();
    assert!(part(&output, "xl/styles.xml").contains(r#"<dxfs count="1">"#));
    let book = xlsx_to_workbook(&output).unwrap();
    assert!(book.sheets[0].filter_mask(false).hidden(1));
    assert!(book.sheets[0].hidden_rows.is_empty());
    assert!(ColorFilter::parse(false, "auto").is_none());
    assert!(ColorFilter::parse(true, "none").is_none());
    for text in ["", "#fff", "#00GG22", "FF000000", "##000000"] {
        assert!(ColorFilter::parse(true, text).is_none());
    }
}

#[test]
fn worksheet_date_groups_use_calendar_defaults_and_reject_invalid_filters() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let raw = include_bytes!("fixtures/grouped-1904.xlsx");
    let path = "xl/worksheets/sheet1.xml";
    let xml = part(raw, path);
    for broken in [
        xml.replace(r#"blank="1""#, r#"blank="1" calendarType="hijri""#),
        xml.replace(r#"minute="30""#, r#"minute="60""#),
        xml.replace(r#"year="2025""#, ""),
        xml.replace(r#"dateTimeGrouping="minute""#, r#"dateTimeGrouping="week""#),
    ] {
        assert_ne!(xml, broken);
        let book = xlsx_to_workbook(&replace(raw, path, &broken)).unwrap();
        assert!(
            book.metadata
                .import_warnings
                .iter()
                .any(|msg| msg.contains("Unsupported worksheet filter"))
        );
        let sheet = &book.sheets[0];
        assert!(sheet.auto_filter.is_none());
        assert!(sheet.hidden_rows.iter().copied().eq([1, 4, 6, 9, 10]));
    }
    let defaults = xml.replace(r#"month="1" day="1" "#, "");
    assert_ne!(defaults, xml);
    let book = xlsx_to_workbook(&replace(raw, path, &defaults)).unwrap();
    assert!(book.metadata.import_warnings.is_empty());
    assert!(book.sheets[0].hidden_rows.is_empty());
    assert!(
        book.sheets[0]
            .filter_mask(true)
            .hidden_rows()
            .eq([1, 4, 6, 9, 10])
    );
    let canonical = part(&workbook_to_xlsx(&book).unwrap(), path);
    assert!(canonical.contains(r#"year="2025" month="1" day="1" hour="9" minute="30""#));
}

#[test]
fn unsupported_or_ambiguous_worksheet_filter_preserves_saved_visibility() {
    use syntra_export::xlsx::xlsx_to_workbook;
    let raw = include_bytes!("fixtures/filtered.xlsx");
    let path = "xl/worksheets/sheet1.xml";
    let xml = part(raw, path);
    for broken in [
        xml.replace("colId=\"1\"", "colId=\"0\""),
        xml.replace("colId=\"1\"", "colId=\"3\""),
        xml.replace(
            "<filter val=\"East\"/>",
            "<dateGroupItem year=\"2026\" month=\"15\" dateTimeGrouping=\"month\"/>",
        ),
        xml.replace("greaterThanOrEqual", "invalid"),
    ] {
        assert_ne!(xml, broken);
        let book = xlsx_to_workbook(&replace(raw, path, &broken)).unwrap();
        assert!(
            book.metadata
                .import_warnings
                .iter()
                .any(|msg| msg.contains("Unsupported worksheet filter"))
        );
        let sheet = &book.sheets[0];
        assert!(sheet.auto_filter.is_none());
        assert!(sheet.hidden_rows.iter().copied().eq([3, 4, 5, 8, 10]));
    }
}

#[test]
fn worksheet_filter_follows_header_and_criteria_through_empty_rows_and_deletions() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/filtered.xlsx")).unwrap();
    book.sheets[0].insert_rows(3, 2);
    let bytes = workbook_to_xlsx(&book).unwrap();
    let mut restored = xlsx_to_workbook(&bytes).unwrap();
    let sheet = &mut restored.sheets[0];
    assert!(sheet.filter_mask(false).hidden_rows().eq([3, 4, 5, 6, 10]));
    assert!(sheet.hidden_rows.iter().copied().eq([7, 12]));
    sheet.delete_cols(1, 1);
    let filter = sheet.auto_filter.as_ref().unwrap();
    assert!(filter.columns.keys().copied().eq([1]));
    assert_eq!(filter.range.end.col, 2);
    assert!(sheet.filter_mask(false).hidden_rows().eq([3, 4, 6, 10]));
    sheet.delete_rows(1, 1);
    assert!(sheet.auto_filter.is_none());
    assert!(sheet.hidden_rows.iter().copied().eq([6, 11]));
}

#[test]
fn rank_filter_recomputes_stale_cutoff_and_rejects_invalid_limits() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/ranked.xlsx");
    let path = "xl/worksheets/sheet1.xml";
    let xml = part(source, path);
    let stale = xml
        .replace("filterVal=\"70\"", "filterVal=\"-42\"")
        .replace("val=\"2\"", "val=\"2.0\"");
    let book = xlsx_to_workbook(&replace(source, path, &stale)).unwrap();
    assert!(book.sheets[0].hidden_rows.is_empty());
    let emitted = part(&workbook_to_xlsx(&book).unwrap(), path);
    assert!(emitted.contains("filterVal=\"70\""));
    for limit in [
        "0",
        "501",
        "2.5",
        "NaN",
        "-1",
        "101\" percent=\"1",
        "2\" top=\"bad",
    ] {
        let broken = xml.replace("val=\"2\"", &format!("val=\"{limit}\""));
        let book = xlsx_to_workbook(&replace(source, path, &broken)).unwrap();
        assert!(book.sheets[0].auto_filter.is_none(), "{limit}");
        assert!(
            book.sheets[0]
                .hidden_rows
                .iter()
                .copied()
                .eq([2, 6, 7, 8, 9])
        );
        assert!(
            book.metadata
                .import_warnings
                .iter()
                .any(|s| s.contains("Unsupported worksheet filter"))
        );
    }
}

#[test]
fn fixed_arrays_recalculate_members_dependencies_errors_and_scalar_reductions() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/arrays.xlsx");
    let mut book = xlsx_to_workbook(source).unwrap();
    for (x, results) in [
        (
            2.,
            [
                [4., 16., 16., 82., 0., -8.],
                [6., 12., 18., 152., 6., 0.],
                [8., 24., 48., 40., 12., 12.],
            ],
        ),
        (
            5.,
            [
                [10., 16., 40., 106., 8., 4.],
                [6., 12., 18., 182., 6., 0.],
                [8., 24., 48., 64., 12., 12.],
            ],
        ),
    ] {
        book.sheets[0].set_cell(1, 0, CellValue::Number(x));
        assert!(!book.recalculate().budget_exceeded);
        book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
        let sheet = &book.sheets[0];
        for (r, row) in results.into_iter().enumerate() {
            for (c, n) in row.into_iter().enumerate() {
                let cell = sheet.get_cell(1 + r as u32, 2 + c as u32).unwrap();
                if (r, c) == (1, 5) {
                    assert!(matches!(&cell.value,CellValue::Error(s) if s=="#DIV/0!"));
                } else {
                    assert!(
                        matches!(cell.value,CellValue::Number(v) if v==n),
                        "{r},{c} {:?} != {n}",
                        cell.value
                    );
                }
            }
        }
        assert_eq!(
            sheet.get_cell(1, 2).unwrap().array,
            Some(ArrayFormula::Anchor { rows: 3, cols: 2 })
        );
        assert_eq!(
            sheet.get_cell(3, 3).unwrap().array,
            Some(ArrayFormula::Member { row: 2, col: 1 })
        );
    }
    let path = "xl/worksheets/sheet1.xml";
    for invalid in [
        "C2:E4",
        "C2:XFD1048576",
        "C3:D4",
        "C2:B1",
        "C2:",
        "C2:D4:E5",
    ] {
        let bytes = replace(source, path, &part(source, path).replace("C2:D4", invalid));
        assert!(xlsx_to_workbook(&bytes).is_err(), "{invalid}");
    }
    book.sheets[0].set_cell(2, 3, CellValue::Number(2.));
    assert!(workbook_to_xlsx(&book).is_err());
    assert!(serde_json::from_value::<Workbook>(serde_json::to_value(book).unwrap()).is_err());
}

#[test]
fn sparse_endpoints_shared_and_array_formulas_remain_distinct() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/arrays.xlsx");
    let path = "xl/worksheets/sheet1.xml";
    let raw = part(source, path)
        .replace(
            "<f>SUM(C2:E4)</f>",
            r#"<f t="shared" ref="F3:F4" si="7">D3+$A$2</f>"#,
        )
        .replace("<f>D4+E2</f>", r#"<f t="shared" si="7"/>"#)
        .replace(
            "</sheetData>",
            r#"<row r="1048576"><c r="XFD1048576"><f>F4+1</f><v>-7</v></c></row></sheetData>"#,
        );
    let mut book = xlsx_to_workbook(&replace(source, path, &raw)).unwrap();
    book.recalculate();
    let after = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    let s = &after.sheets[0];
    assert_eq!(s.cells.len(), 25);
    assert_eq!(
        s.get_cell(3, 5).unwrap().formula.as_deref(),
        Some("=D4+$A$2")
    );
    assert!(matches!(
        s.get_cell(1048575, 16383).unwrap().value,
        CellValue::Number(27.)
    ));
    for malformed in [
        raw.replace(r#"si="7"/>"#, r#"si="9"/>"#),
        raw.replace("F3:F4", "F3:F3"),
    ] {
        assert!(xlsx_to_workbook(&replace(source, path, &malformed)).is_err());
    }
}

#[test]
#[ignore = "requires filter fixtures generated by verify_filters.py"]
fn calc_filter_probes_match_after_refresh_edit_roundtrip_and_clear() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};

    #[derive(serde::Deserialize)]
    struct Case {
        file: String,
        sheet: String,
        start: u32,
        end: u32,
        edits: Vec<std::collections::BTreeMap<String, u32>>,
        rows: Vec<Vec<u32>>,
        cleared: Vec<u32>,
    }

    let folder = std::path::PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap())
        .join("filter-fixtures");
    let cases: Vec<Case> =
        serde_json::from_slice(&std::fs::read(folder.join("rows.json")).unwrap()).unwrap();
    assert_eq!(cases.len(), 27);
    for case in cases {
        let name = format!("{} / {}", case.file, case.sheet);
        let mut book = xlsx_to_workbook(&std::fs::read(folder.join(&case.file)).unwrap()).unwrap();
        let index = book
            .sheets
            .iter()
            .position(|s| s.name == case.sheet)
            .unwrap();
        let check = |book: &Workbook, expected: &[u32], filtered| {
            let sheet = &book.sheets[index];
            assert_eq!(sheet.name, case.sheet, "{name}");
            assert_eq!(sheet.auto_filter.is_some(), filtered, "{name}");
            let mask = sheet.filter_mask(book.metadata.date1904);
            let visible: Vec<_> = (case.start..=case.end)
                .filter(|r| !mask.hidden(r - 1) && !sheet.hidden_rows.contains(&(r - 1)))
                .collect();
            assert_eq!(visible, expected, "{name}");
        };
        assert_eq!(case.rows.len(), case.edits.len() + 1);
        for (i, expected) in case.rows.iter().enumerate() {
            if i > 0 {
                let sheet = &mut book.sheets[index];
                let edit = &case.edits[i - 1];
                if let Some(fill) = edit.get("fill") {
                    let cell = sheet.cells.get_mut(&CellRef::new(3, 1)).unwrap();
                    cell.format.bg_color = Some(format!("#{fill:06X}"));
                    cell.format.text_color = Some(format!("#{:06X}", edit["font"]));
                    cell.text_runs.clear();
                } else {
                    for (address, value) in edit {
                        let pos = CellRef::from_a1(address).unwrap();
                        sheet.set_cell(pos.row, pos.col, CellValue::Number(f64::from(*value)));
                    }
                }
            }
            check(&book, expected, true);
            book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
            check(&book, expected, true);
        }
        book.sheets[index].auto_filter = None;
        check(&book, &case.cleared, false);
        let cleared = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
        check(&cleared, &case.cleared, false);
    }
}

#[test]
#[ignore = "requires scope fixtures generated by verify_calc_print.py"]
fn calc_scope_probes_preserve_the_workbook_and_local_chart_series() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let folder = std::path::PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap())
        .join("scope-fixtures");
    let mut count = 0;
    for name in [
        "baseline",
        "unshadowed",
        "offset",
        "index",
        "union_values",
        "union_distinct",
    ] {
        for order in ["middle", "last", "chart-second"] {
            if order == "chart-second" && name != "baseline" {
                continue;
            }
            let file = format!("{name}-{order}.xlsx");
            let mut book = xlsx_to_workbook(&std::fs::read(folder.join(&file)).unwrap()).unwrap();
            let check = |book: &Workbook, edited: bool| {
                let chart_sheet = book.sheets.iter().find(|s| s.name == "Report").unwrap();
                let data = book
                    .chart_data(chart_sheet, &chart_sheet.charts[0], 100)
                    .unwrap()
                    .data;
                let global = [10., if edited { 37. } else { 20. }, 5.];
                assert_eq!(data.datasets.len(), 3, "{file}");
                assert_eq!(data.datasets[0].values, global, "{file}");
                assert_eq!(
                    data.datasets[1].values,
                    [1., if edited { -4.5 } else { 2. }, 3.],
                    "{file}"
                );
                assert_eq!(data.datasets[2].values, global, "{file}");
                assert_eq!(
                    data.labels,
                    ["East", if edited { "Other" } else { "West" }, "South"],
                    "{file}"
                );
            };
            check(&book, false);
            let data = book
                .sheets
                .iter_mut()
                .find(|s| s.name == "Q1's Data")
                .unwrap();
            data.set_cell(2, 1, CellValue::Number(37.));
            data.set_cell(2, 2, CellValue::Number(-4.5));
            book.sheets
                .iter_mut()
                .find(|s| s.name == "Places")
                .unwrap()
                .set_cell(2, 0, CellValue::Text("Other".into()));
            check(&book, true);
            let bytes = workbook_to_xlsx(&book).unwrap();
            let xml = part(&bytes, "xl/charts/chart1.xml");
            for formula in [
                "[0]!Amounts",
                "[0]!ScopeProbe",
                if matches!(name, "unshadowed" | "union_distinct") {
                    "&apos;Q1&apos;&apos;s Data&apos;!LocalAmounts"
                } else {
                    "&apos;Q1&apos;&apos;s Data&apos;!Amounts"
                },
            ] {
                assert!(
                    xml.contains(&format!("<c:f>{formula}</c:f>")),
                    "{file}: {formula}"
                );
            }
            check(&xlsx_to_workbook(&bytes).unwrap(), true);
            count += 1;
        }
    }
    assert_eq!(count, 13);
}

#[test]
#[ignore = "requires Calc note resaves from check-writer-revisions-lo.py"]
fn calc_resaved_notes_reimport() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let folder = std::path::PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    let calc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(folder.join("calc-evidence.json")).unwrap()).unwrap();
    let notes = |book: &Workbook| {
        let mut entries = std::collections::BTreeMap::new();
        for sheet in &book.sheets {
            for (address, cell) in &sheet.cells {
                if let Some(note) = &cell.comment {
                    entries.insert((sheet.name.clone(), address.to_a1()), note.clone());
                }
            }
        }
        entries
    };
    for stage in [
        "sparse-structure",
        "notes-edited",
        "threads",
        "threads-edited",
        "threads-direct",
    ] {
        let read = |suffix: &str| {
            xlsx_to_workbook(&std::fs::read(folder.join(format!("{stage}{suffix}.xlsx"))).unwrap())
                .unwrap()
        };
        let mut book = read("-lo");
        let expected = notes(&book);
        assert_eq!(expected.len(), 4);
        if stage.starts_with("threads") {
            // The independent XML check records Calc's losses. Syntra must
            // retain every remaining message and not invent any from the preview.
            let source = read("");
            let original = notes(&source);
            for (key, note) in &expected {
                let CellComment::Thread { messages: before } = original[key].as_ref() else {
                    assert_eq!(note, &original[key]);
                    continue;
                };
                let messages = match note.as_ref() {
                    CellComment::Thread { messages } => messages,
                    CellComment::Note(preview) => {
                        // Only this measured reader reduced both threads to previews.
                        assert_eq!(calc["version"], "26.2.7.3", "lost thread at {key:?}");
                        assert_eq!(preview.author, format!("tc={:X}", before[0].id.braced()));
                        let text = if stage == "threads" {
                            "Legacy preview".to_owned()
                        } else {
                            before
                                .iter()
                                .map(|m| m.text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n\n")
                        };
                        assert_eq!(preview.text, text);
                        continue;
                    }
                };
                assert!(
                    messages.len() == before.len()
                        || (before.len() == 3 && messages.len() == 2 && stage != "threads-direct")
                );
                for (msg, old) in messages.iter().zip(before) {
                    let mut old = old.clone();
                    if old.done == Some(false) && msg.done.is_none() {
                        old.done = None;
                    }
                    if msg.mentions.is_empty() {
                        old.mentions.clear();
                    }
                    assert_eq!(msg, &old);
                }
            }
        } else {
            assert_eq!(expected, notes(&read("")));
        }
        book.sheets[0].set_cell(6, 6, CellValue::Number(17.));
        let restored = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
        assert_eq!(notes(&restored), expected);
        assert!(matches!(
            restored.sheets[0].get_cell(6, 6).unwrap().value,
            CellValue::Number(17.)
        ));
    }
}

#[test]
#[ignore = "requires Calc array resaves from check-writer-revisions-lo.py"]
fn calc_resaved_arrays_reimport() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let folder = std::path::PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    for stage in ["arrays", "arrays-saved", "arrays-edited"] {
        let mut book =
            xlsx_to_workbook(&std::fs::read(folder.join(format!("{stage}-lo.xlsx"))).unwrap())
                .unwrap();
        for (x, total) in [(5., 182.), (2., 152.)] {
            book.sheets[0].set_cell(1, 0, CellValue::Number(x));
            book.recalculate();
            book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
            let sheet = &book.sheets[0];
            assert_eq!(
                sheet.get_cell(3, 3).unwrap().array,
                Some(ArrayFormula::Member { row: 2, col: 1 })
            );
            assert!(
                matches!(sheet.get_cell(2,5).unwrap().value,CellValue::Number(v) if v==total),
                "{stage} {:?}",
                sheet.get_cell(2, 5)
            );
            assert!(
                matches!(sheet.get_cell(1,5).unwrap().value,CellValue::Number(v) if v==total-70.-2.*(x-2.))
            );
            assert!(
                matches!(&sheet.get_cell(2,7).unwrap().value,CellValue::Error(e) if e=="#DIV/0!")
            );
        }
    }
}

#[test]
fn pptx_pages_keep_identity_inheritance_and_coverage_across_copy_and_reorder() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    for (bytes, size) in [
        (
            include_bytes!("fixtures/pages-standard.pptx").as_slice(),
            (960., 720.),
        ),
        (
            include_bytes!("fixtures/pages-portrait.pptx").as_slice(),
            (720., 960.),
        ),
    ] {
        let mut deck = pptx_to_presentation(bytes).unwrap();
        assert_eq!(deck.pptx_slide_ids().unwrap(), [913, 280]);
        assert_eq!(
            deck.sections
                .iter()
                .map(|s| (s.name.as_str(), s.slide_count))
                .collect::<Vec<_>>(),
            [("Main", 1), ("Q&A", 0), ("Details", 1)]
        );
        let mut expected = deck.sections.clone();
        expected[0].slide_count = 0;
        expected[2].slide_count = 3;
        assert_eq!(deck.slides.len(), 2);
        let check = |d: &Presentation, a: usize, b: usize| {
            assert_eq!((d.metadata.slide_width, d.metadata.slide_height), size);
            assert!(matches!(d.slides[a].layout, SlideLayout::TitleOnly));
            assert!(matches!(d.slides[b].layout, SlideLayout::TitleAndContent));
            for (si, label, background, x, left, size, bold, color) in [
                (a, "Alpha", "#FCFAF2", 70., 10., 36., true, "#336699"),
                (b, "Beta", "#E0EFFA", 110., 20., 24., false, "#A02050"),
            ] {
                let slide = &d.slides[si];
                assert_eq!(slide.notes, format!("{label} notes\nSecond line"));
                assert!(
                    matches!(slide.effective_background(&d.masters),Background::Solid(v) if *v==background.into()),
                    "{:?}",
                    slide.background
                );
                let SlideElement::TextBox(tb) = &slide.elements[0] else {
                    panic!("title")
                };
                assert_eq!(tb.role, Some(TextBoxRole::Title));
                assert_eq!(tb.placeholder.as_ref().unwrap().index, 0);
                assert_eq!(tb.x, x);
                let layout = tb.text_layout.as_ref().unwrap();
                assert_eq!(
                    (
                        layout.inset_left,
                        layout.inset_top,
                        layout.vertical_alignment.as_str()
                    ),
                    (left, 8., "center")
                );
                let run = &tb.content[0];
                assert_eq!(run.text, label);
                assert_eq!(
                    (
                        run.font_size,
                        run.bold,
                        run.font_family.as_deref(),
                        run.color.as_deref()
                    ),
                    (Some(size), bold, Some("Georgia"), Some(color))
                );
                assert_eq!(run.paragraph.as_ref().unwrap().alignment, "center");
            }
            let SlideElement::TextBox(body) = &d.slides[b].elements[1] else {
                panic!("body")
            };
            assert_eq!(body.role, Some(TextBoxRole::Body));
            assert_eq!(body.placeholder.as_ref().unwrap().index, 7);
            assert_eq!(
                (body.x, body.y, body.width, body.height),
                (80., 220., 520., 200.)
            );
            let run = &body.content[0];
            assert_eq!(run.text, "Detail");
            assert_eq!(
                (run.bold, run.italic, run.font_size),
                (true, true, Some(17.))
            );
            assert_eq!(run.paragraph.as_ref().unwrap().alignment, "right");
        };
        check(&deck, 0, 1);
        deck.duplicate_slide(1).unwrap();
        let ids = deck.pptx_slide_ids().unwrap();
        assert!(!ids[..2].contains(&ids[2]));
        deck.reorder_slide(0, 2);
        let portrait = size.0 == 720.;
        if portrait {
            deck.slides[1]
                .switch_layout(&deck.masters, &deck.theme, 2147483665)
                .unwrap();
        }
        let edited = presentation_to_pptx(&deck).unwrap();
        let after = pptx_to_presentation(&edited).unwrap();
        assert_eq!(after.masters.len(), if portrait { 2 } else { 1 });
        assert_eq!(
            after
                .slides
                .iter()
                .map(|s| s.layout_id.unwrap())
                .collect::<Vec<_>>(),
            [
                2147483650,
                if portrait { 2147483665 } else { 2147483650 },
                2147483649
            ]
        );
        assert_eq!(after.pptx_slide_ids().unwrap(), [280, ids[2], 913]);
        assert_eq!(after.sections, expected);
        check(&after, 2, 0);
        check(&after, 2, 1);
        deck.slides[1].pptx_id = Some(280);
        assert!(presentation_to_pptx(&deck).is_err());
    }
}

#[test]
fn image_backgrounds_keep_physical_period_and_reject_invalid_placement() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let source = include_bytes!("fixtures/tiles.pptx");
    let mut deck = pptx_to_presentation(source).unwrap();
    let Background::Image(fill) = &deck.slides[5].background else {
        panic!()
    };
    let ImagePlacement::Tile(tile) = fill.placement else {
        panic!()
    };
    assert_eq!(tile.pixels, [1024, 768]);
    assert_eq!(tile.scale, [46875, 46875]);
    let json = serde_json::to_value(&deck).unwrap();
    let expected = [[80., 60.], [480., 360.]];
    for (slide, period) in json["slides"].as_array().unwrap()[4..].iter().zip(expected) {
        let svg =
            slide_fill_svg(&slide["background"], 960., 720., 0, |_| Ok("shared".into())).unwrap();
        let cell = svg
            .split_once("<pattern ")
            .unwrap()
            .1
            .split_once('>')
            .unwrap()
            .0;
        for (key, expected) in ["width", "height"].into_iter().zip(period) {
            let actual = cell
                .split_once(&format!("{key}=\""))
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0
                .parse::<f64>()
                .unwrap();
            assert!(
                (actual - expected).abs() < 1e-9,
                "{key}: {actual} vs {expected}"
            );
        }
        assert_eq!(svg.matches("href=\"shared\"").count(), 1);
    }
    let copy = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    for (a, b) in deck.slides.iter().zip(&copy.slides) {
        assert_eq!(
            a.effective_background(&deck.masters),
            b.effective_background(&copy.masters)
        );
    }
    let rel = "ppt/slideLayouts/slideLayout2.xml";
    let xml = part(source, rel);
    for (before, after) in [
        ("algn=\"ctr\"", "algn=\"invalid\""),
        ("sx=\"200000\"", "sx=\"0\""),
        ("l=\"25000\"", "l=\"100%\""),
        ("flip=\"xy\"", "flip=\"unknown\""),
        ("ty=\"-95250\"", "ty=\"-inf\""),
    ] {
        assert!(xml.contains(before));
        assert!(
            pptx_to_presentation(&replace(source, rel, &xml.replace(before, after))).is_err(),
            "{after}"
        );
    }
    let path = "ppt/slides/slide4.xml";
    let xml = part(source, path);
    for anchor in ["tl", "t", "tr", "l", "ctr", "r", "bl", "b", "br"] {
        let owner = format!("algn=\"{anchor}\"");
        let changed = replace(source, path, &xml.replace("algn=\"br\"", &owner));
        let roundtrip = presentation_to_pptx(&pptx_to_presentation(&changed).unwrap()).unwrap();
        assert!(part(&roundtrip, path).contains(&owner));
    }
    let Background::Image(fill) = &mut deck.masters[0].background else {
        panic!()
    };
    fill.source.r = 75000;
    assert!(presentation_to_pptx(&deck).is_err());
    assert!(
        slide_fill_svg(
            &serde_json::to_value(&deck.masters[0].background).unwrap(),
            960.,
            720.,
            0,
            |_| unreachable!()
        )
        .is_err()
    );
}

#[test]
fn pattern_backgrounds_preserve_inheritance_and_reject_invalid_paint() {
    use syntra_doc_engine::slides::*;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/patterns.pptx");
    let mut deck = pptx_to_presentation(bytes).unwrap();
    assert!(
        deck.metadata
            .import_warnings
            .join(" ")
            .contains("pattern spacing")
    );
    assert!(deck.slides[0].background.inherited() && deck.slides[1].background.inherited());
    let saved = presentation_to_pptx(&deck).unwrap();
    let reopened = pptx_to_presentation(&saved).unwrap();
    assert_eq!(reopened.slides.len(), 58);
    let mut presets = std::collections::BTreeSet::new();
    for (i, slide) in reopened.slides.iter().enumerate() {
        let bg = slide.effective_background(&reopened.masters);
        assert_eq!(bg, deck.slides[i].effective_background(&deck.masters));
        let Background::Pattern(fill) = bg else {
            panic!("missing pattern on slide {}", i + 1)
        };
        if i < 54 {
            assert!(presets.insert(fill.preset.as_deref().unwrap()));
            assert!(fill.foreground.is_some() && fill.background.is_some());
        } else {
            assert_eq!(fill.preset.is_none(), matches!(i, 54 | 57));
            assert_eq!(fill.foreground.is_none(), matches!(i, 55 | 57));
            assert_eq!(fill.background.is_none(), matches!(i, 56 | 57));
        }
    }
    assert_eq!(presets.len(), 54);
    let slide = "ppt/slides/slide3.xml";
    let xml = part(bytes, slide);
    for bad in [
        xml.replace("dnDiag", "undefinedPattern"),
        xml.replace("a:srgbClr", "a:invalid"),
        xml.replace("<a:fgClr>", "<a:fgClr/><a:fgClr>"),
        xml.replace("a:fgClr", "a:missing"),
    ] {
        let bad = pptx_to_presentation(&replace(bytes, slide, &bad)).unwrap();
        assert_eq!(bad.slides[2].background, Background::None);
        assert!(
            bad.metadata
                .import_warnings
                .join(" ")
                .contains("pattern omitted")
        );
    }
    let Background::Pattern(fill) = &mut deck.slides[2].background else {
        panic!()
    };
    fill.preset = Some("invalid".into());
    assert!(presentation_to_pptx(&deck).is_err());
    let mut raw = serde_json::to_value(&deck.slides[2].background).unwrap();
    assert!(slide_fill_svg(&raw, 960., 720., 0, |_| unreachable!()).is_err());
    raw["Pattern"]["preset"] = "cross".into();
    raw["Pattern"]["foreground"] = "url(#x)".into();
    assert!(slide_fill_svg(&raw, 960., 720., 0, |_| unreachable!()).is_err());
}

#[test]
fn gradient_backgrounds_reject_bad_input_without_losing_hard_stops() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let source = include_bytes!("fixtures/gradients.pptx");
    let master = "ppt/slideMasters/slideMaster1.xml";
    let original = part(source, master);
    let percent = replace(
        source,
        master,
        &original.replace("pos=\"30000\"", "pos=\"30%\""),
    );
    let mut deck = pptx_to_presentation(&percent).unwrap();
    let Background::Gradient(fill) = &deck.masters[0].background else {
        panic!()
    };
    assert_eq!(
        fill.stops.iter().map(|s| s.position).collect::<Vec<_>>(),
        [0, 30000, 30000, 100000]
    );
    assert_eq!(fill.stops[3].color, "rgba(255,255,0,0.60000)".into());
    let saved = presentation_to_pptx(&deck).unwrap();
    let copy = pptx_to_presentation(&saved).unwrap();
    for (a, b) in deck.slides.iter().zip(&copy.slides) {
        assert_eq!(
            a.effective_background(&deck.masters),
            b.effective_background(&copy.masters)
        );
    }
    for invalid in ["-1", "100001", "NaN", "oops"] {
        let bad = original.replacen("pos=\"30000\"", &format!("pos=\"{invalid}\""), 1);
        assert!(pptx_to_presentation(&replace(source, master, &bad)).is_err());
    }
    let Background::Gradient(fill) = &mut deck.slides[5].background else {
        panic!()
    };
    fill.tile.as_mut().unwrap().r = 100000;
    assert!(presentation_to_pptx(&deck).is_err());
    let Background::Gradient(fill) = &mut deck.masters[0].layouts[1].background else {
        panic!()
    };
    fill.stops[0].color = r#"url("bad")"#.into();
    let value = serde_json::to_value(&deck.masters[0].layouts[1].background).unwrap();
    assert!(slide_fill_svg(&value, 960., 720., 0, |_| unreachable!()).is_err());
    deck.slides[5].background = Background::Inherit;
    assert!(presentation_to_pptx(&deck).is_err());
}

#[test]
fn pptx_backgrounds_retain_owner_and_explicit_equal_fills() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut d = pptx_to_presentation(include_bytes!("fixtures/pages-portrait.pptx")).unwrap();
    let first = Background::Solid("#FCFAF2".into());
    let second = Background::Solid("#E0EFFA".into());
    assert!(d.slides.iter().all(|s| s.background.inherited()));
    assert_eq!(d.masters[0].background, first);
    assert_eq!(d.masters[0].layouts[1].background, second);
    d.duplicate_slide(0).unwrap();
    d.slides[1].background = first.clone();
    let out = presentation_to_pptx(&d).unwrap();
    assert!(!part(&out, "ppt/slides/slide1.xml").contains("<p:bg>"));
    assert!(part(&out, "ppt/slides/slide2.xml").contains("<p:bg>"));
    let mut d = pptx_to_presentation(&out).unwrap();
    d.masters[0].background = Background::linear("#227744", "#DDEEFF", 45);
    let out = presentation_to_pptx(&d).unwrap();
    let mut d = pptx_to_presentation(&out).unwrap();
    assert_eq!(
        d.slides[0].effective_background(&d.masters),
        &Background::linear("#227744", "#DDEEFF", 45)
    );
    assert_eq!(d.slides[1].effective_background(&d.masters), &first);
    assert_eq!(d.slides[2].effective_background(&d.masters), &second);
    d.slides[0]
        .switch_layout(&d.masters, &d.theme, 2147483665)
        .unwrap();
    d.slides[1]
        .switch_layout(&d.masters, &d.theme, 2147483665)
        .unwrap();
    assert_eq!(d.slides[0].effective_background(&d.masters), &second);
    assert_eq!(d.slides[1].effective_background(&d.masters), &first);
    d.slides[0].background = Background::None;
    let after = pptx_to_presentation(&presentation_to_pptx(&d).unwrap()).unwrap();
    assert_eq!(
        after.slides[0].effective_background(&after.masters),
        &Background::None
    );
}

#[test]
fn pptx_template_drawings_follow_layout_visibility_and_copy() {
    use syntra_doc_engine::slides::SlideColors;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    fn colors(deck: &syntra_doc_engine::Presentation) -> Vec<Vec<String>> {
        let value = serde_json::to_value(deck).unwrap();
        value["slides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                SlideColors::new(&value, s)
                    .elements(&value, s, false)
                    .map(|(d, colors)| {
                        let d = colors.element(d);
                        d["fill_color"]
                            .as_str()
                            .or_else(|| d["type"].as_str())
                            .unwrap()
                            .to_owned()
                    })
                    .collect()
            })
            .collect()
    }
    let mut d = pptx_to_presentation(include_bytes!("fixtures/pages-portrait.pptx")).unwrap();
    assert_eq!(
        colors(&d),
        [vec!["#127DA8"], vec!["#127DA8", "#CD653B", "Group"]]
    );
    d.duplicate_slide(1).unwrap();
    d.slides[2]
        .switch_layout(&d.masters, &d.theme, 2147483665)
        .unwrap();
    assert_eq!(colors(&d)[2], ["#884F9D"]);
    d.slides[2]
        .switch_layout(&d.masters, &d.theme, 2147483666)
        .unwrap();
    d.slides[0].hide_master_shapes = true;
    assert!(colors(&d)[0].is_empty());
    assert!(colors(&d)[2].is_empty());
    let out = presentation_to_pptx(&d).unwrap();
    assert!(part(&out, "ppt/slides/slide1.xml").contains(r#"showMasterSp="0""#));
    let mut reopened = pptx_to_presentation(&out).unwrap();
    assert_eq!(colors(&d), colors(&reopened));
    assert_eq!(
        reopened
            .slides
            .iter()
            .map(|p| p.elements.len())
            .collect::<Vec<_>>(),
        [1, 2, 2]
    );
    reopened.slides[0].hide_master_shapes = false;
    reopened.masters[1].layouts[1].hide_master_shapes = false;
    assert_eq!(colors(&reopened)[0], ["#127DA8"]);
    assert_eq!(colors(&reopened)[2], ["#884F9D"]);
}

#[test]
fn pptx_nested_layout_preserves_independent_coordinate_spaces_after_edit() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut d = pptx_to_presentation(include_bytes!("fixtures/pages-portrait.pptx")).unwrap();
    let layout = &mut d.masters[0].layouts[1];
    let SlideElement::Group(outer) = &mut layout.decorations[1] else {
        panic!()
    };
    let frame = outer.transform.unwrap();
    assert!(frame.flip.horizontal);
    assert_eq!((frame.child.x, frame.child.y), (10., 20.));
    assert_eq!((frame.frame.width, frame.frame.height), (240., 160.));
    let SlideElement::Group(inner) = &mut outer.elements[0] else {
        panic!()
    };
    assert_eq!(inner.transform.unwrap().rotation, 90.);
    inner.transform.as_mut().unwrap().frame.x += 5.;
    let child = inner.transform.unwrap();
    let SlideElement::Shape(leaf) = &mut inner.elements[0] else {
        panic!()
    };
    leaf.x += 20.;
    let copy = pptx_to_presentation(&presentation_to_pptx(&d).unwrap()).unwrap();
    let SlideElement::Group(outer) = &copy.masters[0].layouts[1].decorations[1] else {
        panic!()
    };
    assert_eq!(outer.transform, Some(frame));
    let SlideElement::Group(inner) = &outer.elements[0] else {
        panic!()
    };
    assert_eq!(inner.transform, Some(child));
    let map =
        |[a, b, c, d, e, f]: [f64; 6], (x, y): (f64, f64)| (a * x + c * y + e, b * x + d * y + f);
    for (shape, expected) in inner.elements.iter().zip([(420., 790.), (480., 810.)]) {
        let SlideElement::Shape(s) = shape else {
            panic!()
        };
        let pos = map(
            frame.matrix(),
            map(child.matrix(), (s.x.into(), s.y.into())),
        );
        assert!(
            (pos.0 - expected.0).abs() < 0.001 && (pos.1 - expected.1).abs() < 0.001,
            "{pos:?}"
        );
    }
    assert_eq!(inner.elements.len(), 2);
}

#[test]
fn pptx_template_objects_share_media_and_keep_local_chart_relationships() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let rich = pptx_to_presentation(include_bytes!("fixtures/external-rich.pptx")).unwrap();
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/pages-standard.pptx")).unwrap();
    let objects: Vec<_> = rich.slides[0]
        .elements
        .iter()
        .filter(|e| matches!(e, SlideElement::Image(_) | SlideElement::Chart(_)))
        .cloned()
        .collect();
    assert_eq!(objects.len(), 2);
    deck.masters[0].decorations = objects.clone();
    deck.masters[0].layouts[0].decorations = objects;
    deck.duplicate_slide(0).unwrap();
    let out = presentation_to_pptx(&deck).unwrap();
    for path in [
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
    ] {
        let rels = part(&out, path);
        assert!(rels.contains("../media/image1.png") && rels.contains("../charts/chart"));
    }
    for n in 1..=3 {
        let links = part(&out, &format!("ppt/slides/_rels/slide{n}.xml.rels"));
        assert!(!links.contains("/image") && !links.contains("/chart"));
    }
    let reopened = pptx_to_presentation(&out).unwrap();
    for tree in [
        &reopened.masters[0].decorations,
        &reopened.masters[0].layouts[0].decorations,
    ] {
        assert!(
            tree.iter().any(
                |e| matches!(e,SlideElement::Image(im) if im.url.starts_with("data:image/png"))
            )
        );
        assert!(tree.iter().any(|e| matches!(e, SlideElement::Chart(_))));
    }
}

#[test]
fn pptx_template_background_media_is_shared_without_repeating_in_slide_json() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let rich = pptx_to_presentation(include_bytes!("fixtures/external-rich.pptx")).unwrap();
    let SlideElement::Image(image) = &rich.slides[0].elements[2] else {
        panic!()
    };
    let mut d = pptx_to_presentation(include_bytes!("fixtures/pages-standard.pptx")).unwrap();
    let bg = Background::image(image.url.clone());
    d.masters[0].background = bg.clone();
    d.masters[0].layouts[1].background = bg.clone();
    for _ in 0..8 {
        d.duplicate_slide(0).unwrap();
    }
    let out = presentation_to_pptx(&d).unwrap();
    let archive = ZipArchive::new(Cursor::new(&out)).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(Result::unwrap)
            .filter(|n| n.starts_with("ppt/media/"))
            .count(),
        1
    );
    for path in [
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "ppt/slideLayouts/_rels/slideLayout2.xml.rels",
    ] {
        assert!(part(&out, path).contains("../media/image1.png"));
    }
    assert!(!part(&out, "ppt/slides/_rels/slide1.xml.rels").contains("/image"));
    let after = pptx_to_presentation(&out).unwrap();
    let json = serde_json::to_value(&after).unwrap();
    for (i, page) in after.slides.iter().enumerate() {
        assert!(page.background.inherited());
        assert_eq!(page.effective_background(&after.masters), &bg);
        assert!(json["slides"][i].get("background").is_none());
        assert_eq!(
            slide_background(&json, &json["slides"][i])["Image"]["url"],
            image.url
        );
    }
}

#[test]
fn pptx_paragraph_direction_inherits_without_overwriting_an_explicit_ltr() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let original = include_bytes!("fixtures/pages-portrait.pptx");
    let master = "ppt/slideMasters/slideMaster1.xml";
    let beta = "ppt/slides/slide1.xml";
    let style = part(original, master).replacen("<a:lvl1pPr ", r#"<a:lvl1pPr rtl="true" "#, 1);
    let page = part(original, beta).replacen("<a:p>", r#"<a:p><a:pPr rtl="false"/>"#, 1);
    let bytes = replace(&replace(original, master, &style), beta, &page);
    let mut deck = pptx_to_presentation(&bytes).unwrap();
    let id = deck.masters[0].id;
    let mut title = deck.masters[0].text_styles["title"][&1].clone();
    let check = |d: &Presentation, expected: [bool; 2]| {
        for (page, rtl) in expected.into_iter().enumerate() {
            let SlideElement::TextBox(tb) = &d.slides[page].elements[0] else {
                panic!()
            };
            let p = tb.content[0].paragraph.as_ref().unwrap();
            assert_eq!(p.rtl, rtl, "page {page}");
            assert_eq!(p.alignment, "center");
        }
    };
    assert_eq!(title.rtl, Some(true));
    check(&deck, [true, false]);
    title.rtl = None;
    deck.set_master_text_style(id, "title", 1, title.clone())
        .unwrap();
    check(&deck, [false, false]);
    let exported = presentation_to_pptx(&deck).unwrap();
    assert!(!part(&exported, "ppt/slides/slide1.xml").contains(" rtl="));
    assert!(part(&exported, "ppt/slides/slide2.xml").contains(r#" rtl="0""#));
    let mut reopened = pptx_to_presentation(&exported).unwrap();
    title.rtl = Some(true);
    reopened
        .set_master_text_style(id, "title", 1, title)
        .unwrap();
    check(&reopened, [true, false]);
    let SlideElement::TextBox(tb) = &mut reopened.slides[0].elements[0] else {
        panic!()
    };
    tb.content[0].paragraph.as_mut().unwrap().rtl = false;
    let edited = presentation_to_pptx(&reopened).unwrap();
    assert!(part(&edited, "ppt/slides/slide1.xml").contains(r#" rtl="0""#));
    check(&pptx_to_presentation(&edited).unwrap(), [false, false]);
}

#[test]
fn pptx_text_inheritance_rebases_on_switch_preserving_equal_explicit_properties() {
    use syntra_doc_engine::slides::{Presentation, SlideTextRun, TextStyle};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/pages-portrait.pptx");
    let path = "ppt/slides/slide1.xml";
    let xml = part(bytes, path).replace("A02050", "336699");
    let mut deck = pptx_to_presentation(&replace(bytes, path, &xml)).unwrap();
    fn run(d: &Presentation, page: usize, element: usize) -> &SlideTextRun {
        let SlideElement::TextBox(tb) = &d.slides[page].elements[element] else {
            panic!()
        };
        &tb.content[0]
    }
    let id = deck.masters[0].id;
    assert_eq!(run(&deck, 0, 0).color, run(&deck, 1, 0).color);
    assert_eq!(
        deck.masters[0].text_styles["title"][&1]
            .color
            .as_ref()
            .map(|c| c.base()),
        Some("accent1")
    );
    let mut title = deck.masters[0].text_styles["title"][&1].clone();
    title.font_size = Some(42.);
    title.color = Some("#1E7145".into());
    deck.set_master_text_style(id, "title", 1, title).unwrap();
    let mut body = deck.masters[0].text_styles["body"][&2].clone();
    body.font_size = Some(21.);
    deck.set_master_text_style(id, "body", 2, body).unwrap();
    assert_eq!(run(&deck, 0, 0).font_size, Some(36.));
    assert_eq!(run(&deck, 0, 0).color.as_deref(), Some("#1E7145"));
    assert_eq!(run(&deck, 1, 0).font_size, Some(24.));
    assert_eq!(run(&deck, 1, 0).color.as_deref(), Some("#336699"));
    assert!(!run(&deck, 1, 0).bold);
    assert_eq!(run(&deck, 1, 1).font_size, Some(21.));
    let bytes = presentation_to_pptx(&deck).unwrap();
    let first = part(&bytes, "ppt/slides/slide1.xml");
    assert!(!first.contains("1E7145") && !first.contains("sz=") && !first.contains("Georgia"));
    let second = part(&bytes, "ppt/slides/slide2.xml");
    assert!(second.contains(r#"b="0""#) && second.contains(r#"lvl="1""#));
    let mut d = pptx_to_presentation(&bytes).unwrap();
    assert_eq!(run(&d, 1, 1).font_size, Some(21.));
    assert!(!run(&d, 1, 0).bold);
    let SlideElement::TextBox(tb) = &mut d.slides[1].elements[1] else {
        panic!()
    };
    tb.content[0].italic = false;
    d.slides[1]
        .switch_layout(&d.masters, &d.theme, 2147483665)
        .unwrap();
    assert_eq!(run(&d, 1, 1).font_size, Some(17.));
    assert!(!run(&d, 1, 1).italic);
    d.slides[1]
        .switch_layout(&d.masters, &d.theme, 2147483650)
        .unwrap();
    let d = pptx_to_presentation(&presentation_to_pptx(&d).unwrap()).unwrap();
    assert!(!run(&d, 1, 1).italic);
    assert_eq!(run(&d, 1, 1).font_size, Some(21.));
    let mut d = d;
    d.set_master_text_style(id, "body", 2, TextStyle::default())
        .unwrap();
    assert_eq!(run(&d, 1, 1).font_size, None);
    assert!(run(&d, 1, 1).bold);
    assert!(
        d.set_master_text_style(id, "title", 10, TextStyle::default())
            .is_err()
    );
}

#[test]
fn pptx_free_text_preserves_level_ownership_inside_groups_and_empty_paragraphs() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/render-audit.pptx");
    let path = "ppt/slides/slide1.xml";
    let mut page = part(bytes, path);
    let first = page.find("<p:txBody>").unwrap();
    let end = page.find("</p:txBody>").unwrap();
    page.replace_range(
        first..end,
        r#"<p:txBody xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
        <a:bodyPr/><a:lstStyle>
        <a:defPPr><a:defRPr b="1"><a:latin typeface="+mj-lt"/></a:defRPr></a:defPPr>
        <a:lvl9pPr algn="r"><a:defRPr sz="3200"/></a:lvl9pPr></a:lstStyle>
        <a:p><a:pPr lvl="3"/></a:p>
        <a:p><a:pPr lvl="8"><a:defRPr i="1"/></a:pPr>
        <a:r><a:rPr b="0"/><a:t>A</a:t></a:r>
        <a:r><a:rPr sz="3200"/><a:t>B</a:t></a:r></a:p>
        <a:p><a:pPr lvl="5"/></a:p>"#,
    );
    let mut deck = pptx_to_presentation(&replace(bytes, path, &page)).unwrap();
    let slide = &mut deck.slides[0];
    let ids = slide.elements[..2]
        .iter()
        .map(SlideElement::id)
        .collect::<Vec<_>>();
    slide
        .group_elements(
            &ids,
            (
                deck.metadata.slide_width.into(),
                deck.metadata.slide_height.into(),
            ),
        )
        .unwrap();
    let master = deck.masters[0].id;
    deck.set_master_text_style(
        master,
        "other",
        9,
        TextStyle {
            color: Some("#009966".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut theme = deck.theme.clone();
    theme.heading_font = "Cambria".into();
    deck.set_theme(theme);
    fn first_box(deck: &mut Presentation) -> &mut TextBox {
        let group = deck.slides[0]
            .elements
            .iter_mut()
            .find_map(|e| match e {
                SlideElement::Group(g) => Some(g),
                _ => None,
            })
            .unwrap();
        let SlideElement::TextBox(tb) = &mut group.elements[0] else {
            panic!()
        };
        tb
    }
    let tb = first_box(&mut deck);
    assert!(tb.placeholder.is_none());
    let run = tb.content.iter_mut().find(|r| r.text == "A").unwrap();
    assert!(!run.bold && run.italic);
    assert_eq!(run.color.as_deref(), Some("#009966"));
    assert_eq!(run.font_family.as_deref(), Some("Cambria"));
    run.underline = true;
    for _ in 0..2 {
        let exported = presentation_to_pptx(&deck).unwrap();
        deck = pptx_to_presentation(&exported).unwrap();
        let tb = first_box(&mut deck);
        assert_eq!(tb.text_levels[&9].font_size, Some(32.));
        let runs = tb
            .content
            .iter()
            .filter(|r| !r.paragraph_break)
            .collect::<Vec<_>>();
        assert_eq!(
            runs.iter()
                .map(|r| r.source.as_ref().unwrap().level)
                .collect::<Vec<_>>(),
            [3, 8, 8, 5]
        );
        let source = runs[1].source.as_ref().unwrap();
        assert_eq!(source.paragraph.as_ref().unwrap().italic, Some(true));
        let direct = source.direct.as_ref().unwrap();
        assert_eq!(
            (direct.bold, direct.underline, direct.font_size),
            (Some(false), Some(true), None)
        );
        assert_eq!(
            runs[2]
                .source
                .as_ref()
                .unwrap()
                .direct
                .as_ref()
                .unwrap()
                .font_size,
            Some(32.)
        );
        assert_eq!(runs[1].paragraph.as_ref().unwrap().alignment, "right");
        assert_eq!(runs[1].color.as_deref(), Some("#009966"));
    }
}

#[test]
fn pptx_ninth_level_clear_restores_defaults_and_invalid_changes_are_atomic() {
    use syntra_doc_engine::slides::TextStyle;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/pages-standard.pptx");
    let path = "ppt/slides/slide1.xml";
    let page = part(bytes, path).replace(r#"lvl="1""#, r#"lvl="8""#);
    let mut deck = pptx_to_presentation(&replace(bytes, path, &page)).unwrap();
    let id = deck.masters[0].id;
    let style = |bold, points| TextStyle {
        bold: Some(bold),
        font_size: Some(points),
        ..Default::default()
    };
    deck.set_master_text_style(id, "body", 0, style(true, 16.))
        .unwrap();
    deck.set_master_text_style(id, "body", 9, style(false, 22.))
        .unwrap();
    let before = serde_json::to_value(&deck).unwrap();
    for (kind, level, points) in [("body", 10, 24.), ("invalid", 1, 24.), ("body", 9, 0.)] {
        assert!(
            deck.set_master_text_style(id, kind, level, style(true, points))
                .is_err()
        );
        assert_eq!(serde_json::to_value(&deck).unwrap(), before);
    }
    for (bold, size) in [(false, 22.), (true, 16.)] {
        let bytes = presentation_to_pptx(&deck).unwrap();
        assert_eq!(
            part(&bytes, "ppt/slideMasters/slideMaster1.xml").contains("<a:lvl9pPr"),
            !bold
        );
        deck = pptx_to_presentation(&bytes).unwrap();
        let SlideElement::TextBox(tb) = &deck.slides[1].elements[1] else {
            panic!()
        };
        let run = &tb.content[0];
        assert_eq!(run.source.as_ref().unwrap().level, 8);
        assert_eq!((run.bold, run.font_size), (bold, Some(size)));
        deck.set_master_text_style(id, "body", 9, TextStyle::default())
            .unwrap();
    }
}

#[test]
fn pptx_static_image_formats_keep_physical_tiles_and_printable_media() {
    use syntra_doc_engine::slides::{Background, ImagePlacement};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/formats.pptx")).unwrap();
    assert!(
        deck.metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("SVG rendered as a bitmap"))
    );
    deck.slides[0].notes = "Format notes".into();
    let saved = presentation_to_pptx(&deck).unwrap();
    let reopened = pptx_to_presentation(&saved).unwrap();
    assert_eq!(reopened.slides.len(), 6);
    for (i, (width, height)) in [
        (160, 120),
        (80, 120),
        (160, 120),
        (160, 120),
        (96, 72),
        (256, 192),
    ]
    .into_iter()
    .enumerate()
    {
        let bg = &reopened.slides[i].background;
        assert_eq!(bg, &deck.slides[i].background);
        let Background::Image(fill) = bg else {
            panic!("Missing image on slide {}", i + 1)
        };
        assert!(fill.url.starts_with(if i == 0 {
            "data:image/gif;base64,"
        } else {
            "data:image/png;base64,"
        }));
        assert_eq!(fill.dpi, 96, "normalized file density");
        let ImagePlacement::Tile(tile) = &fill.placement else {
            panic!("tile")
        };
        for (axis, expected) in [width, height].into_iter().enumerate() {
            assert_eq!(
                u64::from(tile.pixels[axis]) * u64::from(tile.scale[axis]) * 96,
                expected * u64::from(fill.dpi) * 100000
            );
        }
    }
}

#[test]
fn pptx_theme_transforms_follow_edits_and_preserve_explicit_colors() {
    use syntra_doc_engine::{chart_render::oriented_chart_svg, slides::*};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/schemes.pptx")).unwrap();
    let check = |deck: &Presentation, expected: [&str; 7], cell: &str, palette: [&str; 3]| {
        let elements = &deck.slides[0].elements;
        for (element, want) in elements.iter().zip(expected) {
            let SlideElement::Shape(shape) = element else {
                panic!("Missing swatch")
            };
            assert_eq!(
                shape
                    .fill_color
                    .as_ref()
                    .unwrap()
                    .project(&deck.theme, ColorMap::default()),
                want
            );
        }
        let SlideElement::Table(table) = &elements[7] else {
            panic!("Missing table")
        };
        assert_eq!(table.cells[0].content[0].color.as_deref(), Some(cell));
        assert_eq!(table.cells[1].background_color, Some("#4F81BD".into()));
        let value = serde_json::to_value(deck).unwrap();
        let slide = &value["slides"][0];
        let colors = SlideColors::new(&value, slide);
        let svg = oriented_chart_svg(
            &slide["elements"][8],
            0.,
            0.,
            800.,
            325.,
            Flip::default(),
            Some(colors.page()),
        );
        for color in palette {
            assert!(svg.contains(color), "{color} absent from {svg}");
        }
    };
    check(
        &deck,
        [
            "#95B3D7",
            "#5A89C1",
            "rgba(192,80,77,0.50000)",
            "#BBCF9A",
            "#7B9445",
            "#4F81BD",
            "#4F81BD",
        ],
        "#6D548B",
        ["#81302E", "#3897B0", "#8CA950"],
    );
    let mut theme = deck.theme.clone();
    theme.accent_colors = [
        "#38BDF8", "#A78BFA", "#34D399", "#FBBF24", "#FB7185", "#22D3EE",
    ]
    .map(String::from);
    deck.set_theme(theme);
    let midnight = |deck: &Presentation| {
        check(
            deck,
            [
                "#88D7FB",
                "#39BDF8",
                "rgba(167,139,250,0.50000)",
                "#8FDFBA",
                "#27A879",
                "#38BDF8",
                "#4F81BD",
            ],
            "#F0AE04",
            ["#450AF2", "#FA3C57", "#2EBF8A"],
        )
    };
    midnight(&deck);
    let snapshot: Presentation =
        serde_json::from_value(serde_json::to_value(deck).unwrap()).unwrap();
    let mut after = pptx_to_presentation(&presentation_to_pptx(&snapshot).unwrap()).unwrap();
    midnight(&after);
    let SlideElement::Table(table) = &mut after.slides[0].elements[7] else {
        panic!()
    };
    table.cells[0].content[0].color = Some("#123456".into());
    after.set_theme(PresentationTheme::default());
    let after = pptx_to_presentation(&presentation_to_pptx(&after).unwrap()).unwrap();
    let SlideElement::Table(table) = &after.slides[0].elements[7] else {
        panic!()
    };
    assert_eq!(table.cells[0].content[0].color.as_deref(), Some("#123456"));
    assert_eq!(table.cells[1].content[0].color.as_deref(), Some("#2563EB"));
}

#[test]
fn pptx_color_roles_survive_reset_layout_switch_and_theme_edits() {
    use syntra_doc_engine::slides::*;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    fn text(slide: &Slide) -> &TextBox {
        let SlideElement::TextBox(tb) = &slide.elements[3] else {
            panic!("Expected sample text")
        };
        tb
    }
    let source = include_bytes!("fixtures/maps.pptx");
    let mut deck = pptx_to_presentation(source).unwrap();
    assert_eq!(deck.slides[0].color_map, ColorOverride::Inherit);
    assert_eq!(deck.slides[2].color_map, ColorOverride::Master);
    assert_eq!(
        deck.slides[4].color_map,
        ColorOverride::Override(ColorMap::default())
    );
    let check = |d: &Presentation, expected: [&str; 6]| {
        for (s, want) in d.slides.iter().zip(expected) {
            assert_eq!(text(s).content[0].color.as_deref(), Some(want));
            assert_eq!(text(s).background_color, Some("#20B060".into()));
            assert_eq!(
                s.effective_background(&d.masters),
                &Background::Solid("bg1".into())
            );
        }
    };
    check(
        &deck,
        [
            "#405060", "#20B060", "#405060", "#2040D0", "#102030", "#AA4488",
        ],
    );
    let second = deck.masters[0].layouts[1].id;
    deck.slides[0]
        .switch_layout(&deck.masters, &deck.theme, second)
        .unwrap();
    let mut theme = deck.theme.clone();
    theme.primary_color = "#482577".into();
    theme.accent_colors[1] = "#00BBFF".into();
    theme.hyperlink = "#FEFE00".into();
    deck.set_theme(theme);
    let expected = [
        "#00BBFF", "#00BBFF", "#482577", "#2040D0", "#102030", "#FEFE00",
    ];
    check(&deck, expected);
    let snapshot = serde_json::to_value(deck).unwrap();
    let deck: Presentation = serde_json::from_value(snapshot).unwrap();
    let after = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    check(&after, expected);
}

#[test]
fn pptx_color_map_rejects_partial_unknown_and_ambiguous_overrides() {
    use syntra_export::pptx::pptx_to_presentation;
    let source = include_bytes!("fixtures/maps.pptx");
    let path = "ppt/slides/slide3.xml";
    let xml = part(source, path);
    for bad in [
        r#"<a:overrideClrMapping bg1="dk1"/>"#,
        "<a:masterClrMapping/><a:masterClrMapping/>",
        "",
    ] {
        let changed = xml.replace("<a:masterClrMapping/>", bad);
        assert_ne!(xml, changed);
        assert!(pptx_to_presentation(&replace(source, path, &changed)).is_err());
    }
    let deck = pptx_to_presentation(source).unwrap();
    let mut snapshot = serde_json::to_value(deck).unwrap();
    snapshot["masters"][0]["color_map"]["bg1"] = "tx1".into();
    assert!(serde_json::from_value::<syntra_doc_engine::Presentation>(snapshot).is_err());
}

#[test]
fn pptx_color_map_projects_scheme_gradient_stops_without_mutating_shared_styles() {
    use syntra_doc_engine::slides::*;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/maps.pptx");
    let path = "ppt/slideMasters/slideMaster1.xml";
    let xml=part(bytes,path).replacen(r#"<a:solidFill><a:schemeClr val="bg1"/></a:solidFill>"#, r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:schemeClr val="accent1"/></a:gs><a:gs pos="100000"><a:schemeClr val="hlink"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill>"#,1);
    let deck = pptx_to_presentation(&replace(bytes, path, &xml)).unwrap();
    let after = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    let snapshot = serde_json::to_value(after).unwrap();
    for (i, expected) in [
        (0, "#20B060"),
        (1, "#2040D0"),
        (2, "#20B060"),
        (3, "#D02040"),
    ] {
        let slide = &snapshot["slides"][i];
        let colors = SlideColors::new(&snapshot, slide);
        let raw = slide_background(&snapshot, slide);
        let bg = colors.background(raw);
        assert_eq!(bg["Gradient"]["stops"][0]["color"], expected);
        assert_eq!(raw["Gradient"]["stops"][0]["color"], "accent1");
        assert!(slide_fill_svg(&bg, 960., 720., i, |_| unreachable!()).is_ok());
        assert!(slide_fill_svg(raw, 960., 720., i, |_| unreachable!()).is_err());
    }
}

#[test]
fn pptx_master_slot_box_paragraph_and_run_layer_independently() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/pages-standard.pptx");
    let path = "ppt/slideMasters/slideMaster1.xml";
    let master = part(bytes, path).replacen(
        "<a:lstStyle></a:lstStyle>",
        r#"<a:lstStyle><a:lvl1pPr><a:defRPr i="1"/></a:lvl1pPr></a:lstStyle>"#,
        1,
    );
    let bytes = replace(bytes, path, &master);
    let path = "ppt/slides/slide2.xml";
    let page = part(&bytes, path)
        .replace(
            "<a:lstStyle></a:lstStyle>",
            r#"<a:lstStyle><a:defPPr><a:defRPr u="sng"/></a:defPPr></a:lstStyle>"#,
        )
        .replace(
            "<a:p><a:r>",
            r#"<a:p><a:pPr algn="l"><a:defRPr sz="3200"/></a:pPr><a:r>"#,
        )
        .replace("<a:rPr />", r#"<a:rPr b="0"/>"#);
    let mut deck = pptx_to_presentation(&replace(&bytes, path, &page)).unwrap();
    let mut theme = deck.theme.clone();
    theme.heading_font = "Cambria".into();
    theme.accent_colors[0] = "#00AABB".into();
    deck.set_theme(theme);
    // A tagged TextBox buffers JSON keys as strings during snapshot decoding.
    let snapshot = serde_json::to_string(&deck).unwrap();
    deck = serde_json::from_str(&snapshot).unwrap();
    let mut bad = serde_json::to_value(&deck).unwrap();
    bad["slides"][0]["elements"][0]["text_levels"]["00"] = serde_json::json!({});
    assert!(serde_json::from_value::<syntra_doc_engine::Presentation>(bad).is_err());
    for _ in 0..2 {
        let SlideElement::TextBox(tb) = &deck.slides[0].elements[0] else {
            panic!()
        };
        let r = &tb.content[0];
        assert!(r.italic && r.underline && !r.bold);
        assert_eq!(r.font_size, Some(32.));
        assert_eq!(r.font_family.as_deref(), Some("Cambria"));
        assert_eq!(r.color.as_deref(), Some("#00AABB"));
        assert_eq!(r.paragraph.as_ref().unwrap().alignment, "left");
        let bytes = presentation_to_pptx(&deck).unwrap();
        assert!(part(&bytes, "ppt/slides/slide1.xml").contains(r#"<a:defRPr sz="3200""#));
        deck = pptx_to_presentation(&bytes).unwrap();
    }
}

#[test]
fn pptx_master_edits_propagate_only_through_inherited_slots() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut d = pptx_to_presentation(include_bytes!("fixtures/pages-portrait.pptx")).unwrap();
    let x = |d: &Presentation, page: usize| {
        let SlideElement::TextBox(tb) = &d.slides[page].elements[0] else {
            panic!()
        };
        (tb.x, tb.inherits_geometry)
    };
    let mut title = d.masters[0].slots[0].geometry.unwrap();
    assert_eq!(x(&d, 0), (70., true));
    assert_eq!(x(&d, 1), (110., false));
    d.duplicate_slide(0).unwrap();
    d.slides[1]
        .switch_layout(&d.masters, &d.theme, 2147483665)
        .unwrap();
    assert_eq!(x(&d, 1), (125., true));
    title.x = 110.;
    d.set_master_geometry(2147483648, "title", title).unwrap();
    assert_eq!(x(&d, 0), (110., true));
    assert_eq!(x(&d, 1), (125., true));
    assert_eq!(x(&d, 2), (110., false));
    let mut d = pptx_to_presentation(&presentation_to_pptx(&d).unwrap()).unwrap();
    title.x = 100.;
    d.set_master_geometry(2147483648, "title", title).unwrap();
    assert_eq!(x(&d, 0), (100., true));
    assert_eq!(x(&d, 2), (110., false));
    let SlideElement::TextBox(tb) = &mut d.slides[0].elements[0] else {
        panic!()
    };
    tb.x = 321.;
    d.slides[0]
        .switch_layout(&d.masters, &d.theme, 2147483665)
        .unwrap();
    assert_eq!(x(&d, 0), (321., false));
    // Move to a layout with its own bounds. Only the copy still following
    // the other layout should follow the next move of their shared master.
    d.masters[1].layouts[1].slots[0].geometry = Some(title);
    d.duplicate_slide(1).unwrap();
    d.slides[1]
        .switch_layout(&d.masters, &d.theme, 2147483666)
        .unwrap();
    assert_eq!(x(&d, 1), (100., true));
    title.x = 222.;
    d.set_master_geometry(2147483664, "title", title).unwrap();
    let mut d = pptx_to_presentation(&presentation_to_pptx(&d).unwrap()).unwrap();
    assert_eq!(x(&d, 0), (321., false));
    assert_eq!(x(&d, 1), (100., true));
    assert_eq!(x(&d, 2), (222., true));
    d.slides[1].layout_id = Some(2147483999);
    assert!(presentation_to_pptx(&d).is_err());
}

#[test]
fn pptx_master_ownership_rejects_ambiguous_and_dangling_links() {
    use syntra_export::pptx::pptx_to_presentation;
    let bytes = include_bytes!("fixtures/pages-portrait.pptx");
    for (path, old, new) in [
        ("ppt/presentation.xml", "2147483664", "2147483648"),
        ("ppt/slideMasters/alt.xml", "2147483666", "2147483649"),
        ("ppt/slideMasters/alt.xml", "2147483666", "1"),
        ("ppt/slideMasters/alt.xml", "r:id=\"L2\"", "r:id=\"L1\""),
        ("ppt/slideMasters/alt.xml", "r:id=\"L2\"", "r:id=\"none\""),
        (
            "ppt/slideLayouts/_rels/alt2.xml.rels",
            "alt.xml",
            "slideMaster1.xml",
        ),
        ("ppt/slideLayouts/alt2.xml", "idx=\"7\"", "idx=\"0\""),
    ] {
        let xml = part(bytes, path);
        assert!(xml.contains(old));
        assert!(
            pptx_to_presentation(&replace(bytes, path, &xml.replace(old, new))).is_err(),
            "{path} {old}"
        );
    }
}

#[test]
fn pptx_sections_reject_stale_members_and_preserve_empty_spans() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let bytes = include_bytes!("fixtures/pages-standard.pptx");
    let path = "ppt/presentation.xml";
    let xml = part(bytes, path);
    let read = |x: &str| pptx_to_presentation(&replace(bytes, path, x));
    let original = read(&xml).unwrap();
    assert_eq!(
        read(&xml.replace("p14", "another")).unwrap().sections,
        original.sections
    );
    let main = r#"<p14:sldId id="913"/>"#;
    for (from, to) in [
        (main, ""),
        (main, r#"<p14:sldId id="280"/>"#),
        (main, r#"<p14:sldId id="913"/><p14:sldId id="913"/>"#),
        (main, r#"<p14:sldId xmlns:p14="urn:wrong" id="913"/>"#),
        ("<p14:sldIdLst/>", ""),
        (
            "5917E92E-DA28-44D0-B8C0-955D11094FBE",
            "2D997534-BA17-4056-9338-9F399BE79A87",
        ),
        ("5917E92E-DA28-44D0-B8C0-955D11094FBE", "invalid"),
    ] {
        let err = read(&xml.replace(from, to)).unwrap_err();
        assert_eq!(err.part, path);
        assert_eq!(err.location, "sectionLst");
        assert!(err.to_string().contains("section["), "{err}");
    }
    let mut deck = original;
    deck.sections[1].name = "Notes <Q&A> \"一\"\t'\n".to_owned();
    deck.remove_slide(1);
    deck.duplicate_slide(0).unwrap();
    deck.add_slide(SlideLayout::Blank);
    deck.reorder_slide(2, 0);
    assert_eq!(
        deck.sections
            .iter()
            .map(|s| s.slide_count)
            .collect::<Vec<_>>(),
        [3, 0, 0]
    );
    let output = presentation_to_pptx(&deck).unwrap();
    assert_eq!(
        pptx_to_presentation(&output).unwrap().sections,
        deck.sections
    );
    deck.sections[0].slide_count = usize::MAX;
    assert!(presentation_to_pptx(&deck).is_err());
    deck.sections[0].slide_count = 2;
    assert!(presentation_to_pptx(&deck).is_err());
    deck.sections[0].slide_count = 3;
    deck.sections[1].id = deck.sections[0].id;
    assert!(presentation_to_pptx(&deck).is_err());
}

#[test]
fn pptx_pages_reject_ambiguous_ids_and_follow_a_renamed_part() {
    use syntra_export::pptx::pptx_to_presentation;
    let bytes = include_bytes!("fixtures/pages-standard.pptx");
    let path = "ppt/presentation.xml";
    let xml = part(bytes, path);
    let ambiguous = xml.replace("</p:sldIdLst>", "</p:sldIdLst><p:sldIdLst/>");
    assert!(pptx_to_presentation(&replace(bytes, path, &ambiguous)).is_err());
    for bad in ["255", "2147483648", "913", "bad"] {
        let changed = xml.replacen("280", bad, 1);
        assert!(pptx_to_presentation(&replace(bytes, path, &changed)).is_err());
    }
    let path = "ppt/_rels/presentation.xml.rels";
    let xml = part(bytes, path);
    for bad in ["slides/slide2.xml", "slideLayouts/slideLayout1.xml"] {
        let changed = xml.replace("slides/slide1.xml", bad);
        assert!(pptx_to_presentation(&replace(bytes, path, &changed)).is_err());
    }

    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut part = archive.by_index(i).unwrap();
        let name = part.name().unwrap().replace("slide1.xml", "main.xml");
        output
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        let mut xml = String::new();
        part.read_to_string(&mut xml).unwrap();
        output
            .write_all(
                xml.replace("slides/slide1.xml", "slides/main.xml")
                    .as_bytes(),
            )
            .unwrap();
    }
    let deck = pptx_to_presentation(&output.finish().unwrap().into_inner()).unwrap();
    assert_eq!(deck.slides[1].notes, "Beta notes\nSecond line");
}

#[test]
fn pptx_group_copy_keeps_local_animation_media_and_nested_coordinates() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/external-rich.pptx")).unwrap();
    let slide = &mut deck.slides[0];
    let ids = slide.elements[1..5]
        .iter()
        .map(SlideElement::id)
        .collect::<Vec<_>>();
    let parent = slide
        .group_elements(
            &ids,
            (
                deck.metadata.slide_width.into(),
                deck.metadata.slide_height.into(),
            ),
        )
        .unwrap();
    let copy = slide.duplicate_elements(&[parent], 24., -16.).unwrap()[0];
    let mut reopened = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    for slide in [&mut deck.slides[0], &mut reopened.slides[0]] {
        let groups = slide
            .elements
            .iter()
            .filter_map(|e| match e {
                SlideElement::Group(g) => Some(g),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [a, b] = groups[..] else {
            panic!("two groups")
        };
        let (x, y) = (a.resolved_transform(), b.resolved_transform());
        assert_eq!(x.child, y.child);
        assert!((y.frame.x - x.frame.x - 24.).abs() < 0.001);
        assert!((y.frame.y - x.frame.y + 16.).abs() < 0.001);
        for (i, g) in [a, b].iter().enumerate() {
            let [
                SlideElement::Shape(shape),
                SlideElement::Image(pic),
                SlideElement::Group(nested),
                SlideElement::Chart(chart),
            ] = g.elements.as_slice()
            else {
                panic!("lost group content")
            };
            assert_eq!(slide.animations[i].behaviors[0].target_id, shape.id);
            assert!(pic.url.starts_with("data:image/png"));
            assert!(pic.crop.is_some());
            assert_eq!(nested.resolved_transform().child.width, 200.);
            assert_eq!(nested.resolved_transform().frame.width, 400.);
            assert!(!chart.data.datasets.is_empty());
        }
        for (left, right) in a.elements.iter().zip(&b.elements) {
            assert_ne!(left.id(), right.id());
        }
        let (old, target) = (a.id, b.elements[0].id());
        assert!(slide.remove_element(old));
        assert_eq!(slide.animations.len(), 1);
        assert_eq!(slide.animations[0].behaviors[0].target_id, target);
    }
    assert!(deck.slides[0].remove_element(copy));
    assert!(deck.slides[0].animations.is_empty());
}

#[test]
fn pptx_pages_duplicated_animations_resolve_on_their_own_slide() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/external-rich.pptx")).unwrap();
    deck.duplicate_slide(0).unwrap();
    let after = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    for doc in [&deck, &after] {
        assert_ne!(doc.slides[0].id, doc.slides[1].id);
        for slide in &doc.slides {
            let SlideElement::Shape(shape) = &slide.elements[1] else {
                panic!("shape")
            };
            assert_eq!(slide.animations[0].behaviors[0].target_id, shape.id);
        }
    }
}

#[test]
fn filtered_pivots_resolve_field_order_and_follow_column_edits() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/report-pivots.xlsx")).unwrap();
    assert_eq!(book.pivot_tables.len(), 3);
    let source = book.sheets[0].id;
    let summary = book.sheets[1].id;
    assert!(!book.apply_axis_edit(summary, AxisEdit::delete(SheetAxis::Row, 0, 1)));
    assert!(book.apply_axis_edit(source, AxisEdit::insert(SheetAxis::Column, 2, 1)));
    let saved = serde_json::json!(book);
    assert!(!book.apply_axis_edit(source, AxisEdit::delete(SheetAxis::Column, 3, 1)));
    assert_eq!(saved, serde_json::json!(book));
    book.sheets[0].set_cell(2, 1, CellValue::Number(30.));
    for _ in 0..2 {
        for (i, expected) in [44., 3., 22.].into_iter().enumerate() {
            let p = &book.pivot_tables[i];
            assert_eq!((p.filters[0].col, p.filters[1].col), (3, 4));
            assert!(
                matches!(&p.filters[0].selection,PivotSelection::Single(CellValue::Text(s)) if s=="Web")
            );
            book.refresh_pivot(p.id).unwrap();
            assert_eq!(book.pivot_tables[i].output_rows, 2);
            assert!(
                matches!(book.sheets[i+1].get_cell(4,1).unwrap().value,CellValue::Number(n) if n==expected)
            );
        }
        book = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    }
    assert!(
        !part(
            &workbook_to_xlsx(&book).unwrap(),
            "xl/pivotTables/pivotTable1.xml"
        )
        .contains("gridDropZones")
    );
    // Removing all matching rows must not broaden a single selection to All.
    for row in 1..=8 {
        book.sheets[0].set_cell(row, 3, CellValue::Text("Shop".into()));
    }
    let id = book.pivot_tables[0].id;
    book.refresh_pivot(id).unwrap();
    assert_eq!(book.pivot_tables[0].output_rows, 0);
    let mut reopened = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    reopened.sheets[0].set_cell(1, 3, CellValue::Text("Web".into()));
    reopened.refresh_pivot(reopened.pivot_tables[0].id).unwrap();
    assert_eq!(reopened.pivot_tables[0].output_rows, 1);
    assert!(matches!(
        reopened.sheets[1].get_cell(4, 1).unwrap().value,
        CellValue::Number(20.)
    ));
}

#[test]
fn filtered_pivots_do_not_silently_widen_invalid_selections() {
    let bytes = include_bytes!("fixtures/report-pivots.xlsx");
    let path = "xl/pivotTables/pivotTable1.xml";
    for (old, new) in [
        (r#"item="1""#, r#"item="9""#),
        (r#"x="2" h="1""#, r#"x="99" h="1""#),
        (r#"fld="3""#, r#"fld="2""#),
        (r#"fld="3""#, r#"fld="3" item="0""#),
        ("</dataFields>", "</dataFields><filters><filter/></filters>"),
        (r#"<item x="2"/>"#, r#"<item x="2" h="1"/>"#),
    ] {
        let changed = replace(bytes, path, &part(bytes, path).replace(old, new));
        let book = syntra_export::xlsx::xlsx_to_workbook(&changed).unwrap();
        assert_eq!(book.pivot_tables.len(), 2, "{new}");
        assert!(
            book.metadata
                .import_warnings
                .iter()
                .any(|w| w.contains("pivot filter"))
        );
        assert!(matches!(
            book.sheets[1].get_cell(4, 1).unwrap().value,
            CellValue::Number(24.)
        ));
    }
}

#[test]
fn filtered_pivots_keep_type_identity_when_cache_order_changes() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let mut book = xlsx_to_workbook(include_bytes!("fixtures/report-pivots.xlsx")).unwrap();
    book.pivot_tables.truncate(1);
    let keys = [
        CellValue::Number(1.),
        CellValue::Text("1".into()),
        CellValue::Boolean(true),
        CellValue::Text("true".into()),
        CellValue::Empty,
        CellValue::Date("2026-01-04".into()),
        CellValue::Text("2026-01-04".into()),
        CellValue::Boolean(false),
    ];
    for (i, key) in keys.iter().enumerate() {
        let row = i as u32 + 1;
        book.sheets[0].set_cell(row, 0, CellValue::Text("Group".into()));
        book.sheets[0].set_cell(row, 1, CellValue::Number(row as f64));
        book.sheets[0].set_cell(row, 2, key.clone());
    }
    book.pivot_tables[0].filters[1].selection = PivotSelection::All;
    for (i, key) in keys.into_iter().enumerate() {
        book.pivot_tables[0].filters[0].selection = PivotSelection::Single(key);
        let mut restored = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
        restored.refresh_pivot(restored.pivot_tables[0].id).unwrap();
        assert_eq!(restored.pivot_tables[0].output_rows, 1);
        assert!(
            matches!(restored.sheets[1].get_cell(4,1).unwrap().value,CellValue::Number(n) if n==(i+1) as f64),
            "item {i}"
        );
    }
    book.pivot_tables[0].filters[0].selection = PivotSelection::Exclude(vec![
        CellValue::Empty,
        CellValue::Number(1.),
        CellValue::Boolean(false),
    ]);
    let mut restored = xlsx_to_workbook(&workbook_to_xlsx(&book).unwrap()).unwrap();
    restored.refresh_pivot(restored.pivot_tables[0].id).unwrap();
    assert!(matches!(
        restored.sheets[1].get_cell(4, 1).unwrap().value,
        CellValue::Number(22.)
    ));
}

#[test]
fn dynamic_spills_follow_metadata_resize_and_recover_after_reopen() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let src = include_bytes!("fixtures/spill.xlsx");
    let mut book = xlsx_to_workbook(src).unwrap();
    assert!(matches!(
        book.sheets[0].get_cell(2, 3).unwrap().array,
        Some(ArrayFormula::Spill)
    ));
    let path = "xl/metadata.xml";
    let fixed = replace(
        src,
        path,
        &part(src, path).replace(r#"fDynamic="1""#, r#"fDynamic="0""#),
    );
    let mut fixed = xlsx_to_workbook(&fixed).unwrap();
    fixed.sheets[0].set_cell(0, 0, CellValue::Number(3.));
    fixed.recalculate();
    assert!(fixed.sheets[0].get_cell(3, 3).is_none());
    assert!(matches!(
        fixed.sheets[0].get_cell(2, 3).unwrap().array,
        Some(ArrayFormula::Member { row: 1, col: 1 })
    ));
    for (n, blocked, end, sum) in [
        (2, false, "D3", 32.),
        (3, false, "D4", 60.),
        (1, false, "D2", 12.),
        (5, true, "C2", 0.),
        (5, false, "D6", 140.),
    ] {
        book.sheets[0].set_cell(0, 0, CellValue::Number(n as f64));
        if n == 5 && !blocked {
            book.sheets[0].set_cell(5, 3, CellValue::Empty);
        }
        book.recalculate();
        let sheet = &book.sheets[0];
        assert!(matches!(
            sheet.get_cell(2, 7).unwrap().array,
            Some(ArrayFormula::Member { row: 1, col: 0 })
        ));
        if blocked {
            assert!(
                matches!(&sheet.get_cell(0,5).unwrap().value,CellValue::Error(s) if s=="#SPILL!")
            );
            assert!(matches!(&sheet.get_cell(5,3).unwrap().value,CellValue::Text(s) if s=="STOP"));
            assert!(sheet.get_cell(1, 3).is_none_or(|cell| cell.array.is_none()
                && cell.formula.is_none()
                && matches!(cell.value, CellValue::Empty)));
        } else {
            assert!(
                matches!(sheet.get_cell(0,5).unwrap().value,CellValue::Number(s) if s==sum),
                "{n}: {:?}",
                sheet.get_cell(0, 5)
            );
        }
        let bytes = workbook_to_xlsx(&book).unwrap();
        let xml = part(&bytes, "xl/worksheets/sheet1.xml");
        let range = if blocked {
            "C2".into()
        } else {
            format!("C2:{end}")
        };
        assert!(
            xml.contains(&format!(
                r#"<f t="array" ref="{range}">_xlfn.SEQUENCE(A1,2,5,B1)</f>"#
            )),
            "{xml}"
        );
        assert!(xml.contains("SUM(_xlfn.ANCHORARRAY(C2))"));
        assert!(xml.contains("&quot;C2#&quot;"));
        book = xlsx_to_workbook(&bytes).unwrap();
        book = serde_json::from_value(serde_json::json!(book)).unwrap();
        assert!(
            book.sheets[0]
                .get_cell(2, 3)
                .is_none_or(|cell| cell.array.is_none()
                    && cell.formula.is_none()
                    && matches!(cell.value, CellValue::Empty))
        );
    }
}

#[test]
fn dynamic_spills_keep_absolute_and_quoted_operands_on_export() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    assert_eq!(
        excel_formula(r#"="C2# SEQUENCE(A1)""#),
        r#"="C2# SEQUENCE(A1)""#
    );
    let mut book = Workbook::new("Native".into());
    book.sheets[0].set_formula(0, 0, "=SUM('Data 1'!$B$2#)".into());
    book.add_sheet("Data 1".into())
        .set_formula(1, 1, "=sequence(2,2)".into());
    book.recalculate();
    let bytes = workbook_to_xlsx(&book).unwrap();
    assert!(
        part(&bytes, "xl/worksheets/sheet1.xml")
            .contains("SUM(_xlfn.ANCHORARRAY(&apos;Data 1&apos;!$B$2))")
    );
    let mut restored = xlsx_to_workbook(&bytes).unwrap();
    restored.recalculate();
    assert!(matches!(
        restored.sheets[0].get_cell(0, 0).unwrap().value,
        CellValue::Number(10.)
    ));
}

#[test]
fn sparse_cells_resolve_implicit_addresses_and_utf16_escapes_before_styling() {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let xml = r#"<worksheet xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main"><sheetData>
        <row><c t="inlineStr"><is><r><rPr><color rgb="FF112233"/></rPr><t>_xD83D__xDE00_</t></r><r><t>_x005F_x0041_</t></r><rPh sb="0" eb="1"><t>ignored</t></rPh></is></c>
        <c t="b"><v>true</v></c><c r="E1"><v>3</v></c><c><v>7</v></c></row>
        <row r="4"><c t="inlineStr"><is><t xml:space="preserve"> _x000D_中_x005F_x0041_ </t></is></c></row>
        <row hidden="1"><c><v>6</v></c><c><f t="shared" si="1"/><v>12</v></c></row>
        <row><c><v>8</v></c><c><f t="shared" si="1" ref="B5:B6">A6*2</f><v>16</v></c></row>
        </sheetData></worksheet>"#;
    let bytes = replace(
        include_bytes!("fixtures/strict.xlsx"),
        "xl/worksheets/sheet1.xml",
        xml,
    );
    let model = xlsx_to_workbook(&bytes).unwrap();
    let again = xlsx_to_workbook(&workbook_to_xlsx(&model).unwrap()).unwrap();
    for book in [model, again] {
        let s = &book.sheets[0];
        let a = s.get_cell(0, 0).unwrap();
        assert!(matches!(&a.value, CellValue::Text(t) if t == "😀_x0041_"));
        assert_eq!(a.text_runs[0].end, 4);
        assert!(a.valid_text_runs());
        assert!(matches!(
            s.get_cell(0, 1).unwrap().value,
            CellValue::Boolean(true)
        ));
        assert!(s.get_cell(0, 2).is_none());
        assert!(matches!(
            s.get_cell(0, 5).unwrap().value,
            CellValue::Number(7.)
        ));
        assert!(matches!(&s.get_cell(3,0).unwrap().value,CellValue::Text(t) if t==" \r中_x0041_ "));
        assert!(s.hidden_rows.contains(&4));
        assert_eq!(s.get_cell(4, 1).unwrap().formula.as_deref(), Some("=A5*2"));
        assert!(matches!(
            s.get_cell(4, 1).unwrap().value,
            CellValue::Number(12.)
        ));
    }
}

#[test]
fn worksheet_links_and_sparse_addresses_cannot_silently_change_the_selected_cells() {
    use syntra_doc_engine::diagnostic::Category;
    use syntra_export::xlsx::xlsx_to_workbook;
    let src = include_bytes!("fixtures/external-rich.xlsx");
    let path = "xl/_rels/workbook.xml.rels";
    let links = part(src, path);
    for target in [
        "worksheets/sheet1.xml",
        "worksheets/gone.xml",
        "../../forbidden.xml",
    ] {
        let broken = links.replace("worksheets/sheet2.xml", target);
        assert_ne!(links, broken);
        let error = xlsx_to_workbook(&replace(src, path, &broken)).unwrap_err();
        assert!(matches!(
            error.category,
            Category::InvalidRelationship | Category::MissingPart
        ));
    }
    let path = "xl/worksheets/sheet1.xml";
    for row in [
        r#"<c r="A1"/><c r="A1"/>"#,
        r#"<c r="XFD1"/><c/>"#,
        r#"<c r="A2"/>"#,
        r#"<c><v>NaN</v></c>"#,
        r#"<c t="b"><v>maybe</v></c>"#,
        r#"<c><f t="shared" si="2"/></c>"#,
    ] {
        let body = format!("<worksheet><sheetData><row>{row}</row></sheetData></worksheet>");
        assert!(
            xlsx_to_workbook(&replace(src, path, &body)).is_err(),
            "{row}"
        );
    }
}
