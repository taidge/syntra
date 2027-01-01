use std::io::{Cursor, Read, Write};
use syntra_doc_engine::slides::{Presentation, SlideElement};

const FIXTURE: &[u8] = include_bytes!("fixtures/render-audit.pptx");

fn assert_native_content(model: &Presentation) {
    let table = model.slides[1]
        .elements
        .iter()
        .find_map(|e| {
            if let SlideElement::Table(t) = e {
                Some(t)
            } else {
                None
            }
        })
        .expect("editable native table");
    assert_eq!(table.cells.len(), 10);
    let title = &table.cells[0];
    assert_eq!(title.column_span, 3);
    assert_eq!(title.row_span, 1);
    assert_eq!(title.text_layout.vertical_alignment, "center");
    assert_eq!(
        title.content[0].paragraph.as_ref().unwrap().alignment,
        "center"
    );
    assert_eq!(title.borders.top.as_ref().unwrap().width, 2.);
    assert_eq!(title.borders.top.as_ref().unwrap().color, "#527A9E".into());
    let charts: Vec<_> = model.slides[2]
        .elements
        .iter()
        .filter_map(|e| {
            if let SlideElement::Chart(c) = e {
                Some(c)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(charts.len(), 2);
    let bar = charts[0].data.presentation.as_ref().unwrap();
    assert_eq!(bar.title.as_deref(), Some("收入对比 Revenue"));
    assert!(
        bar.show_legend
            && bar.labels.defaults.show_value == Some(true)
            && bar.value_axis.major_gridlines
    );
    let pie = charts[1].data.presentation.as_ref().unwrap();
    assert!(pie.show_legend && pie.labels.defaults.show_percent == Some(true));
    assert!(
        pie.labels.defaults.position.is_none(),
        "an absent label position must remain automatic"
    );
    let value = serde_json::to_value(charts[0]).unwrap();
    let svg = syntra_doc_engine::chart_render::render_chart_svg(&value, 0., 0., 750., 460.);
    for label in [
        "收入对比 Revenue",
        "计划 Plan",
        "实际 Actual",
        ">70</text>",
        ">80</text>",
    ] {
        assert!(svg.contains(label), "missing chart semantic: {label}");
    }
    let value = serde_json::to_value(charts[1]).unwrap();
    let svg = syntra_doc_engine::chart_render::render_chart_svg(&value, 0., 0., 370., 360.);
    for label in ["50%", "30%", "20%", "研发", "交付", "支持"] {
        assert!(svg.contains(label), "missing pie semantic: {label}");
    }
    let cells = syntra_doc_engine::slides::table_render_cells(table).unwrap();
    assert_eq!(cells[0].width, 1120.);
    assert_eq!(cells[0].height, 95.);
    let body = model.slides[0]
        .elements
        .iter()
        .find_map(|e| {
            if let SlideElement::TextBox(t) = e {
                t.content.iter().find(|r| r.text.starts_with("这是一段"))
            } else {
                None
            }
        })
        .unwrap();
    assert!((body.paragraph.as_ref().unwrap().line_height.unwrap() - 1.35).abs() < 0.0001);
}

#[test]
fn independent_pptx_retains_table_and_chart_semantics() {
    let model = syntra_export::pptx::pptx_to_presentation(FIXTURE).unwrap();
    assert_eq!(model.metadata.pptx_import_revision, 3);
    assert_native_content(&model);
}

#[test]
fn editable_text_roles_survive_pptx_without_the_custom_model() {
    use syntra_doc_engine::slides::TextBoxRole::{Body, Other, Title};

    let mut deck = Presentation::new("Editable placeholders".into());
    let slide = &mut deck.slides[0];
    // Arrange the boxes out of title/body order to rule out positional inference.
    let boxes = [
        (Other, "Footer", 410.),
        (Body, "Actual body", 90.),
        (Title, "Actual title", 20.),
    ];
    for (role, text, y) in boxes {
        slide.add_text_box(20., y, 400., 40., text);
        let Some(SlideElement::TextBox(tb)) = slide.elements.last_mut() else {
            panic!("missing text box");
        };
        tb.role = Some(role);
    }

    let bytes = syntra_export::pptx::presentation_to_pptx(&deck).unwrap();
    let reopened = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    let elements = &reopened.slides[0].elements;
    assert_eq!(elements.len(), boxes.len());
    for (element, (role, text, _)) in elements.iter().zip(boxes) {
        let SlideElement::TextBox(tb) = element else {
            panic!("expected an editable text box");
        };
        assert_eq!(tb.content[0].text, text);
        assert_eq!(tb.role, Some(role), "{text}");
    }
}

#[test]
fn native_pptx_roundtrip_does_not_depend_on_custom_model() {
    let model = syntra_export::pptx::pptx_to_presentation(FIXTURE).unwrap();
    let exported = syntra_export::pptx::presentation_to_pptx(&model).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(exported.as_slice())).unwrap();
    let mut pie_xml = String::new();
    zip.by_name("ppt/charts/chart2.xml")
        .unwrap()
        .read_to_string(&mut pie_xml)
        .unwrap();
    assert_eq!(
        pie_xml.matches("<c:dPt>").count(),
        3,
        "native pie points need explicit fills in standalone packages"
    );
    assert!(
        !pie_xml.contains("<c:dLblPos"),
        "do not invent outEnd for an automatic pie label position"
    );
    let reparsed = syntra_export::pptx::pptx_to_presentation(&exported).unwrap();
    assert_native_content(&reparsed);
}

#[test]
fn gap_width_controls_native_and_svg_bar_geometry() {
    let mut model = syntra_export::pptx::pptx_to_presentation(FIXTURE).unwrap();
    let chart = model.slides[2]
        .elements
        .iter_mut()
        .find_map(|e| {
            if let SlideElement::Chart(c) = e {
                Some(c)
            } else {
                None
            }
        })
        .unwrap();
    fn first_bar_width(chart: &syntra_doc_engine::slides::SlideChart) -> f64 {
        let svg = syntra_doc_engine::chart_render::render_chart_svg(
            &serde_json::to_value(chart).unwrap(),
            0.,
            0.,
            750.,
            460.,
        );
        let first = svg.split("<rect ").nth(1).unwrap();
        first
            .split("width=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
    let default_width = first_bar_width(chart);
    chart.data.presentation.as_mut().unwrap().gap_width = Some(250.);
    let custom_width = first_bar_width(chart);
    assert!((default_width / custom_width - 4.5 / 3.5).abs() < 0.001);
    let exported = syntra_export::pptx::presentation_to_pptx(&model).unwrap();
    let reparsed = syntra_export::pptx::pptx_to_presentation(&exported).unwrap();
    let chart = reparsed.slides[2]
        .elements
        .iter()
        .find_map(|e| {
            if let SlideElement::Chart(c) = e {
                Some(c)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(
        chart.data.presentation.as_ref().unwrap().gap_width,
        Some(250.)
    );
    let html = syntra_export::pdf::document_to_print_html(
        &serde_json::to_value(&reparsed).unwrap(),
        "slides",
    )
    .unwrap()
    .html;
    assert!(
        html.contains("font-family:'Microsoft YaHei',Arial"),
        "paragraph struts use the same resolved font as the source text"
    );
}

fn table_export_model() -> Presentation {
    let source = syntra_export::pptx::pptx_to_presentation(FIXTURE).unwrap();
    let table = source.slides[1]
        .elements
        .iter()
        .find_map(|e| {
            if let SlideElement::Table(t) = e {
                Some(t.clone())
            } else {
                None
            }
        })
        .unwrap();
    let mut model = Presentation::new("Table export budget".into());
    model.slides[0].elements = vec![SlideElement::Group(
        syntra_doc_engine::slides::ElementGroup {
            transform: None,
            id: uuid::Uuid::new_v4(),
            elements: vec![SlideElement::Table(table)],
        },
    )];
    model
}
fn nested_table(model: &mut Presentation) -> &mut syntra_doc_engine::slides::SlideTable {
    let SlideElement::Group(group) = &mut model.slides[0].elements[0] else {
        panic!("group")
    };
    let SlideElement::Table(table) = &mut group.elements[0] else {
        panic!("table")
    };
    table
}

#[test]
fn enormous_sparse_table_is_rejected_before_dense_grid_expansion() {
    let mut model = table_export_model();
    let table = nested_table(&mut model);
    table.column_widths = vec![1.; 100_000];
    table.row_heights = vec![1.; 100_000];
    table.cells.truncate(1);
    table.cells[0].column_span = 1;
    assert!(
        serde_json::to_vec(&model).unwrap().len() < syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES,
        "sparse input fits the JSON byte budget despite a 10-billion-cell grid"
    );
    assert!(
        syntra_export::pptx::presentation_to_pptx(&model)
            .unwrap_err()
            .contains("grid budget")
    );
}

#[test]
fn dense_table_exports_with_one_indexed_lookup_per_slot() {
    let mut model = table_export_model();
    let table = nested_table(&mut model);
    table.column_widths = vec![10.; 60];
    table.row_heights = vec![10.; 40];
    let mut cell = table.cells[0].clone();
    cell.column_span = 1;
    cell.content.clear();
    cell.borders = Default::default();
    table.cells = (0..2400)
        .rev()
        .map(|i| {
            let mut c = cell.clone();
            c.column = i % 60;
            c.row = i / 60;
            c
        })
        .collect();
    let bytes = syntra_export::pptx::presentation_to_pptx(&model).unwrap();
    let mut saved = syntra_export::pptx::pptx_to_presentation(&bytes).unwrap();
    assert_eq!(nested_table(&mut saved).cells.len(), 2400);
}

#[test]
fn table_owner_and_span_geometry_have_explicit_budgets() {
    let mut model = table_export_model();
    nested_table(&mut model).cells[0].row_span = usize::MAX;
    assert!(
        syntra_export::pptx::presentation_to_pptx(&model)
            .unwrap_err()
            .contains("row/span")
    );
    let mut model = table_export_model();
    let table = nested_table(&mut model);
    table.cells.push(table.cells[0].clone());
    assert!(
        syntra_export::pptx::presentation_to_pptx(&model)
            .unwrap_err()
            .contains("overlap")
    );
    let mut model = table_export_model();
    nested_table(&mut model).column_widths[0] = f32::NAN;
    assert!(
        syntra_export::pptx::presentation_to_pptx(&model)
            .unwrap_err()
            .contains("finite and positive")
    );
    let mut model = table_export_model();
    nested_table(&mut model).cells[0].background_color = Some("x".repeat(1024 * 1024).into());
    assert!(
        syntra_export::pptx::presentation_to_pptx(&model)
            .unwrap_err()
            .contains("Invalid table cell fill color")
    );
}

fn import_changed_slide(
    source: &[u8],
    part_name: &str,
    change: impl Fn(&str) -> String,
) -> Presentation {
    let bytes = edit_package(source, |name, bytes| {
        if name == part_name {
            let xml = std::str::from_utf8(bytes).unwrap();
            let changed = change(xml);
            assert_ne!(xml, changed);
            *bytes = changed.into_bytes();
        }
    });
    syntra_export::pptx::pptx_to_presentation(&bytes).unwrap()
}

fn edit_package(source: &[u8], mut edit: impl FnMut(&str, &mut Vec<u8>)) -> Vec<u8> {
    let mut input = zip::ZipArchive::new(Cursor::new(source)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut part = input.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        part.read_to_end(&mut bytes).unwrap();
        edit(&name, &mut bytes);
        output
            .start_file(&name, zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(&bytes).unwrap();
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn malformed_drawingml_merges_are_located_instead_of_silently_dropping_content() {
    for (from, to, location) in [
        (
            r#"rowSpan="2" hMerge="1""#,
            r#"hMerge="1""#,
            "row 1, column 2",
        ),
        (
            r#"gridSpan="2" vMerge="1""#,
            r#"gridSpan="2" hMerge="1""#,
            "row 2, column 1",
        ),
        (
            r#"hMerge="1" vMerge="1""#,
            r#"vMerge="1""#,
            "row 2, column 2",
        ),
        (
            r#"gridSpan="2" rowSpan="2""#,
            r#"gridSpan="0" rowSpan="2""#,
            "row 1, column 1",
        ),
        (
            r#"<a:tc hMerge="1" vMerge="1"><a:txBody>"#,
            r#"<a:tc hMerge="1" vMerge="1"><a:txBody><a:p><a:r><a:t>Hidden</a:t></a:r></a:p>"#,
            "row 2, column 2",
        ),
    ] {
        let model = import_changed_slide(
            include_bytes!("fixtures/nested-geometry.pptx"),
            "ppt/slides/slide1.xml",
            |xml| xml.replacen(from, to, 1),
        );
        assert_eq!(model.slides[0].elements.len(), 3);
        assert!(
            model.slides[0]
                .elements
                .iter()
                .all(|e| !matches!(e, SlideElement::Table(_)))
        );
        assert!(
            model
                .metadata
                .import_warnings
                .iter()
                .any(|m| m.contains(location) && m.contains("entire table")),
            "{:?}",
            model.metadata.import_warnings
        );
    }
}

#[test]
fn over_budget_table_import_reports_the_whole_table_instead_of_truncating_rows() {
    let model = import_changed_slide(FIXTURE, "ppt/slides/slide2.xml", |xml| {
        let start = xml.find("<a:tr ").unwrap();
        let end = xml.rfind("</a:tr>").unwrap() + "</a:tr>".len();
        format!(
            "{}{}{}",
            &xml[..start],
            "<a:tr h=\"9525\"><a:tc/><a:tc/><a:tc/></a:tr>".repeat(1001),
            &xml[end..]
        )
    });
    assert!(
        !model.slides[1]
            .elements
            .iter()
            .any(|e| matches!(e, SlideElement::Table(_))),
        "do not return a truncated native table"
    );
    assert!(
        model
            .metadata
            .import_warnings
            .iter()
            .any(|w| w.contains("grid budget") && w.contains("entire table"))
    );
}

#[test]
fn native_pie_rejects_large_point_expansion_inside_the_json_budget() {
    let mut model = syntra_export::pptx::pptx_to_presentation(FIXTURE).unwrap();
    let chart = model.slides[2]
        .elements
        .iter_mut()
        .find_map(|e| match e {
            SlideElement::Chart(chart)
                if matches!(chart.chart_type, syntra_doc_engine::slides::ChartType::Pie) =>
            {
                Some(chart)
            }
            _ => None,
        })
        .unwrap();
    chart.data.datasets[0].values = vec![1.; 100_001];
    chart.data.labels = vec!["A".into()];
    assert!(
        serde_json::to_vec(&model).unwrap().len() < syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
    );
    assert!(
        syntra_export::pptx::presentation_to_pptx(&model)
            .unwrap_err()
            .contains("chart point budget")
    );
}

#[test]
fn group_transforms_round_trip_without_rewriting_local_geometry() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/nested-geometry.pptx")).unwrap();
    for dx in [0., 60.] {
        let SlideElement::Group(outer) = &mut deck.slides[0].elements[0] else {
            panic!("outer")
        };
        outer.transform.as_mut().unwrap().frame.x += dx;
        let json = serde_json::to_vec(&deck).unwrap();
        let native: Presentation = serde_json::from_slice(&json).unwrap();
        let saved = pptx_to_presentation(&presentation_to_pptx(&native).unwrap()).unwrap();
        for copy in [&native, &saved] {
            let SlideElement::Table(table) = &copy.slides[0].elements[3] else {
                panic!("merged grid")
            };
            let cells = syntra_doc_engine::slides::table_render_cells(table).unwrap();
            assert_eq!(
                cells
                    .iter()
                    .filter(|c| c.cell.column < 3 && c.cell.row < 3)
                    .map(|c| (c.cell.content[0].text.as_str(), c.x, c.y, c.width, c.height))
                    .collect::<Vec<_>>(),
                [
                    ("Merged", 120., 480., 420., 120.),
                    ("Tall", 540., 480., 180., 120.),
                    ("Wide", 120., 600., 420., 60.),
                    ("End", 540., 600., 180., 60.),
                ]
            );
            let SlideElement::Shape(cover) = &copy.slides[0].elements[1] else {
                panic!("purple cover")
            };
            assert_eq!(cover.fill_color, Some("rgba(112,48,160,0.50000)".into()));
            let SlideElement::Group(outer) = &copy.slides[0].elements[0] else {
                panic!("outer")
            };
            let SlideElement::Group(inner) = &outer.elements[0] else {
                panic!("inner")
            };
            let t = outer.transform.unwrap();
            assert!(t.flip.horizontal && inner.transform.unwrap().flip.vertical);
            let project =
                |[a, b, c, d, e, f]: [f64; 6], (x, y)| (a * x + c * y + e, b * x + d * y + f);
            let locate = |point| {
                project(
                    t.matrix(),
                    project(inner.transform.unwrap().matrix(), point),
                )
            };
            let SlideElement::Shape(red) = &inner.elements[0] else {
                panic!("red rectangle")
            };
            assert_eq!((red.x, red.y, red.width, red.height), (10., 15., 20., 20.));
            for (local, (x, y)) in [
                ((10., 15.), (550., 400.)),
                ((30., 15.), (430., 400.)),
                ((30., 35.), (430., 320.)),
                ((10., 35.), (550., 320.)),
            ] {
                let (u, v) = locate(local);
                assert!((u - x - dx).abs() < 1e-8 && (v - y).abs() < 1e-8);
            }
            let SlideElement::Image(image) = &inner.elements[1] else {
                panic!("stripes")
            };
            assert!(image.flip.horizontal);
            let crop = image.crop.as_ref().unwrap();
            assert_eq!((crop.left, crop.right), (0.25, 0.25));
        }
    }
    let SlideElement::Group(outer) = &mut deck.slides[0].elements[0] else {
        panic!("outer")
    };
    outer.transform.as_mut().unwrap().child.width = -5.;
    assert!(
        presentation_to_pptx(&deck)
            .unwrap_err()
            .contains("group rectangle")
    );
}

#[test]
fn fully_merged_bands_keep_all_owners_after_export() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let model = pptx_to_presentation(include_bytes!("fixtures/merged-bands.pptx")).unwrap();
    let saved = pptx_to_presentation(&presentation_to_pptx(&model).unwrap()).unwrap();
    for copy in [&model, &saved] {
        let SlideElement::Table(table) = &copy.slides[0].elements[3] else {
            panic!("table omitted")
        };
        assert_eq!(
            (
                table.row_heights.len(),
                table.column_widths.len(),
                table.cells.len()
            ),
            (3, 3, 4)
        );
        let owners = table.grid_owners().unwrap();
        let labels = owners
            .into_iter()
            .map(|owner| owner.unwrap().content[0].text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "Merged", "Merged", "Tall", "Merged", "Merged", "Tall", "Wide", "Wide", "End"
            ]
        );
    }
}

#[test]
fn drawingml_opacity_is_preserved_in_text_table_and_chart_colors() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(FIXTURE).unwrap();
    let paint = "rgba(10,20,30,0.12345)";
    for slide in &mut deck.slides {
        for element in &mut slide.elements {
            match element {
                SlideElement::TextBox(tb) if !tb.content.is_empty() => {
                    tb.background_color = Some(paint.into());
                    tb.content[0].color = Some(paint.into());
                }
                SlideElement::Table(t) => {
                    t.cells[0].background_color = Some(paint.into());
                    t.cells[0].borders.top.as_mut().unwrap().color = paint.into();
                }
                SlideElement::Chart(c) => c.data.datasets[0].color = Some(paint.into()),
                _ => {}
            }
        }
    }
    let saved = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    let mut checked = [false; 3];
    for element in saved.slides.iter().flat_map(|s| &s.elements) {
        match element {
            SlideElement::TextBox(tb) if !tb.content.is_empty() => {
                assert_eq!(tb.background_color, Some(paint.into()));
                assert_eq!(tb.content[0].color.as_deref(), Some(paint));
                checked[0] = true;
            }
            SlideElement::Table(t) => {
                assert_eq!(t.cells[0].background_color, Some(paint.into()));
                assert_eq!(t.cells[0].borders.top.as_ref().unwrap().color, paint.into());
                checked[1] = true;
            }
            SlideElement::Chart(c) => {
                assert_eq!(c.data.datasets[0].color, Some(paint.into()));
                checked[2] = true;
            }
            _ => {}
        }
    }
    assert_eq!(checked, [true; 3]);
}

#[test]
fn long_mixed_paragraphs_preserve_text_past_the_visible_edge() {
    use syntra_doc_engine::slides::{SlideParagraphStyle, SlideTextRun, VerticalOverflow};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/paint-limits.pptx")).unwrap();
    let SlideElement::TextBox(tb) = &mut deck.slides[0].elements[8] else {
        panic!()
    };
    let lines = (1..=515)
        .map(|n| format!("Line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    tb.content = (0..265)
        .map(|index| {
            let mut run = SlideTextRun::plain(if index == 0 {
                lines.clone()
            } else {
                format!("Item {}", index + 1)
            });
            run.paragraph = Some(SlideParagraphStyle {
                index,
                rtl: index % 2 == 1,
                alignment: "left".into(),
                line_height: None,
                line_height_points: Some(if index % 2 == 0 { 18. } else { 24. }),
                space_before_points: None,
                space_after_points: None,
            });
            run
        })
        .collect();
    let bytes = presentation_to_pptx(&deck).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("ppt/slides/slide1.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let block = xml
        .split_once("Line 1</a:t>")
        .unwrap()
        .1
        .split_once("</p:txBody>")
        .unwrap()
        .0;
    assert_eq!(block.matches("<a:br/>").count(), 514);
    assert_eq!(block.matches("</a:p>").count(), 265);
    let reopened = pptx_to_presentation(&bytes).unwrap();
    let SlideElement::TextBox(tb) = &reopened.slides[0].elements[8] else {
        panic!()
    };
    assert_eq!(
        tb.text_layout.as_ref().unwrap().vertical_overflow,
        VerticalOverflow::Ellipsis
    );
    let mut paragraphs = tb.content.split(|run| run.paragraph_break);
    for i in 0..265 {
        let p = paragraphs.next().unwrap();
        let style = p[0].paragraph.as_ref().unwrap();
        assert_eq!(style.index, i);
        assert_eq!(style.rtl, i % 2 == 1);
        assert_eq!(style.alignment, "left");
        assert_eq!(
            style.line_height_points,
            Some(if i % 2 == 0 { 18. } else { 24. })
        );
        let text = p.iter().map(|r| r.text.as_str()).collect::<String>();
        if i == 0 {
            assert_eq!(text, lines);
        } else {
            assert_eq!(text, format!("Item {}", i + 1));
        }
    }
    assert!(paragraphs.next().is_none());
}

#[test]
fn shared_images_keep_independent_alpha_and_text_overflow() {
    use syntra_doc_engine::slides::{Background, VerticalOverflow};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/paint-limits.pptx")).unwrap();
    let SlideElement::Image(first) = &deck.slides[0].elements[0] else {
        panic!()
    };
    let source = first.url.clone();
    let check = |deck: &Presentation, edited: bool| {
        let elements = &deck.slides[0].elements;
        for (i, alpha) in [
            vec![],
            vec![if edited { 25000 } else { 50000 }],
            vec![0],
            vec![200000, 50000],
        ]
        .iter()
        .enumerate()
        {
            let SlideElement::Image(image) = &elements[i] else {
                panic!()
            };
            assert_eq!(&image.alpha_modifiers, alpha);
            assert_eq!(image.url, source);
        }
        assert_eq!(elements.len(), 12);
        for (index, item) in elements[8..].iter().enumerate() {
            let SlideElement::TextBox(tb) = item else {
                panic!()
            };
            let layout = tb.text_layout.as_ref().unwrap();
            assert_eq!(layout.vertical_overflow, VerticalOverflow::Ellipsis);
            assert_eq!(layout.wrap, index == 2);
            let text = tb
                .content
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>();
            assert_eq!(
                text.split_whitespace().collect::<String>(),
                if index == 3 { "FIRST" } else { "FIRSTLOWER" }
            );
        }
        for (i, item) in elements[4..8].iter().enumerate() {
            let SlideElement::TextBox(tb) = item else {
                panic!()
            };
            let layout = tb.text_layout.as_ref().unwrap();
            assert!(!layout.wrap);
            assert_eq!(layout.clip_horizontal, i == 0 && !edited);
            assert_eq!(
                layout.vertical_overflow == VerticalOverflow::Clip,
                i == 2 || (i == 3 && edited)
            );
            if i >= 2 {
                assert_eq!(
                    tb.content
                        .iter()
                        .filter(|run| !run.paragraph_break)
                        .map(|run| run.text.as_str())
                        .collect::<Vec<_>>(),
                    ["FIRST", "LOWER"]
                );
            }
        }
    };
    check(&deck, false);
    deck.duplicate_slide(0).unwrap();
    deck.slides[1].background = Background::image(source.clone());
    for edited in [false, true] {
        if edited {
            let elements = &mut deck.slides[0].elements;
            let SlideElement::Image(image) = &mut elements[1] else {
                panic!()
            };
            image.alpha_modifiers = vec![25000];
            let SlideElement::TextBox(left) = &mut elements[4] else {
                panic!()
            };
            left.text_layout.as_mut().unwrap().clip_horizontal = false;
            let SlideElement::TextBox(right) = &mut elements[7] else {
                panic!()
            };
            right.text_layout.as_mut().unwrap().vertical_overflow = VerticalOverflow::Clip;
        }
        let bytes = presentation_to_pptx(&deck).unwrap();
        let archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(
            archive
                .file_names()
                .map(Result::unwrap)
                .filter(|p| p.starts_with("ppt/media/"))
                .count(),
            1
        );
        let reopened = pptx_to_presentation(&bytes).unwrap();
        check(&reopened, edited);
        assert!(
            matches!(&reopened.slides[1].background, Background::Image(fill) if fill.url == source)
        );
        assert!(
            matches!(&reopened.slides[1].elements[1],SlideElement::Image(pic) if pic.alpha_modifiers==[50000])
        );
    }
}

#[test]
fn picture_alpha_limits_are_reported_and_ellipsis_round_trips() {
    use syntra_doc_engine::slides::{MAX_IMAGE_ALPHA_STEPS, VerticalOverflow};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut model = import_changed_slide(
        include_bytes!("fixtures/paint-limits.pptx"),
        "ppt/slides/slide1.xml",
        |xml| {
            xml.replacen(r#"vertOverflow="clip""#, r#"vertOverflow="ellipsis""#, 1)
                .replacen(
                    r#"<a:alphaModFix amt="50000"/>"#,
                    &format!(
                        r#"<a:alphaModFix amt="-1"/><a:alphaInv/>{}"#,
                        r#"<a:alphaModFix amt="50%"/>"#.repeat(MAX_IMAGE_ALPHA_STEPS + 1)
                    ),
                    1,
                )
        },
    );
    assert!(
        !model
            .metadata
            .import_warnings
            .iter()
            .any(|m| m.contains("ellipsis"))
    );
    for warning in ["invalid alpha", "alphaInv", "modifier limit"] {
        assert!(
            model
                .metadata
                .import_warnings
                .iter()
                .any(|m| m.contains(warning)),
            "{warning}"
        );
    }
    let copy = pptx_to_presentation(&presentation_to_pptx(&model).unwrap()).unwrap();
    let SlideElement::TextBox(tb) = &copy.slides[0].elements[6] else {
        panic!()
    };
    assert_eq!(
        tb.text_layout.as_ref().unwrap().vertical_overflow,
        VerticalOverflow::Ellipsis
    );
    let SlideElement::Image(pic) = &mut model.slides[0].elements[1] else {
        panic!()
    };
    assert_eq!(pic.alpha_modifiers, vec![50000; MAX_IMAGE_ALPHA_STEPS]);
    pic.alpha_modifiers.push(0);
    assert!(presentation_to_pptx(&model).unwrap_err().contains("alpha"));
}

#[test]
fn media_and_chart_orientation_round_trip() {
    use base64::Engine;
    use syntra_doc_engine::slides::Flip;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/media-turns.pptx")).unwrap();
    let horizontal = Flip {
        horizontal: true,
        vertical: false,
    };
    let vertical = Flip {
        horizontal: false,
        vertical: true,
    };
    for (rotation, flip) in [
        (0., horizontal),
        (270., vertical),
        (
            45.,
            Flip {
                horizontal: true,
                vertical: true,
            },
        ),
    ] {
        let [
            SlideElement::Video(movie),
            SlideElement::Group(group),
            SlideElement::Chart(chart),
            SlideElement::Chart(reference),
        ] = &mut deck.slides[0].elements[..]
        else {
            panic!("media fixture")
        };
        if rotation == 0. {
            assert_eq!((movie.flip, movie.rotation), (horizontal, 90.));
            assert_eq!((chart.flip, chart.rotation), (horizontal, 0.));
            assert_eq!(group.transform.unwrap().flip, horizontal);
        }
        chart.rotation = rotation;
        movie.rotation = 90. - rotation;
        movie.flip = flip;
        chart.flip = flip;
        group.transform.as_mut().unwrap().flip = flip;
        reference.data.presentation.as_mut().unwrap().title = Some("Updated".into());
        let saved = presentation_to_pptx(&deck).unwrap();
        deck = pptx_to_presentation(&saved).unwrap();
        let [
            SlideElement::Video(movie),
            SlideElement::Group(group),
            SlideElement::Chart(chart),
            SlideElement::Chart(reference),
        ] = &deck.slides[0].elements[..]
        else {
            panic!("reopened media")
        };
        assert_eq!((movie.flip, movie.rotation), (flip, 90. - rotation));
        assert_eq!(movie.alpha_modifiers, [75000]);
        assert_eq!(movie.crop.as_ref().unwrap().left, 0.25);
        assert!(
            movie
                .poster
                .as_ref()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(movie.url.strip_prefix("data:video/mp4;base64,").unwrap())
                .unwrap(),
            include_bytes!("fixtures/motion.mp4")
        );
        assert_eq!(group.transform.unwrap().flip, flip);
        assert_eq!((chart.flip, chart.rotation), (flip, rotation));
        for (item, title) in [(chart, "F"), (reference, "Updated")] {
            assert_eq!(
                item.data.presentation.as_ref().unwrap().title.as_deref(),
                Some(title)
            );
            assert_eq!(item.data.labels, ["A", "B"]);
            assert_eq!(item.data.datasets[0].values, [1., 6.]);
        }
    }
}

#[test]
fn video_stream_and_poster_fail_independently() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    const SOURCE: &[u8] = include_bytes!("fixtures/media-turns.pptx");
    const SLIDE: &str = "ppt/slides/slide1.xml";
    for attr in [r#"r:link="movie""#, r#"r:embed="stream""#] {
        let model = import_changed_slide(SOURCE, SLIDE, |s| s.replace(attr, ""));
        let SlideElement::Video(video) = &model.slides[0].elements[0] else {
            panic!("one working stream is sufficient")
        };
        assert!(video.url.starts_with("data:video/mp4;base64,"));
        assert!(video.poster.is_some());
    }
    let poster = import_changed_slide(SOURCE, SLIDE, |s| {
        s.replace(r#"r:link="movie""#, "")
            .replace(r#"r:embed="stream""#, "")
    });
    let SlideElement::Image(still) = &poster.slides[0].elements[0] else {
        panic!("recover the still image")
    };
    assert_eq!(still.rotation, 90.);
    assert!(still.flip.horizontal);
    assert_eq!(still.alpha_modifiers, [75000]);
    assert!(
        poster
            .metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("Only its poster"))
    );
    let mut movie = import_changed_slide(SOURCE, SLIDE, |s| {
        s.replace(r#"r:embed="pixel""#, r#"r:embed="missing""#)
    });
    assert!(
        movie
            .metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("unavailable poster"))
    );
    let copy = pptx_to_presentation(&presentation_to_pptx(&movie).unwrap()).unwrap();
    let SlideElement::Video(video) = &copy.slides[0].elements[0] else {
        panic!("stream must survive")
    };
    assert_eq!(video.poster, None);
    assert!(video.url.starts_with("data:video/mp4;base64,"));
    let SlideElement::Video(video) = &mut movie.slides[0].elements[0] else {
        panic!()
    };
    video.alpha_modifiers = vec![50000; syntra_doc_engine::slides::MAX_IMAGE_ALPHA_STEPS + 1];
    assert!(presentation_to_pptx(&movie).is_err());
}

#[test]
fn embedded_ranges_override_stale_chart_caches_without_affecting_other_charts() {
    use syntra_doc_engine::calc::{CellValue, Workbook};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let model = pptx_to_presentation(include_bytes!("fixtures/media-turns.pptx")).unwrap();
    let saved = presentation_to_pptx(&model).unwrap();
    let mut book = Workbook::new("Embedded".into());
    let sheet = &mut book.sheets[0];
    sheet.name = "O'Brien, FY".into();
    sheet.set_cell(5, 2, CellValue::Text("Net & tax".into()));
    for (column, label, value) in [(3, "East", 3.5), (4, "West", -18.)] {
        sheet.set_cell(4, column, CellValue::Text(label.into()));
        sheet.set_cell(5, column, CellValue::Number(value));
    }
    let source = syntra_export::xlsx::workbook_to_xlsx(&book).unwrap();
    let changed = edit_package(&saved, |name, data| match name {
        "ppt/charts/chart1.xml" => {
            let xml = std::str::from_utf8(data)
                .unwrap()
                .replace("Data!$B$1", "'O''Brien, FY'!$C$6")
                .replace("Data!$A$2:$A$3", "'O''Brien, FY'!$D$5:$E$5")
                .replace("Data!$B$2:$B$3", "'O''Brien, FY'!$D$6:$E$6");
            // No numeric cache. Only following the relationship recovers values.
            let (left, tail) = xml.split_once("<c:numCache>").unwrap();
            *data = format!("{}{}", left, tail.split_once("</c:numCache>").unwrap().1).into_bytes();
        }
        "ppt/embeddings/chart1.xlsx" => *data = source.clone(),
        _ => {}
    });
    let edited = pptx_to_presentation(&changed).unwrap();
    assert!(
        edited
            .metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("chart1.xml") && s.contains("differs from its chart cache"))
    );
    let copy = pptx_to_presentation(&presentation_to_pptx(&edited).unwrap()).unwrap();
    assert!(
        !copy
            .metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("chart cache") || s.contains("chart workbook"))
    );
    for deck in [edited, copy] {
        let [_, _, SlideElement::Chart(chart), SlideElement::Chart(other)] =
            &deck.slides[0].elements[..]
        else {
            panic!()
        };
        assert_eq!(chart.data.labels, ["East", "West"]);
        assert_eq!(chart.data.datasets[0].name, "Net & tax");
        assert_eq!(chart.data.datasets[0].values, [3.5, -18.]);
        assert_eq!(other.data.datasets[0].values, [1., 6.]);
    }
}

#[test]
fn scatter_workbook_overrides_only_the_edited_series_and_keeps_x_gaps() {
    use syntra_doc_engine::calc::CellValue;
    use syntra_export::{pptx, xlsx};
    let deck = pptx::pptx_to_presentation(include_bytes!("fixtures/scatter-axes.pptx")).unwrap();
    let bytes = pptx::presentation_to_pptx(&deck).unwrap();
    let changed = edit_package(&bytes, |name, part| {
        if name == "ppt/embeddings/chart1.xlsx" {
            let mut book = xlsx::xlsx_to_workbook(part).unwrap();
            book.sheets[0].set_cell(1, 2, CellValue::Number(4.));
            book.sheets[0].set_cell(2, 2, CellValue::Empty);
            *part = xlsx::workbook_to_xlsx(&book).unwrap();
        }
    });
    let edited = pptx::pptx_to_presentation(&changed).unwrap();
    assert!(
        edited
            .metadata
            .import_warnings
            .iter()
            .any(|warning| warning.contains("differs from its chart cache"))
    );
    let copy = pptx::pptx_to_presentation(&pptx::presentation_to_pptx(&edited).unwrap()).unwrap();
    assert!(
        !copy
            .metadata
            .import_warnings
            .iter()
            .any(|warning| warning.contains("differs from its chart cache"))
    );
    for model in [edited, copy] {
        let SlideElement::Chart(chart) = &model.slides[0].elements[0] else {
            panic!()
        };
        let series = &chart.data.datasets;
        assert_eq!(
            series[0].x_values.as_deref(),
            Some([Some(-2.), Some(2.), Some(6.)].as_slice())
        );
        assert_eq!(
            series[1].x_values.as_deref(),
            Some([Some(4.), None].as_slice())
        );
        assert_eq!(series[1].values, [4., 6.]);
    }
}

#[test]
fn unavailable_workbooks_and_overwide_ranges_use_caches_with_diagnostics() {
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let deck = pptx_to_presentation(include_bytes!("fixtures/media-turns.pptx")).unwrap();
    let saved = presentation_to_pptx(&deck).unwrap();
    let external = import_changed_slide(&saved, "ppt/charts/_rels/chart1.xml.rels", |s| {
        s.replace(
            r#"Target="../embeddings/chart1.xlsx""#,
            r#"Target="https://example.invalid/remote.xlsx" TargetMode="External""#,
        )
    });
    let malformed = edit_package(&saved, |name, bytes| {
        if name == "ppt/embeddings/chart1.xlsx" {
            bytes.truncate(20)
        }
    });
    let oversized = import_changed_slide(&saved, "ppt/charts/chart1.xml", |s| {
        s.replace("Data!$B$2:$B$3", "Data!$B$2:$B$1048576")
    });
    for (model, detail) in [
        (external, "external chart workbook"),
        (
            pptx_to_presentation(&malformed).unwrap(),
            "invalid chart workbook",
        ),
        (oversized, "single chart range"),
    ] {
        let SlideElement::Chart(chart) = &model.slides[0].elements[2] else {
            panic!()
        };
        assert_eq!(chart.data.datasets[0].values, [1., 6.]);
        assert!(
            model
                .metadata
                .import_warnings
                .iter()
                .any(|s| s.contains("chart1.xml") && s.contains(detail)),
            "{:?}",
            model.metadata.import_warnings
        );
    }
}

#[test]
fn six_chart_types_keep_editable_series_and_scatter_coordinates() {
    use syntra_doc_engine::slides::{ChartType, Dataset};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/media-turns.pptx")).unwrap();
    for kind in [
        ChartType::Area,
        ChartType::Bar,
        ChartType::Line,
        ChartType::Pie,
        ChartType::Doughnut,
        ChartType::Scatter,
    ] {
        let SlideElement::Chart(chart) = &mut deck.slides[0].elements[2] else {
            panic!()
        };
        chart.chart_type = kind;
        chart.data.labels = vec!["-2.5".into(), "23".into()];
        chart.data.datasets.truncate(1);
        if kind != ChartType::Pie {
            chart.data.datasets.push(Dataset {
                x_values: None,
                name: "=North & South".into(),
                values: vec![9., 11.25],
                color: None,
            });
        }
        if kind == ChartType::Scatter {
            chart.data.labels.clear();
            chart.data.datasets[0].x_values = Some(vec![Some(-2.5), Some(23.)]);
            chart.data.datasets[1].x_values = Some(vec![Some(11.), Some(0.25)]);
        }
        let style = chart.data.presentation.as_mut().unwrap();
        style.labels.defaults.show_value = Some(true);
        style.labels.defaults.number_format = Some("0.00".into());
        style.category_axis.minimum = Some(-5.);
        style.value_axis.maximum = Some(20.);
        let bytes = presentation_to_pptx(&deck).unwrap();
        let result = pptx_to_presentation(&bytes).unwrap();
        let SlideElement::Chart(copy) = &result.slides[0].elements[2] else {
            panic!()
        };
        assert_eq!(copy.chart_type, kind);
        if kind == ChartType::Scatter {
            assert!(copy.data.labels.is_empty());
            assert_eq!(
                copy.data.datasets[0].x_values,
                Some(vec![Some(-2.5), Some(23.)])
            );
            assert_eq!(
                copy.data.datasets[1].x_values,
                Some(vec![Some(11.), Some(0.25)])
            );
        } else {
            assert_eq!(copy.data.labels, ["-2.5", "23"]);
        }
        let style = copy.data.presentation.as_ref().unwrap();
        assert_eq!(style.labels.defaults.number_format.as_deref(), Some("0.00"));
        assert_eq!(style.labels.defaults.show_value, Some(true));
        if kind == ChartType::Scatter {
            assert_eq!(style.category_axis.minimum, Some(-5.));
            assert_eq!(style.value_axis.maximum, Some(20.));
        }
        if kind != ChartType::Pie {
            assert_eq!(copy.data.datasets[1].name, "=North & South");
            assert_eq!(copy.data.datasets[1].values, [9., 11.25]);
        }
        assert!(
            !result
                .metadata
                .import_warnings
                .iter()
                .any(|s| s.contains("chart1.xml")),
            "{:?}",
            result.metadata.import_warnings
        );
    }
}

#[test]
fn embedded_formula_sources_recompute_across_json_edits_and_external_reopen() {
    use syntra_doc_engine::{calc::CellValue, slides::Presentation};
    use syntra_export::{
        pptx::{pptx_to_presentation, presentation_to_pptx},
        xlsx,
    };
    let deck = pptx_to_presentation(include_bytes!("fixtures/embedded-formulas.pptx")).unwrap();
    assert!(
        deck.metadata
            .import_warnings
            .iter()
            .any(|s| s.contains("differs from its chart cache")),
        "{:?}",
        deck.metadata.import_warnings
    );
    let mut deck: Presentation =
        serde_json::from_slice(&serde_json::to_vec(&deck).unwrap()).unwrap();
    let SlideElement::Chart(chart) = &mut deck.slides[0].elements[0] else {
        panic!()
    };
    assert_eq!(chart.data.labels, ["North", "East", "South"]);
    assert_eq!(chart.data.datasets[0].name, "Net sales");
    assert_eq!(chart.data.datasets[0].values, [6., 14., 8.]);
    chart
        .edit_workbook(|book| {
            book.sheets[0].set_cell(7, 3, CellValue::Number(3.));
            book.sheets[0].set_cell(4, 4, CellValue::Text("Central".into()));
        })
        .unwrap();
    assert_eq!(chart.data.datasets[0].values, [9., 21., 12.]);
    assert_eq!(chart.data.labels, ["North", "Central", "South"]);
    let saved = presentation_to_pptx(&deck).unwrap();
    let changed = edit_package(&saved, |name, bytes| {
        if name == "ppt/embeddings/chart1.xlsx" {
            let mut book = xlsx::xlsx_to_workbook(bytes).unwrap();
            assert_eq!(book.sheets.len(), 2);
            assert_eq!(book.named_ranges.len(), 12);
            assert_eq!(
                book.sheets[1].get_cell(8, 3).unwrap().formula.as_deref(),
                Some("=Inputs!D6*Rate")
            );
            book.sheets[0].set_cell(5, 3, CellValue::Number(13.));
            *bytes = xlsx::workbook_to_xlsx(&book).unwrap();
        }
    });
    for (bytes, expected) in [(saved, [9., 21., 12.]), (changed, [39., 21., 12.])] {
        let model = pptx_to_presentation(&bytes).unwrap();
        let again = pptx_to_presentation(&presentation_to_pptx(&model).unwrap()).unwrap();
        assert!(
            !again
                .metadata
                .import_warnings
                .iter()
                .any(|s| s.contains("differs from its chart cache"))
        );
        for copy in [model, again] {
            let SlideElement::Chart(c) = &copy.slides[0].elements[0] else {
                panic!()
            };
            assert_eq!(c.data.datasets[0].values, expected);
            assert_eq!(c.data.labels, ["North", "Central", "South"]);
        }
    }
}

#[test]
fn chart_labels_inherit_per_attribute_and_refresh_linked_formats() {
    use syntra_doc_engine::calc::CellRef;
    use syntra_export::{pdf, pptx};
    let source = include_bytes!("fixtures/label-positions.pptx");
    let deck = pptx::pptx_to_presentation(source).unwrap();
    let mut deck: Presentation = serde_json::from_value(serde_json::json!(deck)).unwrap();
    for phase in 0..3 {
        let SlideElement::Chart(chart) = &mut deck.slides[0].elements[0] else {
            panic!()
        };
        if phase == 1 {
            chart
                .edit_workbook(|book| {
                    book.sheets[0]
                        .cells
                        .get_mut(&CellRef::new(1, 2))
                        .unwrap()
                        .format
                        .number_format = Some("0.000%".into());
                })
                .unwrap();
        }
        let style = chart.data.presentation.as_ref().unwrap();
        assert_eq!(style.labels.defaults.position.as_deref(), Some("outEnd"));
        let local = &style.series_labels[1];
        assert!(local.defaults.source_linked);
        assert_eq!(local.points[&1].position.as_deref(), Some("inEnd"));
        assert_eq!(local.points[&2].separator.as_deref(), Some(" / "));
        assert_eq!(local.points[&3].delete, Some(true));
        let html = pdf::document_to_print_html(&serde_json::json!(deck), "slides")
            .unwrap()
            .html;
        for text in [
            "25.0%",
            "(50.0%)",
            "75.0%",
            "(62.5%)",
            if phase == 0 { "45.00%" } else { "45.000%" },
            "(0.800)",
            "C / 60.00%",
        ] {
            assert!(
                html.contains(&format!(">{text}</text>")),
                "missing {text}: {html}"
            );
        }
        assert!(!html.contains("35.00%"));
        deck = pptx::pptx_to_presentation(&pptx::presentation_to_pptx(&deck).unwrap()).unwrap();
    }
}

#[test]
fn label_positions_follow_points_and_pie_angles() {
    use serde_json::json;
    use syntra_doc_engine::chart_render::render_chart_svg;
    let position = |svg: &str, text: &str| {
        let tag = svg
            .split_once(&format!(">{text}</text>"))
            .unwrap()
            .0
            .rsplit_once("<text")
            .unwrap()
            .1;
        let attr = |name: &str| {
            tag.split_once(&format!(" {name}=\""))
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap()
        };
        (
            attr("x").parse::<f64>().unwrap(),
            attr("y").parse::<f64>().unwrap(),
            attr("text-anchor").to_string(),
        )
    };
    let mut chart = json!({"chart_type":"Scatter","data":{"datasets":[{"values":[5.25],"x_values":[4.25]}],
        "presentation":{"category_axis":{"minimum":0,"maximum":10},"value_axis":{"minimum":0,"maximum":10},
            "labels":{"defaults":{"show_value":true,"number_format":"0.000"}}}}});
    let point = |chart: &mut serde_json::Value, mode: &str| {
        chart["data"]["presentation"]["labels"]["defaults"]["position"] = json!(mode);
        position(&render_chart_svg(chart, 0., 0., 600., 400.), "5.250")
    };
    for kind in ["Scatter", "Line", "Area"] {
        chart["chart_type"] = json!(kind);
        let (cx, cy, _) = point(&mut chart, "ctr");
        let (x, _, anchor) = point(&mut chart, "l");
        assert!(x < cx && anchor == "end");
        let (x, _, anchor) = point(&mut chart, "r");
        assert!(x > cx && anchor == "start");
        assert!(point(&mut chart, "t").1 < cy);
        assert!(point(&mut chart, "b").1 > cy);
    }
    for kind in ["Pie", "Doughnut"] {
        chart["data"]["presentation"]["labels"]["points"] = json!({});
        chart["chart_type"] = json!(kind);
        chart["data"]["datasets"][0]["values"] = json!([1, 3]);
        chart["data"]["presentation"]["labels"]["defaults"] = json!({
            "show_percent":true, "position":"ctr", "number_format":"0.00%"
        });
        let center = render_chart_svg(&chart, 0., 0., 600., 400.);
        let (x, _, _) = position(&center, "25.00%");
        chart["data"]["presentation"]["labels"]["points"] =
            json!({"0":{"position":"outEnd"},"1":{"show_percent":false}});
        let outside = render_chart_svg(&chart, 0., 0., 600., 400.);
        assert!(x > 300. && position(&outside, "25.00%").2 == "start");
        assert!(!outside.contains("75.00%"));
        if kind == "Doughnut" {
            assert!(outside.rfind("25.00%").unwrap() > outside.rfind("<circle").unwrap());
        }
    }
}

#[test]
fn embedded_dynamic_names_expand_and_contract_after_reopen() {
    use syntra_doc_engine::calc::CellValue;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/embedded-formulas.pptx")).unwrap();
    for growing in [true, false] {
        let SlideElement::Chart(chart) = &mut deck.slides[0].elements[0] else {
            panic!()
        };
        chart
            .edit_workbook(|book| {
                book.sheets[1].set_cell(4, 7, CellValue::Text("Remote".into()));
                book.sheets[1].set_cell(
                    8,
                    6,
                    if growing {
                        CellValue::Number(41.)
                    } else {
                        CellValue::Empty
                    },
                );
            })
            .unwrap();
        let expected = if growing {
            vec![6., 14., 8., 41.]
        } else {
            vec![6., 14., 8.]
        };
        assert_eq!(chart.data.datasets[0].values, expected);
        deck = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
        let SlideElement::Chart(chart) = &deck.slides[0].elements[0] else {
            panic!()
        };
        assert_eq!(chart.data.datasets[0].values, expected);
        assert_eq!(chart.data.labels, ["North", "East", "Remote"]);
        assert!(
            !deck
                .metadata
                .import_warnings
                .iter()
                .any(|w| w.contains("differs from its chart cache"))
        );
    }
}

#[test]
fn dynamic_chart_name_rejects_invalid_edits_without_partial_refresh() {
    use syntra_doc_engine::calc::{CellValue, NamedRange};
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let mut deck = pptx_to_presentation(include_bytes!("fixtures/embedded-formulas.pptx")).unwrap();
    let SlideElement::Chart(chart) = &mut deck.slides[0].elements[0] else {
        panic!()
    };
    let before = serde_json::json!(chart);
    for value in [
        CellValue::Number(0.),
        CellValue::Number(3.),
        CellValue::Number(1.5),
        CellValue::Text("bad".into()),
    ] {
        let result = chart.edit_workbook(|book| book.sheets[0].set_cell(1, 1, value));
        assert!(result.is_err());
        assert_eq!(serde_json::json!(chart), before);
    }
    for (formula, error) in [
        ("Headline", "Circular"),
        (
            "INDEX(MatrixSource,PickAxis,1):INDEX(MatrixSource,PickAxis,2)",
            "one cell",
        ),
        (
            "INDEX(MatrixSource,PickAxis,1):INDEX(MatrixSource,PickAxis,4)",
            "outside",
        ),
        ("INDEX(Inputs!D6:F7,0,1)", "one cell"),
        ("INDEX(Inputs!D6:F7,0,0)", "row or column"),
        ("INDEX(Inputs!D6:F7,Inputs!B2+2147483647,1)", "overflow"),
        ("OFFSET(Inputs!D6,0,0,COUNTA(Inputs!D5:F5)-3,1)", "outside"),
        ("INDEX(Inputs!D6:F7,COUNT(Inputs!A1:A1048576),1)", "budget"),
    ] {
        let message = chart
            .edit_workbook(|book| {
                let n = NamedRange::parse("Headline", formula, &book.sheets).unwrap();
                *book
                    .named_ranges
                    .iter_mut()
                    .find(|r| r.name == "Headline")
                    .unwrap() = n;
            })
            .unwrap_err();
        assert!(message.contains(error), "{formula}: {message}");
        assert_eq!(serde_json::json!(chart), before);
    }
    chart
        .edit_workbook(|book| {
            book.sheets[0].set_cell(1, 1, CellValue::Number(1.));
            book.sheets[0].set_cell(2, 1, CellValue::Number(2.));
            book.sheets[1].set_cell(8, 6, CellValue::Number(31.));
        })
        .unwrap();
    assert_eq!(chart.data.datasets[0].name, "Adjusted net");
    assert_eq!(&chart.data.datasets[0].values[..3], &[14., 8., 31.]);
    let again = pptx_to_presentation(&presentation_to_pptx(&deck).unwrap()).unwrap();
    let SlideElement::Chart(c) = &again.slides[0].elements[0] else {
        panic!()
    };
    assert_eq!(c.data.datasets[0].name, "Adjusted net");
    assert_eq!(&c.data.datasets[0].values[..3], &[14., 8., 31.]);
}
