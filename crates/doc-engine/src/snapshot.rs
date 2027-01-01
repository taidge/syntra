use std::collections::{BTreeMap, HashSet};
use syntra_core::types::DocumentType;

use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::{
    Block, CellRef, DrawElement, Presentation, SlideElement, Whiteboard, Workbook, WriterDocument,
};

/// Decode a saved document and check invariants relied on by editors.
/// Storage limits belong to the caller. Validation never evaluates formulas.
pub fn validate_snapshot(kind: DocumentType, raw: &str) -> Result<(), String> {
    fn decode<T: DeserializeOwned>(raw: &str) -> Result<T, String> {
        serde_json::from_str(raw).map_err(|error| error.to_string())
    }
    match kind {
        DocumentType::Writer => decode::<WriterDocument>(raw).and_then(|doc| {
            dimensions(doc.page_settings.width_mm, doc.page_settings.height_mm)?;
            blocks(&doc.body, &mut HashSet::new())
        }),
        DocumentType::Calc => decode::<Workbook>(raw).and_then(|book| workbook(&book)),
        DocumentType::Slides => decode::<Presentation>(raw).and_then(|deck| {
            dimensions(deck.metadata.slide_width, deck.metadata.slide_height)?;
            deck.pptx_slide_ids()?;
            for tree in deck.template_trees() {
                elements(tree, &mut HashSet::new())?;
            }
            let mut ids = HashSet::new();
            for slide in &deck.slides {
                unique(&mut ids, slide.id, "slide")?;
                // Duplicate slides retain element IDs and their animation targets.
                let mut targets = HashSet::new();
                elements(&slide.elements, &mut targets)?;
                slide.timing_ids(|id| targets.contains(id))?;
            }
            Ok(())
        }),
        DocumentType::Whiteboard => decode::<Whiteboard>(raw).and_then(|board| {
            dimensions(board.canvas_width, board.canvas_height)?;
            let mut layers = HashSet::new();
            let mut drawings = HashSet::new();
            for layer in &board.layers {
                unique(&mut layers, layer.id, "layer")?;
                for element in &layer.elements {
                    let id = match element {
                        DrawElement::Path(v) => v.id,
                        DrawElement::Rectangle(v) => v.id,
                        DrawElement::Ellipse(v) => v.id,
                        DrawElement::Line(v) => v.id,
                        DrawElement::Text(v) => v.id,
                        DrawElement::Image(v) => v.id,
                    };
                    unique(&mut drawings, id, "drawing")?;
                }
            }
            Ok(())
        }),
    }
    .map_err(|error| format!("Invalid {} document: {error}", kind.as_str()))
}

fn dimensions(width: f32, height: f32) -> Result<(), String> {
    if width.is_finite() && width > 0. && height.is_finite() && height > 0. {
        Ok(())
    } else {
        Err("document dimensions must be positive and finite".into())
    }
}

fn unique(ids: &mut HashSet<Uuid>, id: Uuid, kind: &str) -> Result<(), String> {
    if !ids.insert(id) {
        return Err(format!("duplicate {kind} id {id}"));
    }
    Ok(())
}

fn blocks(body: &[Block], ids: &mut HashSet<Uuid>) -> Result<(), String> {
    use crate::writer::{ListItem, OBJECT, TextRun};
    fn pictures(runs: &[TextRun], ids: &mut HashSet<Uuid>) -> Result<(), String> {
        for r in runs {
            if let Some(p) = &r.picture {
                if r.text != OBJECT {
                    return Err("Invalid picture run".into());
                }
                p.validate()?;
                unique(ids, p.image.id, "picture")?;
            }
        }
        Ok(())
    }
    fn items(list: &[ListItem], ids: &mut HashSet<Uuid>) -> Result<(), String> {
        for item in list {
            pictures(&item.runs, ids)?;
            items(&item.children, ids)?;
        }
        Ok(())
    }
    for block in body {
        let id = match block {
            Block::Paragraph(v) => {
                pictures(&v.runs, ids)?;
                v.id
            }
            Block::Heading(v) => {
                pictures(&v.runs, ids)?;
                v.id
            }
            Block::List(v) => {
                items(&v.items, ids)?;
                v.id
            }
            Block::Image(v) => v.id,
            Block::CodeBlock(v) => v.id,
            Block::PageBreak | Block::ColumnBreak { .. } | Block::HorizontalRule => continue,
            Block::Table(table) => {
                table.grid()?;
                for row in &table.rows {
                    for cell in &row.cells {
                        blocks(&cell.blocks, ids)?;
                    }
                }
                table.id
            }
            Block::Blockquote(quote) => {
                blocks(&quote.blocks, ids)?;
                quote.id
            }
        };
        unique(ids, id, "block")?;
    }
    Ok(())
}

