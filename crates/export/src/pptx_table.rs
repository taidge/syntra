use super::*;

/// Bound the dense grid expansion before allocating ZIP/XML output. Typed
/// callers can construct sparse grids much larger than the JSON byte budget.
pub(super) fn validate_tables(pres: &Presentation) -> Result<(), String> {
    const MAX_GRID: usize = 100_000;
    const MAX_XML: usize = 48 * 1024 * 1024;
    struct Budget {
        grid: usize,
        xml: usize,
        nodes: usize,
    }
    fn add(total: &mut usize, value: usize, limit: usize, message: &str) -> Result<(), String> {
        *total = total
            .checked_add(value)
            .filter(|n| *n <= limit)
            .ok_or_else(|| message.to_string())?;
        Ok(())
    }
    fn visit(elements: &[SlideElement], depth: usize, budget: &mut Budget) -> Result<(), String> {
        if depth > 64 {
            return Err("Native table traversal exceeds the nesting budget".into());
        }
        add(
            &mut budget.nodes,
            elements.len(),
            100_000,
            "Native presentation exceeds the element budget",
        )?;
        for element in elements {
            match element {
                SlideElement::TextBox(tb) => tb.validate_text_sources()?,
                SlideElement::Group(group) => {
                    if let Some(transform) = group.transform {
                        transform.validate()?;
                    }
                    visit(&group.elements, depth + 1, budget)?;
                }
                SlideElement::Video(video) => {
                    syntra_doc_engine::slides::check_alpha_steps(&video.alpha_modifiers)?
                }
                SlideElement::Image(image) => {
                    syntra_doc_engine::slides::check_alpha_steps(&image.alpha_modifiers)?
                }
                SlideElement::Table(table) => {
                    let columns = table.column_widths.len();
                    let rows = table.row_heights.len();
                    if columns == 0 || rows == 0 {
                        return Err("Native table requires a nonempty grid".into());
                    }
                    let grid = columns
                        .checked_mul(rows)
                        .ok_or("Native table grid budget exceeded")?;
                    add(
                        &mut budget.grid,
                        grid,
                        MAX_GRID,
                        "Native table grid budget exceeded",
                    )?;
                    // Each expanded cell emits bounded geometry, margins and
                    // border markup. Text/font strings occur at owner cells.
                    add(
                        &mut budget.xml,
                        grid.checked_mul(1024)
                            .ok_or("Native table XML expansion budget exceeded")?,
                        MAX_XML,
                        "Native table XML expansion budget exceeded",
                    )?;
                    if table.cells.len() > syntra_doc_engine::slides::MAX_TABLE_CELLS {
                        return Err("Native table cell budget exceeded".into());
                    }
                    for cell in &table.cells {
                        let l = &cell.text_layout;
                        if [l.inset_left, l.inset_right, l.inset_top, l.inset_bottom]
                            .iter()
                            .any(|n| !n.is_finite() || *n < 0. || *n > 100_000.)
                        {
                            return Err(
                                "Native table cell margins must be finite and nonnegative".into()
                            );
                        }
                        if cell.background_color.as_ref().is_some_and(|s| !s.valid()) {
                            return Err("Invalid table cell fill color".into());
                        }
                        for border in [
                            &cell.borders.top,
                            &cell.borders.right,
                            &cell.borders.bottom,
                            &cell.borders.left,
                        ]
                        .into_iter()
                        .flatten()
                        {
                            if !border.color.valid()
                                || !border.width.is_finite()
                                || border.width < 0.
                                || border.width > 1000.
                            {
                                return Err("Native table cell border is outside the supported color/width budget".into());
                            }
                        }
                        add(
                            &mut budget.xml,
                            512,
                            MAX_XML,
                            "Native table XML expansion budget exceeded",
                        )?;
                        for run in &cell.content {
                            let estimate = run
                                .text
                                .len()
                                .checked_mul(6)
                                .and_then(|n| {
                                    n.checked_add(
                                        run.font_family
                                            .as_ref()
                                            .map_or(0, String::len)
                                            .saturating_mul(24),
                                    )
                                })
                                .and_then(|n| {
                                    n.checked_add(
                                        run.color.as_ref().map_or(0, String::len).saturating_mul(6),
                                    )
                                })
                                .and_then(|n| n.checked_add(512))
                                .ok_or("Native table text XML expansion budget exceeded")?;
                            add(
                                &mut budget.xml,
                                estimate,
                                MAX_XML,
                                "Native table text XML expansion budget exceeded",
                            )?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut budget = Budget {
        grid: 0,
        xml: 0,
        nodes: 0,
    };
    for tree in pres
        .template_trees()
        .chain(pres.slides.iter().map(|s| s.elements.as_slice()))
    {
        visit(tree, 0, &mut budget)?;
    }
    Ok(())
}

pub(super) fn text_body_to_xml(
    runs: &[SlideTextRun],
    layout: Option<&SlideTextLayout>,
    padding: f32,
    tag: &str,
    styles: Option<(Option<&syntra_doc_engine::slides::Placeholder>, &TextLevels)>,
    resources: &SlideResources,
    xml: &mut String,
) {
    let inset =
        |name: fn(&SlideTextLayout) -> f32| emu(layout.map(name).unwrap_or(padding).max(0.));
    let anchor = match layout.map(|l| l.vertical_alignment.as_str()) {
        Some("center") => "ctr",
        Some("bottom") => "b",
        _ => "t",
    };
    use syntra_doc_engine::slides::VerticalOverflow;
    let vertical = match layout.map(|l| l.vertical_overflow).unwrap_or_default() {
        VerticalOverflow::Clip => "clip",
        VerticalOverflow::Ellipsis => "ellipsis",
        VerticalOverflow::Overflow => "overflow",
    };
    let horizontal = if layout.is_some_and(|l| l.clip_horizontal) {
        "clip"
    } else {
        "overflow"
    };
    let wrap = if layout.is_some_and(|l| !l.wrap) {
        "none"
    } else {
        "square"
    };
    xml.push_str(&format!(r#"<{tag}><a:bodyPr wrap="{wrap}" anchor="{anchor}" horzOverflow="{horizontal}" vertOverflow="{vertical}" lIns="{}" rIns="{}" tIns="{}" bIns="{}"/>"#,inset(|l|l.inset_left),inset(|l|l.inset_right),inset(|l|l.inset_top),inset(|l|l.inset_bottom)));
    xml.push_str(&levels_xml(styles.map(|(_, levels)| levels), "a:lstStyle"));
    let mut opened = false;
    let mut index = None;
    for run in runs {
        if run.paragraph_break {
            continue;
        }
        let source = styles.and_then(|(slot, levels)| {
            let cascade = resources.cascade?;
            let cascade = if tag == "a:txBody" {
                cascade.local_only()
            } else {
                cascade
            };
            cascade.source_for(slot, levels, run)
        });
        let current = run.paragraph.as_ref().map(|p| p.index);
        if !opened || (current.is_some() && current != index) {
            if opened {
                xml.push_str("</a:p>");
            }
            xml.push_str("<a:p>");
            opened = true;
            if let Some(source) = source.as_deref() {
                paragraph_xml(
                    xml,
                    "pPr",
                    Some(source.level),
                    source.paragraph.as_deref().unwrap_or(&TextStyle::default()),
                );
            } else if let Some(p) = &run.paragraph {
                paragraph_xml(
                    xml,
                    "pPr",
                    None,
                    &TextStyle {
                        alignment: Some(p.alignment.clone()),
                        rtl: Some(p.rtl),
                        line_height: p.line_height,
                        line_height_points: p.line_height_points,
                        space_before_points: p.space_before_points,
                        space_after_points: p.space_after_points,
                        ..Default::default()
                    },
                );
            }
        }
        index = current;
        for (i, part) in run.text.split('\n').enumerate() {
            if i > 0 {
                xml.push_str("<a:br/>");
            }
            if !part.is_empty() {
                run_to_xml(run, part, source.as_deref(), resources, xml);
            }
        }
    }
    if !opened {
        xml.push_str("<a:p>");
    }
    xml.push_str(&format!("</a:p></{tag}>"));
}

fn table_borders_to_xml(borders: &TableCellBorders, xml: &mut String) {
    for (tag, border) in [
        ("lnL", &borders.left),
        ("lnR", &borders.right),
        ("lnT", &borders.top),
        ("lnB", &borders.bottom),
    ] {
        if let Some(b) = border {
            xml.push_str(&format!(
                "<a:{tag} w=\"{}\">{}<a:prstDash val=\"solid\"/></a:{tag}>",
                emu(b.width.max(0.)),
                solid_fill_xml(&b.color)
            ));
        } else {
            xml.push_str(&format!("<a:{tag}><a:noFill/></a:{tag}>"));
        }
    }
}
/// DrawingML declares the column span on the left edge of each row of
/// the rectangle, and the row span on the top edge of each column.
#[derive(PartialEq)]
pub(super) struct Merge {
    pub(super) rows: usize,
    pub(super) columns: usize,
    pub(super) horizontal: bool,
    pub(super) vertical: bool,
}

impl Merge {
    pub(super) fn at(
        cell: &syntra_doc_engine::slides::SlideTableCell,
        row: usize,
        column: usize,
    ) -> Self {
        Self {
            rows: if row == cell.row { cell.row_span } else { 1 },
            columns: if column == cell.column {
                cell.column_span
            } else {
                1
            },
            horizontal: column > cell.column,
            vertical: row > cell.row,
        }
    }

    fn start_cell(&self, xml: &mut String) {
        use std::fmt::Write;
        xml.push_str("<a:tc");
        if self.columns > 1 {
            write!(xml, r#" gridSpan="{}""#, self.columns).unwrap();
        }
        if self.rows > 1 {
            write!(xml, r#" rowSpan="{}""#, self.rows).unwrap();
        }
        if self.horizontal {
            xml.push_str(r#" hMerge="1""#);
        }
        if self.vertical {
            xml.push_str(r#" vMerge="1""#);
        }
        xml.push('>');
    }
}

pub(super) fn table_to_xml(
    table: &SlideTable,
    sp_id: u32,
    resources: &SlideResources,
    xml: &mut String,
) -> Result<(), String> {
    let owners = table.grid_owners()?;
    xml.push_str(&format!("<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{sp_id}\" name=\"Table {sp_id}\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm rot=\"{}\"><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid>",(table.rotation*60000.) as i64,emu(table.x),emu(table.y),emu(table.width),emu(table.height)));
    for width in &table.column_widths {
        xml.push_str(&format!("<a:gridCol w=\"{}\"/>", emu(*width)));
    }
    xml.push_str("</a:tblGrid>");
    for (row, height) in table.row_heights.iter().enumerate() {
        xml.push_str(&format!("<a:tr h=\"{}\">", emu(*height)));
        for column in 0..table.column_widths.len() {
            if let Some(cell) = owners[row * table.column_widths.len() + column] {
                let merge = Merge::at(cell, row, column);
                merge.start_cell(xml);
                let anchor = !merge.horizontal && !merge.vertical;
                text_body_to_xml(
                    if anchor { &cell.content } else { &[] },
                    Some(&cell.text_layout),
                    0.,
                    "a:txBody",
                    Some((None, &cell.text_levels)),
                    resources,
                    xml,
                );
                let l = &cell.text_layout;
                let anchor = match l.vertical_alignment.as_str() {
                    "center" => "ctr",
                    "bottom" => "b",
                    _ => "t",
                };
                xml.push_str(&format!(
                    "<a:tcPr anchor=\"{anchor}\" marL=\"{}\" marR=\"{}\" marT=\"{}\" marB=\"{}\">",
                    emu(l.inset_left),
                    emu(l.inset_right),
                    emu(l.inset_top),
                    emu(l.inset_bottom)
                ));
                table_borders_to_xml(&cell.borders, xml);
                if let Some(fill) = &cell.background_color {
                    xml.push_str(&solid_fill_xml(fill));
                }
                xml.push_str("</a:tcPr></a:tc>");
            } else {
                xml.push_str(
                    "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc>",
                );
            }
        }
        xml.push_str("</a:tr>");
    }
    xml.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
    Ok(())
}
