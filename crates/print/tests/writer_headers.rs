use syntra_doc_engine::writer::{Table, TableCell, TableRow};
use syntra_print::writer_table_html;

fn cell(col_span: u32, row_span: u32, color: &str) -> TableCell {
    TableCell {
        blocks: vec![],
        col_span,
        row_span,
        background_color: Some(color.into()),
        layout: None,
    }
}

#[test]
fn column_flow_cuts_only_after_intersecting_merges() {
    let row = |cells| TableRow {
        cells,
        ..Default::default()
    };
    let table = Table {
        id: uuid::Uuid::nil(),
        borders: Default::default(),
        sizing: Default::default(),
        column_widths: vec![50., 50.],
        rows: vec![
            row(vec![cell(1, 2, "red"), cell(1, 1, "white")]),
            row(vec![cell(1, 2, "blue")]),
            row(vec![cell(1, 1, "white")]),
            row(vec![cell(2, 1, "yellow")]),
        ],
    };
    table.grid().unwrap();
    let mut html = String::new();
    writer_table_html(&table, &mut html, |_, _| Ok::<_, ()>(())).unwrap();
    let groups: Vec<_> = html
        .split("<tbody>")
        .skip(1)
        .map(|g| g.matches("<tr").count())
        .collect();
    assert_eq!(groups, [3, 1]);
}

#[test]
fn only_crossing_cells_resume_at_their_grid_position_without_content() {
    let row = |repeat_header, cells| TableRow {
        repeat_header,
        cells,
        grid_before: 1,
        ..Default::default()
    };
    let table = Table {
        id: uuid::Uuid::nil(),
        borders: Default::default(),
        sizing: Default::default(),
        column_widths: vec![],
        rows: vec![
            row(true, vec![cell(2, 4, "red"), cell(2, 1, "white")]),
            row(true, vec![cell(1, 1, "white"), cell(1, 2, "blue")]),
            row(false, vec![cell(1, 1, "green")]),
            row(false, vec![cell(2, 1, "yellow")]),
        ],
    };
    assert_eq!(table.repeating_rows(), 2);
    assert_eq!(table.header_span(), (2, 2));
    let mut html = String::new();
    writer_table_html(&table, &mut html, |cell, out| {
        out.push_str(cell.background_color.as_ref().unwrap());
        Ok::<_, ()>(())
    })
    .unwrap();
    let (head, body) = html.split_once("</thead><tbody>").unwrap();
    assert!(head.contains(r#"colspan="2" rowspan="2" style="background:red;">red</td>"#));
    assert!(head.contains(r#"colspan="1" rowspan="1" style="background:blue;">blue</td>"#));
    assert!(body.contains(concat!(
        r#"<td colspan="2" rowspan="2" style="background:red;" aria-hidden="true"></td>"#,
        r#"<td colspan="1" rowspan="1" style="background:green;">green</td>"#,
        r#"<td colspan="1" rowspan="1" style="background:blue;" aria-hidden="true"></td>"#
    )));
    assert_eq!(body.matches("background:").count(), 4);
    assert_eq!(html.matches("border:0;padding:0").count(), 4);
    assert_eq!(table.rows[0].cells[0].row_span, 4);
}

#[test]
fn grid_edges_survive_header_cuts_without_drawing_a_seam() {
    let table: Table = serde_json::from_value(serde_json::json!({
        "id":uuid::Uuid::nil(), "column_widths":[50,50,50],
        "borders":{
            "top":{"style":"double", "eighths_pt":12, "color":"237096"},
            "left":{"style":"single", "color":"FF0000"},
            "insideV":{"style":"dotted"},
            "insideH":{"style":"single"},
            "right":{"style":"none"}
        },
        "rows":[
            {"repeat_header":true,"grid_before":1,"cells":[
                {"col_span":2,"row_span":2,"blocks":[], "layout":{
                    "padding":[null,null,null,null],
                    "borders":{"left":{"style":"nil"}},
                    "continuation_borders":{"1":{
                        "bottom":{"style":"dashed","eighths_pt":7,"color":"8A512C"}
                    }}
                }}
            ]},
            {"grid_before":1,"cells":[]},
            {"grid_before":1,"cells":[
                {"col_span":2,"row_span":1,"blocks":[], "layout":{
                    "padding":[null,null,null,null],
                    "borders":{"right":{"style":"single;display:none", "color":"000;display:none"}}
                }}
            ]}
        ]
    }))
    .unwrap();
    table.grid().unwrap();
    let top = "border-top:4.5pt double #237096;";
    let bottom = "border-bottom:0.875pt dashed #8A512C;";
    let css = syntra_print::writer_table_borders(&table);
    assert_eq!(css[0], format!("{top}{bottom}"));
    assert_eq!(
        css[1],
        "border-top:0.5pt solid #000000;border-right:0.5pt solid #000000;border-left:0.5pt dotted #000000;"
    );
    let mut html = String::new();
    writer_table_html(&table, &mut html, |_, _| Ok::<_, ()>(())).unwrap();
    let (header, body) = html.split_once("</thead>").unwrap();
    assert!(header.contains(top) && !header.contains("border-bottom"));
    let resumed = body.split_once("aria-hidden=\"true\"></td>").unwrap().0;
    assert!(resumed.contains(bottom) && !resumed.contains("border-top"));
    assert!(!body.contains(top));
    assert!(!html.contains("display:none"));
}

#[test]
fn fractional_dashes_use_vectors_only_on_outside_edges() {
    let dash = serde_json::json!({"style":"dashed","eighths_pt":7, "color":"8A512C"});
    let cell = serde_json::json!({"col_span":1,"row_span":1,"blocks":[]});
    let table: Table = serde_json::from_value(serde_json::json!({
        "id":uuid::Uuid::nil(), "column_widths":[45,45],
        "borders":{"top":dash, "bottom":dash, "left":dash, "right":dash, "insideV":dash,
                   "insideH":{"style":"dashed","eighths_pt":6}},
        "rows":[{"cells":[cell,cell]},{"cells":[cell,cell]}]
    }))
    .unwrap();
    let mut html = String::new();
    writer_table_html(&table, &mut html, |_, _| Ok::<_, ()>(())).unwrap();
    assert_eq!(html.matches("stroke-width=\"0.875pt\"").count(), 8);
    assert_eq!(html.matches("0.875pt dashed transparent").count(), 8);
    assert_eq!(html.matches("0.875pt dashed #8A512C").count(), 4);
    assert_eq!(html.matches("0.75pt dashed #000000").count(), 4);
    let styles = syntra_print::writer_table_borders(&table);
    assert_eq!(
        styles.concat().matches("0.875pt dashed #8A512C").count(),
        12
    );
}

#[test]
fn partial_grids_keep_space_for_unspecified_columns() {
    use syntra_doc_engine::writer::table::Width;
    let mut table: Table = serde_json::from_value(serde_json::json!({
        "id":uuid::Uuid::nil(),"rows":[], "column_widths":[120,0,80],
    }))
    .unwrap();
    let (style, cols) = syntra_print::writer_table_geometry(&table);
    assert!(style.starts_with("width:100%;"));
    assert_eq!(cols, ["120px", "auto", "80px"]);
    table.column_widths[1] = 200.;
    let (style, cols) = syntra_print::writer_table_geometry(&table);
    assert!(style.starts_with("width:400px;"));
    assert_eq!(cols, ["30%", "50%", "20%"]);
    table.sizing.width = Some(Width::Percent50(2500));
    let (style, scaled) = syntra_print::writer_table_geometry(&table);
    assert!(style.starts_with("width:50%;"));
    assert_eq!(scaled, cols);
}