fn elements(items: &[SlideElement], ids: &mut HashSet<Uuid>) -> Result<(), String> {
    for item in items {
        match item {
            SlideElement::Image(v) => crate::slides::check_alpha_steps(&v.alpha_modifiers)?,
            SlideElement::Video(v) => crate::slides::check_alpha_steps(&v.alpha_modifiers)?,
            SlideElement::Table(v) => v.validate_grid()?,
            SlideElement::TextBox(tb) => tb.validate_text_sources()?,
            SlideElement::Group(group) => {
                if let Some(transform) = group.transform {
                    transform.validate()?;
                }
                elements(&group.elements, ids)?;
            }
            _ => {}
        }
        unique(ids, item.id(), "slide element")?;
    }
    Ok(())
}

fn coordinate(cell: &CellRef) -> Result<(), String> {
    if cell.row >= CellRef::WORKSHEET_ROWS || cell.col >= CellRef::WORKSHEET_COLUMNS {
        return Err(format!("cell {} outside worksheet bounds", cell.to_a1()));
    }
    Ok(())
}

// Row sweep. End events precede starts on the next row, so adjacent
// rectangles are permitted. The active column intervals are disjoint.
fn check_merges(ranges: &[crate::calc::MergedRange]) -> Result<(), String> {
    let mut events = Vec::with_capacity(ranges.len() * 2);
    for range in ranges {
        coordinate(&range.start)?;
        coordinate(&range.end)?;
        if range.start.row > range.end.row || range.start.col > range.end.col {
            return Err("reversed merged range".into());
        }
        events.push((range.start.row, true, range.start.col, range.end.col));
        events.push((range.end.row + 1, false, range.start.col, range.end.col));
    }
    events.sort_unstable();
    let mut active = BTreeMap::new();
    for (_, start, left, right) in events {
        if !start {
            active.remove(&left);
            continue;
        }
        if active
            .range(..=right)
            .next_back()
            .is_some_and(|(_, end)| *end >= left)
        {
            return Err("overlapping merged ranges".into());
        }
        active.insert(left, right);
    }
    Ok(())
}

fn workbook(book: &Workbook) -> Result<(), String> {
    book.validate_sheets()?;
    let mut sheets = HashSet::new();
    for sheet in &book.sheets {
        unique(&mut sheets, sheet.id, "sheet")?;
        if sheet.frozen_rows > CellRef::WORKSHEET_ROWS
            || sheet.frozen_cols > CellRef::WORKSHEET_COLUMNS
            || sheet
                .row_heights
                .keys()
                .any(|&r| r >= CellRef::WORKSHEET_ROWS)
            || sheet
                .column_widths
                .keys()
                .any(|&c| c >= CellRef::WORKSHEET_COLUMNS)
        {
            return Err("row or column outside worksheet bounds".into());
        }
        sheet.cells.keys().try_for_each(coordinate)?;
        check_merges(&sheet.merged_cells)?;
        for rule in &sheet.data_validations {
            coordinate(&rule.range_start)?;
            coordinate(&rule.range_end)?;
        }
        for rule in &sheet.conditional_formats {
            coordinate(&rule.range_start)?;
            coordinate(&rule.range_end)?;
        }
    }
    let mut bindings = HashSet::new();
    for range in &book.named_ranges {
        if range.scope_sheet_id.is_some_and(|id| !sheets.contains(&id)) {
            return Err("missing named range scope".into());
        }
        if range.name.trim().is_empty()
            || !bindings.insert((range.scope_sheet_id, range.name.to_lowercase()))
        {
            return Err("invalid or duplicate range name in scope".into());
        }
        if !range.invalid_reference && range.target_sheets().any(|id| !sheets.contains(&id)) {
            return Err("missing named range sheet".into());
        }
        range.validate()?;
    }
    let mut pivots = HashSet::new();
    for pivot in &book.pivot_tables {
        unique(&mut pivots, pivot.id, "pivot table")?;
        if !sheets.contains(&pivot.source_sheet_id) || !sheets.contains(&pivot.target_sheet_id) {
            return Err("missing pivot sheet".into());
        }
        coordinate(&pivot.source_start)?;
        coordinate(&pivot.source_end)?;
        coordinate(&pivot.target)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellValue, slides::ElementGroup, writer::Blockquote};

    fn check(kind: DocumentType, model: &impl serde::Serialize) -> Result<(), String> {
        validate_snapshot(kind, &serde_json::to_string(model).unwrap())
    }

    #[test]
    fn validates_the_requested_model() {
        let writer = WriterDocument::new(String::new());
        check(DocumentType::Writer, &writer).unwrap();
        assert!(check(DocumentType::Slides, &writer).is_err());
        assert!("unknown".parse::<DocumentType>().is_err());
        assert!(validate_snapshot(DocumentType::Calc, "{").is_err());
    }

    #[test]
    fn detects_duplicate_nested_blocks_but_allows_anonymous_breaks() {
        let mut doc = WriterDocument::new(String::new());
        doc.add_paragraph("body");
        doc.body.extend([Block::PageBreak, Block::PageBreak]);
        check(DocumentType::Writer, &doc).unwrap();
        doc.body.push(Block::Blockquote(Blockquote {
            id: Uuid::new_v4(),
            blocks: vec![doc.body[0].clone()],
        }));
        assert!(
            check(DocumentType::Writer, &doc)
                .unwrap_err()
                .contains("duplicate block")
        );
    }

    #[test]
    fn element_ids_are_local_to_a_slide_including_groups() {
        let mut deck = Presentation::new(String::new());
        deck.slides[0].add_text_box(-10., 1., 2., 3., "off slide");
        deck.duplicate_slide(0).unwrap();
        check(DocumentType::Slides, &deck).unwrap();
        let items = &mut deck.slides[0].elements;
        items.push(SlideElement::Group(ElementGroup {
            transform: None,
            id: Uuid::new_v4(),
            elements: vec![items[0].clone()],
        }));
        assert!(
            check(DocumentType::Slides, &deck)
                .unwrap_err()
                .contains("duplicate slide element")
        );
    }

    #[test]
    fn rejects_invalid_canvas_and_duplicate_layers() {
        let mut board = Whiteboard::new(String::new());
        check(DocumentType::Whiteboard, &board).unwrap();
        board.layers.push(board.layers[0].clone());
        assert!(
            check(DocumentType::Whiteboard, &board)
                .unwrap_err()
                .contains("duplicate layer")
        );
        board.layers.pop();
        board.canvas_height = 0.;
        assert!(check(DocumentType::Whiteboard, &board).is_err());
    }

    #[test]
    fn distinguishes_last_cell_from_out_of_bounds_and_duplicate_coordinates() {
        let mut book = Workbook::new(String::new());
        let rows = CellRef::WORKSHEET_ROWS;
        let cols = CellRef::WORKSHEET_COLUMNS;
        book.sheets[0].set_cell(rows - 1, cols - 1, CellValue::Number(1.));
        check(DocumentType::Calc, &book).unwrap();
        let mut json = serde_json::to_value(&book).unwrap();
        let cells = json["sheets"][0]["cells"].as_array_mut().unwrap();
        cells.push(cells[0].clone());
        assert!(
            check(DocumentType::Calc, &json)
                .unwrap_err()
                .contains("duplicate cell")
        );
        for (row, col) in [(rows, 0), (0, cols)] {
            book.sheets[0].cells.clear();
            book.sheets[0].set_cell(row, col, CellValue::Number(1.));
            assert!(
                check(DocumentType::Calc, &book)
                    .unwrap_err()
                    .contains("outside worksheet")
            );
        }
    }

    #[test]
    fn snapshot_checks_nested_targets_and_references() {
        use crate::slides::Animation;
        let mut deck = Presentation::new("targets".into());
        let slide = &mut deck.slides[0];
        let id = slide.add_text_box(1., 1., 20., 20., "target");
        let nested = std::mem::take(&mut slide.elements);
        slide.elements.push(SlideElement::Group(ElementGroup {
            transform: None,
            id: Uuid::new_v4(),
            elements: nested,
        }));
        slide.animations.push(Animation::fade(id, 1));
        check(DocumentType::Slides, &deck).unwrap();
        deck.slides[0].elements.clear();
        assert!(
            check(DocumentType::Slides, &deck)
                .unwrap_err()
                .contains("animation target")
        );

        let mut book = Workbook::new("references".into());
        let point = CellRef::new(0, 0);
        book.named_ranges.push(crate::calc::NamedRange::rectangle(
            "data",
            Uuid::new_v4(),
            point.clone(),
            point.clone(),
        ));
        assert!(
            check(DocumentType::Calc, &book)
                .unwrap_err()
                .contains("named range")
        );
        book.named_ranges[0].invalid_reference = true;
        check(DocumentType::Calc, &book).unwrap();
        book.pivot_tables.push(crate::calc::PivotTable {
            id: Uuid::new_v4(),
            name: "summary".into(),
            source_sheet_id: book.sheets[0].id,
            target_sheet_id: Uuid::new_v4(),
            source_start: point.clone(),
            source_end: CellRef::new(5, 1),
            target: point,
            row_field_col: 0,
            value_field_col: 1,
            aggregation: crate::calc::PivotAggregation::Sum,
            filters: vec![],
            output_rows: 0,
        });
        assert!(
            check(DocumentType::Calc, &book)
                .unwrap_err()
                .contains("pivot sheet")
        );
    }

    #[test]
    fn merge_sweep_accepts_adjacent_but_rejects_shared_cells() {
        let area = |row, col| crate::calc::MergedRange {
            start: CellRef::new(row, col),
            end: CellRef::new(row + 1, col + 1),
        };
        check_merges(&[area(0, 0), area(2, 0), area(0, 2)]).unwrap();
        assert!(check_merges(&[area(1, 1), area(0, 0)]).is_err());
        assert!(check_merges(&[area(0, 0), area(0, 0)]).is_err());
    }
}
