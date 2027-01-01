//! Round trips used by the independent Office readers.
#[path = "../../../tests/office/output.rs"]
mod output;
use output::{TestResult, run};
use syntra_doc_engine::slides::*;

#[test]
fn writer_drawings_and_reviews() -> TestResult {
    run(|output| {
        review_fixtures(output)?;
        writer_grid(output)?;
        {
            use syntra_export::docx::{docx_to_writer, writer_to_docx};
            for (stem, source, before, after) in [
                (
                    "vertical-tabs",
                    include_bytes!("fixtures/writer-vertical-tabs.docx").as_slice(),
                    "One",
                    "OneMore",
                ),
                (
                    "row-heights",
                    include_bytes!("fixtures/writer-row-heights.docx").as_slice(),
                    "Keep",
                    "KeepEdit",
                ),
                (
                    "body-tabs",
                    include_bytes!("fixtures/writer-body-tabs.docx").as_slice(),
                    "ABC",
                    "ABCDEF",
                ),
            ] {
                std::fs::write(output.join(format!("writer-{stem}.docx")), source)?;
                let mut doc = docx_to_writer(source)?;
                assert_eq!(doc.find_replace(before, after), 1);
                std::fs::write(
                    output.join(format!("{stem}-edited.docx")),
                    writer_to_docx(&doc)?,
                )?;
            }
        }
        {
            use syntra_doc_engine::writer::{
                ReviewDecision::{Accept, Reject},
                reviewed_document,
            };
            use syntra_export::docx::{docx_to_writer, writer_to_docx};
            let source = include_bytes!("fixtures/writer-list-overrides.docx");
            std::fs::write(output.join("writer-list-overrides.docx"), source)?;
            let doc = docx_to_writer(source)?;
            let pending = writer_to_docx(&doc)?;
            std::fs::write(output.join("list-pending.docx"), &pending)?;
            for (name, decision) in [("accepted", Accept), ("rejected", Reject)] {
                let reviewed = reviewed_document(docx_to_writer(&pending)?, decision)?;
                std::fs::write(
                    output.join(format!("list-{name}.docx")),
                    writer_to_docx(&reviewed)?,
                )?;
            }
        }
        {
            use syntra_export::docx::{docx_to_writer, writer_to_docx};
            let source = include_bytes!("fixtures/writer-numbering.docx");
            std::fs::write(output.join("writer-numbering.docx"), source)?;
            let mut doc = docx_to_writer(source)?;
            for (before, after, name) in [
                ("item0", "edited0", "numbering-edited.docx"),
                ("edited0", "saved0", "numbering-saved.docx"),
            ] {
                assert_eq!(doc.find_replace(before, after), 1);
                let bytes = writer_to_docx(&doc)?;
                std::fs::write(output.join(name), &bytes)?;
                doc = docx_to_writer(&bytes)?;
            }
        }
        {
            use syntra_export::docx::{docx_to_writer, writer_to_docx};
            for (family, bytes, label) in [
                (
                    "pictures",
                    include_bytes!("fixtures/writer-pictures.docx").as_slice(),
                    "RightText",
                ),
                (
                    "anchors",
                    include_bytes!("fixtures/writer-anchors.docx").as_slice(),
                    "PaperTitle",
                ),
                (
                    "citations",
                    include_bytes!("fixtures/writer-citations.docx").as_slice(),
                    "EditHere",
                ),
                (
                    "columns",
                    include_bytes!("fixtures/writer-columns.docx").as_slice(),
                    "West",
                ),
            ] {
                std::fs::write(output.join(format!("writer-{family}.docx")), bytes)?;
                let mut doc = docx_to_writer(bytes)?;
                assert_eq!(doc.find_replace(label, &format!("{label}!")), 1);
                std::fs::write(
                    output.join(format!("{family}-edited.docx")),
                    writer_to_docx(&doc)?,
                )?;
                let print = syntra_export::pdf::document_to_print_html(
                    &serde_json::to_value(&doc)?,
                    "writer",
                )?;
                std::fs::write(output.join(format!("{family}-print.html")), print.html)?;
            }
        }
        Ok(())
    })
}

#[test]
fn workbook_formulas_and_objects() -> TestResult {
    run(|output| {
        scoped_names_fixture(output)?;
        formula_fixtures(output)?;
        visibility_fixture(output)?;
        notes_fixture(output)?;
        thread_fixture(output)?;
        drawing_area_fixture(output)?;
        linked_series_fixture(output)?;
        filtered_pivot_fixture(output)?;
        spill_fixture(output)?;
        std::fs::write(
            output.join("named-series-last.xlsx"),
            include_bytes!("fixtures/named-series-last.xlsx"),
        )?;
        Ok(())
    })
}

#[test]
fn worksheet_filters() -> TestResult {
    run(|output| {
        filter_fixture(output)?;
        rank_fixture(output)?;
        grouped_date_fixture(output)?;
        color_fixture(output)?;
        Ok(())
    })
}

#[test]
fn spreadsheet_print_areas() -> TestResult {
    run(|output| {
        print_fixture(
            output,
            "print",
            include_bytes!("fixtures/print-settings.xlsx"),
        )?;
        print_fixture(
            output,
            "print-default",
            include_bytes!("fixtures/print-default.xlsx"),
        )?;
        Ok(())
    })
}

#[test]
fn chart_workbooks() -> TestResult {
    run(|output| {
        scatter_axes_fixture(output)?;
        embedded_formula_fixture(output)?;
        label_positions_fixture(output)?;
        Ok(())
    })
}

#[test]
fn csv_quoted_fields() -> TestResult {
    run(|output| {
        let fields = syntra_export::csv::csv_to_sheet(
            "001,\"a,\"\"b\"\"\r\nc\",\r\n=1+2,\u{4e2d},last\r\n",
            "Fields",
        )?;
        std::fs::write(
            output.join("fields.csv"),
            syntra_export::csv::sheet_to_csv(&fields)?,
        )?;
        let bytes = std::fs::read_to_string(output.join("fields.csv"))?;
        let reread = syntra_export::csv::csv_to_sheet(&bytes, "Fields")?;
        assert_eq!(syntra_export::csv::sheet_to_csv(&reread)?, bytes);
        Ok(())
    })
}

#[test]
fn office_standard_roundtrips() -> TestResult {
    run(|output| {
        strict_fixtures(output)?;
        let workbook =
            syntra_export::xlsx::xlsx_to_workbook(include_bytes!("fixtures/external-rich.xlsx"))?;
        let presentation = syntra_export::pptx::pptx_to_presentation(include_bytes!(
            "fixtures/external-rich.pptx"
        ))?;
        std::fs::write(
            output.join("imported-standard.xlsx"),
            syntra_export::xlsx::workbook_to_xlsx(&workbook)?,
        )?;
        std::fs::write(
            output.join("imported-standard.pptx"),
            syntra_export::pptx::presentation_to_pptx(&presentation)?,
        )?;
        let mut deck = presentation;
        let mut effect = deck.slides[0].animations.remove(0);
        effect.timing_path = vec![TimingGroup {
            index: 1,
            kind: TimingGroupKind::Parallel,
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
            effect.behaviors[0].timing.duration_ms =
                Some(TimeValue::Value(600 + effect.order * 100));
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
        motion.effect = AnimationEffect::Motion(MotionPath {
            path: Some("M 0 0 L 0.5 0 E".into()),
            origin: MotionOrigin::Layout,
            ..Default::default()
        });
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
        Ok(())
    })
}

#[test]
fn presentation_styles_and_backgrounds() -> TestResult {
    run(|output| {
        for (name, source, note) in [
            (
                "render-audit",
                include_bytes!("fixtures/render-audit.pptx").as_slice(),
                "页内文字样式 — local text defaults",
            ),
            (
                "patterns",
                include_bytes!("fixtures/patterns.pptx").as_slice(),
                "Pattern notes",
            ),
            (
                "gradients",
                include_bytes!("fixtures/gradients.pptx").as_slice(),
                "Gradient notes",
            ),
            (
                "tiles",
                include_bytes!("fixtures/tiles.pptx").as_slice(),
                "Picture notes",
            ),
            (
                "maps",
                include_bytes!("fixtures/maps.pptx").as_slice(),
                "Color notes",
            ),
            (
                "schemes",
                include_bytes!("fixtures/schemes.pptx").as_slice(),
                "Scheme notes",
            ),
            (
                "formats",
                include_bytes!("fixtures/formats.pptx").as_slice(),
                "Format notes",
            ),
        ] {
            std::fs::write(output.join(format!("{name}.pptx")), source)?;
            let mut deck = syntra_export::pptx::pptx_to_presentation(source)?;
            if name == "schemes" {
                deck.set_theme(syntra_doc_engine::slides::PresentationTheme {
                    name: "Midnight".into(),
                    primary_color: "#38BDF8".into(),
                    secondary_color: "#020617".into(),
                    accent_colors: [
                        "#38BDF8", "#A78BFA", "#34D399", "#FBBF24", "#FB7185", "#22D3EE",
                    ]
                    .map(String::from),
                    heading_font: "Aptos Display".into(),
                    body_font: "Aptos".into(),
                    ..Default::default()
                });
            }
            deck.slides[0].notes = note.into();
            std::fs::write(
                output.join(format!("{name}-edited.pptx")),
                syntra_export::pptx::presentation_to_pptx(&deck)?,
            )?;
        }
        Ok(())
    })
}

#[test]
fn presentation_page_inheritance() -> TestResult {
    run(|output| {
        for (name, source) in [
            (
                "pages-standard",
                include_bytes!("fixtures/pages-standard.pptx").as_slice(),
            ),
            (
                "pages-portrait",
                include_bytes!("fixtures/pages-portrait.pptx").as_slice(),
            ),
        ] {
            use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
            std::fs::write(output.join(format!("{name}.pptx")), source)?;
            let mut model = pptx_to_presentation(source)?;
            std::fs::write(
                output.join(format!("{name}-saved.pptx")),
                presentation_to_pptx(&model)?,
            )?;
            model.duplicate_slide(1).unwrap();
            model.reorder_slide(0, 2);
            if name == "pages-portrait" {
                let mut title = model.masters[0].slots[0].geometry.unwrap();
                title.x = 90.;
                model.set_master_geometry(2147483648, "title", title)?;
                let mut heading = model.masters[0].text_styles["title"][&1].clone();
                heading.color = Some("#1E7145".into());
                heading.font_size = Some(42.);
                model.set_master_text_style(2147483648, "title", 1, heading)?;
                let mut detail = model.masters[0].text_styles["body"][&2].clone();
                detail.font_size = Some(21.);
                model.set_master_text_style(2147483648, "body", 2, detail)?;
                model.masters[0].background =
                    syntra_doc_engine::slides::Background::Solid("#DAF3DA".into());
                let SlideElement::Shape(stripe) = &mut model.masters[0].decorations[0] else {
                    panic!("master stripe")
                };
                stripe.x = 80.;
                let SlideElement::Group(outer) = &mut model.masters[0].layouts[1].decorations[1]
                else {
                    panic!("layout group")
                };
                let SlideElement::Group(inner) = &mut outer.elements[0] else {
                    panic!("inner group")
                };
                let SlideElement::Shape(leaf) = &mut inner.elements[0] else {
                    panic!("group member")
                };
                leaf.x = 30.;
                model.slides[1].switch_layout(&model.masters, &model.theme, 2147483665)?;
                model.slides[1].background =
                    syntra_doc_engine::slides::Background::Solid("#FDF0CE".into());
            }
            model.sections[2].name = r#"Details & "Q2""#.into();
            let SlideElement::TextBox(heading) = &mut model.slides[1].elements[0] else {
                panic!("title")
            };
            heading.content[0].text = "Copy".into();
            std::fs::write(
                output.join(format!("{name}-edited.pptx")),
                presentation_to_pptx(&model)?,
            )?;
        }
        Ok(())
    })
}

#[test]
fn presentation_shapes_and_media() -> TestResult {
    run(|output| {
        use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};

        for (name, source) in [
            (
                "media-turns",
                include_bytes!("fixtures/media-turns.pptx").as_slice(),
            ),
            (
                "paint-limits",
                include_bytes!("fixtures/paint-limits.pptx").as_slice(),
            ),
            (
                "merged-bands",
                include_bytes!("fixtures/merged-bands.pptx").as_slice(),
            ),
            (
                "nested-geometry",
                include_bytes!("fixtures/nested-geometry.pptx").as_slice(),
            ),
        ] {
            let mut model = pptx_to_presentation(source)?;
            std::fs::write(output.join(format!("{name}.pptx")), source)?;
            std::fs::write(
                output.join(format!("{name}-saved.pptx")),
                presentation_to_pptx(&model)?,
            )?;
            let elements = &mut model.slides[0].elements;
            match name {
                "media-turns" => {
                    let [
                        SlideElement::Video(movie),
                        SlideElement::Group(group),
                        SlideElement::Chart(chart),
                        SlideElement::Chart(reference),
                    ] = &mut elements[..]
                    else {
                        panic!("media fixture")
                    };
                    let vertical = Flip {
                        horizontal: false,
                        vertical: true,
                    };
                    movie.flip = vertical;
                    group.transform.as_mut().unwrap().flip = vertical;
                    chart.flip = vertical;
                    reference.data.presentation.as_mut().unwrap().title = Some("Updated".into());
                }
                "paint-limits" => {
                    let SlideElement::Image(second) = &mut elements[1] else {
                        panic!("picture")
                    };
                    second.alpha_modifiers = vec![25000];
                    let SlideElement::TextBox(left) = &mut elements[4] else {
                        panic!("textbox")
                    };
                    left.text_layout.as_mut().unwrap().clip_horizontal = false;
                    let SlideElement::TextBox(right) = &mut elements[7] else {
                        panic!("textbox")
                    };
                    right.text_layout.as_mut().unwrap().vertical_overflow =
                        syntra_doc_engine::slides::VerticalOverflow::Clip;
                    for element in &mut elements[8..11] {
                        let SlideElement::TextBox(tb) = element else {
                            panic!()
                        };
                        tb.height = 136.;
                    }
                }
                "merged-bands" => {
                    let SlideElement::Table(table) = &mut elements[3] else {
                        panic!("missing merged table")
                    };
                    table.column_widths[1..].copy_from_slice(&[200., 240.]);
                    table.row_heights[1..].copy_from_slice(&[40., 90.]);
                }
                "nested-geometry" => {
                    let SlideElement::Group(parent) = &mut elements[0] else {
                        panic!("outer group")
                    };
                    parent.transform.as_mut().unwrap().frame.x += 60.;
                }
                _ => unreachable!(),
            }
            std::fs::write(
                output.join(format!("{name}-edited.pptx")),
                presentation_to_pptx(&model)?,
            )?;
        }
        Ok(())
    })
}

#[test]
fn slide_transitions() -> TestResult {
    run(transition_fixtures)
}

fn playback_model() -> Presentation {
    let mut playback = Presentation::new("Animation playback".into());
    let slide = &mut playback.slides[0];
    let target = slide.add_shape(288., 432., 192., 216., ShapeType::Rectangle);
    if let SlideElement::Shape(shape) = &mut slide.elements[0] {
        shape.fill_color = Some("#EE1122".into());
    }
    for (i, kind) in [
        AnimationEffect::Motion(MotionPath {
            origin: MotionOrigin::Layout,
            path: Some("M 0 0 L 0.4 0 E".into()),
            ..Default::default()
        }),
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
    playback
}
fn append_marker(deck: &mut Presentation) {
    // A visible next page distinguishes an ignored click sequence from
    // a child disappearing while the player remains on the first slide.
    let marker = deck.add_slide(SlideLayout::Blank);
    marker.add_shape(0., 0., 1920., 1080., ShapeType::Rectangle);
    let SlideElement::Shape(shape) = &mut marker.elements[0] else {
        unreachable!()
    };
    shape.fill_color = Some("#11EE22".into());
}

#[test]
fn animation_dependencies_and_repeats() -> TestResult {
    run(|output| {
        let playback = playback_model();
        let target = playback.slides[0].elements[0].id();
        std::fs::write(
            output.join("playback.pptx"),
            syntra_export::pptx::presentation_to_pptx(&playback)?,
        )?;
        let mut dependency = playback;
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
        tail.behaviors[0].effect = AnimationEffect::Motion(MotionPath {
            origin: MotionOrigin::Layout,
            path: Some("M 0 0 L 0.1 0 E".into()),
            ..Default::default()
        });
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
        for (file, group) in [("copies.pptx", false), ("grouped.pptx", true)] {
            let mut copies = reopened.clone();
            let slide = &mut copies.slides[0];
            let mut targets = slide
                .elements
                .iter()
                .map(SlideElement::id)
                .collect::<Vec<_>>();
            if group {
                targets = vec![slide.group_elements(
                    &targets,
                    (
                        copies.metadata.slide_width.into(),
                        copies.metadata.slide_height.into(),
                    ),
                )?];
            }
            slide.duplicate_elements(&targets, 0., -345.6)?;
            if group {
                append_marker(&mut copies);
            }
            let bytes = syntra_export::pptx::presentation_to_pptx(&copies)?;
            let copies = syntra_export::pptx::pptx_to_presentation(&bytes)?;
            assert_eq!(copies.slides[0].animations.len(), 6);
            std::fs::write(
                output.join(file),
                syntra_export::pptx::presentation_to_pptx(&copies)?,
            )?;
        }
        // The main sequence moves the blue button on an ordinary click.
        // Clicking the button itself starts a separate motion/scale chain.
        let mut triggered = reopened.clone();
        let effects = &mut triggered.slides[0].animations;
        let button = effects[2].behaviors[0].target_id;
        effects[2].trigger = AnimationTrigger::OnClick;
        effects[2].timing.start = vec![TimingCondition::at(0)];
        effects[2].timing_path.clear();
        let trigger = TimingGroup {
            index: 90,
            kind: TimingGroupKind::Interactive {
                restart: Some("whenNotActive".into()),
                event_filter: Some("cancelBubble".into()),
            },
            timing: NodeTiming {
                id: Some(90),
                start: vec![TimingCondition {
                    event: Some("onClick".into()),
                    source: Some(TimingSource::Shape(button)),
                    delay_ms: Some(0),
                }],
                ..Default::default()
            },
        };
        for effect in &mut effects[..2] {
            effect.timing_path[0].timing.start = vec![TimingCondition::at(0)];
            effect.timing_path.insert(0, trigger.clone());
        }
        let bytes = syntra_export::pptx::presentation_to_pptx(&triggered)?;
        let imported = syntra_export::pptx::pptx_to_presentation(&bytes)?;
        let bytes = syntra_export::pptx::presentation_to_pptx(&imported)?;
        let mut again = syntra_export::pptx::pptx_to_presentation(&bytes)?;
        let slide = &mut again.slides[0];
        let effects = &slide.animations;
        assert_eq!(effects.len(), 3);
        let button = slide.elements[1].id();
        assert_eq!(effects[0].behaviors[0].target_id, button);
        assert_eq!(effects[1].timing_path, effects[2].timing_path);
        let first = &effects[1].timing_path[0];
        assert_eq!(first.kind, trigger.kind);
        assert_eq!(
            first.timing.start[0].source,
            Some(TimingSource::Shape(button))
        );
        assert!(slide.remove_element(button));
        assert!(slide.animations.is_empty());
        std::fs::write(output.join("trigger.pptx"), bytes)?;

        for (name, count, limit) in [("fraction", 1500, None), ("limited", 3000, Some(1800))] {
            let mut deck = reopened.clone();
            let marker = deck.slides[0].elements[1].id();
            assert!(deck.slides[0].remove_element(marker));
            let motion = &mut deck.slides[0].animations[0].behaviors[0].timing;
            motion.repeat_count = Some(TimeValue::Value(count));
            motion.repeat_duration_ms = limit.map(TimeValue::Value);
            let bytes = syntra_export::pptx::presentation_to_pptx(&deck)?;
            let imported = syntra_export::pptx::pptx_to_presentation(&bytes)?;
            let t = &imported.slides[0].animations[0].behaviors[0].timing;
            assert_eq!(t.repeat_duration_ms, limit.map(TimeValue::Value));
            assert_eq!(
                t.repeat_count,
                limit.is_none().then_some(TimeValue::Value(count))
            );
            std::fs::write(
                output.join(format!("{name}.pptx")),
                syntra_export::pptx::presentation_to_pptx(&imported)?,
            )?;
        }

        // Parallel branches finish independently. The scale waits for the
        // container's end, not for either individual motion.
        let mut joined = reopened;
        let effects = &mut joined.slides[0].animations;
        effects.swap(1, 2);
        effects[1].trigger = AnimationTrigger::WithPrevious;
        effects[1].timing.start = vec![TimingCondition::at(0)];
        effects[1].timing.id = Some(70);
        effects[1].order = 1;
        effects[2].order = 2;
        effects[2].timing.start[0].source = Some(TimingSource::Node(80));
        for branch in &mut effects[..2] {
            branch.timing_path.push(TimingGroup {
                index: 80,
                kind: TimingGroupKind::Parallel,
                timing: NodeTiming {
                    id: Some(80),
                    start: vec![TimingCondition::at(0)],
                    ..Default::default()
                },
            });
        }
        let bytes = syntra_export::pptx::presentation_to_pptx(&joined)?;
        let joined = syntra_export::pptx::pptx_to_presentation(&bytes)?;
        let effects = &joined.slides[0].animations;
        assert_eq!(effects.len(), 3);
        assert_eq!(effects[0].timing_path, effects[1].timing_path);
        assert_eq!(effects[0].timing_path.last().unwrap().timing.id, Some(80));
        assert_eq!(
            effects[2].timing.start[0].source,
            Some(TimingSource::Node(80))
        );
        std::fs::write(
            output.join("join.pptx"),
            syntra_export::pptx::presentation_to_pptx(&joined)?,
        )?;
        // Delete the first shape after import. Its motion and the dependent
        // fade must disappear, and the remaining target must be renumbered.
        let slide = &mut cascade.slides[0];
        slide.elements.swap(0, 1);
        slide.animations[0].behaviors[0].timing.repeat_count = Some(TimeValue::Value(2000));
        slide.animations[2].timing.id = Some(70);
        let mut dependent = Animation::fade(target, 3);
        dependent.trigger = AnimationTrigger::AfterPrevious;
        dependent.timing.start = vec![TimingCondition {
            event: Some("end".into()),
            source: Some(TimingSource::Node(70)),
            delay_ms: Some(0),
        }];
        slide.animations.push(dependent);
        let bytes = syntra_export::pptx::presentation_to_pptx(&cascade)?;
        std::fs::write(output.join("before-delete.pptx"), &bytes)?;
        let mut edited = syntra_export::pptx::pptx_to_presentation(&bytes)?;
        let slide = &mut edited.slides[0];
        assert_eq!(slide.animations.len(), 4);
        let first = slide.elements[0].id();
        assert!(slide.remove_element(first));
        assert_eq!(slide.animations.len(), 2);
        let bytes = syntra_export::pptx::presentation_to_pptx(&edited)?;
        let after = syntra_export::pptx::pptx_to_presentation(&bytes)?;
        let slide = &after.slides[0];
        assert_eq!(slide.elements.len(), 1);
        assert_eq!(slide.animations.len(), 2);
        assert_eq!(
            slide.animations[0].behaviors[0].timing.repeat_count,
            Some(TimeValue::Value(2000))
        );
        assert_eq!(slide.animations[1].timing.start, expected);
        std::fs::write(output.join("repeat.pptx"), bytes)?;
        Ok(())
    })
}

#[test]
fn motion_paths_and_nested_coordinates() -> TestResult {
    run(|output| {
        let mut playback = playback_model();
        let AnimationEffect::Motion(motion) =
            &mut playback.slides[0].animations[0].behaviors[0].effect
        else {
            unreachable!()
        };
        motion.path = None;
        motion.vectors.from = Some(AnimationPoint { x: -3000, y: 4000 });
        motion.vectors.to = Some(AnimationPoint {
            x: 12500,
            y: -25000,
        });
        motion.rotation_center = Some(AnimationPoint { x: -5000, y: 50000 });
        motion.relative_angle = Some(-5400000);
        motion.edit_mode = Some(MotionEditMode::Fixed);
        motion.point_types = Some("Aa".into());
        std::fs::write(
            output.join("vectors.pptx"),
            syntra_export::pptx::presentation_to_pptx(&playback)?,
        )?;
        // The shape is centred at (20%, 50%). Exercise absolute coordinates,
        // an omitted start with an incremental endpoint, and conflicting ends.
        let point = |x, y| Some(AnimationPoint { x, y });
        for (name, origin, from, to, by) in [
            (
                "parent_to",
                MotionOrigin::Parent,
                point(27000, 58000),
                point(52500, 30000),
                None,
            ),
            (
                "parent_by",
                MotionOrigin::Parent,
                None,
                None,
                point(22500, 20000),
            ),
            (
                "motion_conflict",
                MotionOrigin::Layout,
                point(-3000, 4000),
                point(32500, -25000),
                point(10000, 16000),
            ),
        ] {
            playback.slides[0].animations[0].behaviors[0].effect =
                AnimationEffect::Motion(MotionPath {
                    origin,
                    vectors: AnimationVectors { from, to, by },
                    ..Default::default()
                });
            let bytes = syntra_export::pptx::presentation_to_pptx(&playback)?;
            let reopened = syntra_export::pptx::pptx_to_presentation(&bytes)?;
            let AnimationEffect::Motion(m) = &reopened.slides[0].animations[0].behaviors[0].effect
            else {
                unreachable!()
            };
            assert_eq!(m.origin, MotionOrigin::Layout);
            assert!(m.path.is_none());
            assert_eq!(m.vectors.by.is_some(), name == "parent_by");
            std::fs::write(output.join(format!("{name}.pptx")), bytes)?;
        }
        // Both transformed targets should follow the same slide trajectories
        // as parent_to / parent_by. Neither group uses a zero child origin.
        let rect = |x, y, width, height| SlideRect {
            x,
            y,
            width,
            height,
        };
        let wrap = |element, frame, child, rotation, horizontal| {
            SlideElement::Group(ElementGroup {
                id: uuid::Uuid::new_v4(),
                transform: Some(GroupTransform {
                    frame,
                    child,
                    rotation,
                    flip: Flip {
                        horizontal,
                        vertical: !horizontal,
                    },
                }),
                elements: vec![element],
            })
        };
        let slide = &mut playback.slides[0];
        slide.animations.truncate(1);
        let mut leaf = slide.elements.pop().unwrap();
        let SlideElement::Shape(shape) = &mut leaf else {
            unreachable!()
        };
        (shape.x, shape.y, shape.width, shape.height) = (106., 174., 288., 192.);
        let inner = wrap(
            leaf,
            rect(40., 60., 400., 480.),
            rect(50., 30., 800., 960.),
            90.,
            true,
        );
        slide.elements.push(wrap(
            inner,
            rect(64., 0., 960., 900.),
            rect(40., 40., 480., 600.),
            180.,
            false,
        ));
        append_marker(&mut playback);
        for (name, from, to, by) in [
            (
                "nested_parent",
                point(10600, 39000),
                point(61000, 90000),
                None,
            ),
            ("nested_by", None, None, point(-36000, 45000)),
        ] {
            playback.slides[0].animations[0].behaviors[0].effect =
                AnimationEffect::Motion(MotionPath {
                    origin: MotionOrigin::Parent,
                    vectors: AnimationVectors { from, to, by },
                    ..Default::default()
                });
            let bytes = syntra_export::pptx::presentation_to_pptx(&playback)?;
            let reopened = syntra_export::pptx::pptx_to_presentation(&bytes)?;
            let saved = syntra_export::pptx::presentation_to_pptx(&reopened)?;
            let again = syntra_export::pptx::pptx_to_presentation(&saved)?;
            let effect =
                |deck: &Presentation| deck.slides[0].animations[0].behaviors[0].effect.clone();
            assert_eq!(effect(&reopened), effect(&again));
            std::fs::write(output.join(format!("{name}.pptx")), saved)?;
        }
        Ok(())
    })
}

#[test]
fn worksheet_value_types() -> TestResult {
    run(|output| {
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
        let roundtrip = syntra_export::xlsx::workbook_to_xlsx(&restored)?;
        let again = syntra_export::xlsx::xlsx_to_workbook(&roundtrip)?;
        for b in [&restored, &again] {
            for col in 1..8 {
                assert_eq!(
                    serde_json::to_value(&b.sheets[0].get_cell(0, col).unwrap().value)?,
                    serde_json::to_value(&values.sheets[0].get_cell(0, col).unwrap().value)?,
                );
            }
        }
        std::fs::write(output.join("values-roundtrip.xlsx"), roundtrip)?;
        Ok(())
    })
}

#[test]
fn worksheet_date_systems() -> TestResult {
    run(|output| {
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
            let bytes = syntra_export::xlsx::workbook_to_xlsx(&dates)?;
            let mut restored = syntra_export::xlsx::xlsx_to_workbook(&bytes)?;
            assert_eq!(restored.metadata.date1904, date1904);
            restored.recalculate();
            for row in 0..7 {
                let input = &dates.sheets[0].get_cell(row, 0).unwrap().value;
                let output = restored.sheets[0].get_cell(row, 1).unwrap();
                let (CellValue::Number(serial), CellValue::Number(result)) = (input, &output.value)
                else {
                    panic!("date lost numeric type")
                };
                assert!((result - serial - 1.).abs() < 1e-10);
                assert_eq!(
                    output.formula.as_deref(),
                    Some(format!("=A{}+1", row + 1).as_str())
                );
            }
            std::fs::write(output.join(filename), bytes)?;
        }
        Ok(())
    })
}

#[test]
fn writer_tracked_edits_and_sections() -> TestResult {
    run(|output| {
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
        let text = |s: &str| Some(RunningText::from(s));
        let p = &mut writer.professional;
        p.first_section.header = text("Introduction");
        p.first_section.first_header = text("Cover");
        p.first_section.different_first_page = true;
        p.even_and_odd_headers = true;
        p.sections.push(DocumentSection {
            start_block: 1,
            page_settings: writer.page_settings.clone(),
            layout: SectionLayout {
                header: text("Chapter"),
                footer: Some(RunningText::with_page_number("")),
                page_number_start: Some(7),
                even_header: text("Verso"),
                ..Default::default()
            },
        });
        let bytes = syntra_export::docx::writer_to_docx(&writer)?;
        let reopened = syntra_export::docx::docx_to_writer(&bytes)?;
        let [section] = reopened.professional.sections.as_slice() else {
            panic!("missing section boundary")
        };
        assert_eq!(section.start_block, 1);
        assert_eq!(section.layout.page_number_start, Some(7));
        assert_eq!(
            section.layout.even_header.as_ref().unwrap().paragraphs[0].runs,
            RunningText::from("Verso").paragraphs.remove(0).runs
        );
        assert_eq!(
            section.layout.footer.as_ref().unwrap().paragraphs[0].runs,
            RunningText::with_page_number("").paragraphs.remove(0).runs
        );
        std::fs::write(output.join("sections.docx"), bytes)?;
        Ok(())
    })
}
fn strict_fixtures(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::{calc::CellValue, slides::SlideElement};
    use syntra_export::{docx::*, pptx::*, xlsx::*};
    let mut logical = docx_to_writer(include_bytes!("fixtures/strict-logical.docx"))?;
    assert_eq!(logical.find_replace("LeadR", "LeadREdit"), 1);
    let bytes = writer_to_docx(&logical)?;
    let reopened = docx_to_writer(&bytes)?;
    for file in [&logical, &reopened] {
        let formats = &file.professional.paragraph_formats;
        assert_eq!(formats.len(), 8);
        for (i, (start, end)) in [
            (None, None),
            (None, None),
            (Some(2.5), None),
            (Some(2.5), None),
            (None, Some(1.25)),
            (None, Some(1.25)),
            (Some(0.), Some(-0.5)),
            (Some(3.), Some(1.)),
        ]
        .into_iter()
        .enumerate()
        {
            let f = &formats[i];
            assert_eq!(f.direction.unwrap().rtl, matches!(i, 1 | 3 | 4 | 6 | 7));
            assert_eq!((f.start_indent_chars, f.end_indent_chars), (start, end));
        }
        assert_eq!(formats[3].start_indent_pt, Some(54.));
        assert_eq!(formats[4].end_indent_pt, Some(72.));
        assert_eq!(formats[7].first_line_indent_chars, Some(-0.75));
        assert_eq!(formats[7].start_indent_pt, None);
        let print =
            syntra_export::pdf::document_to_print_html(&serde_json::json!(file), "writer")?.html;
        for css in [
            "direction:rtl;margin-block:0pt 0pt;margin-inline:2.5em 12pt",
            "direction:ltr;margin-block:0pt 0pt;margin-inline:2.5em 12pt",
            "direction:rtl;margin-block:0pt 0pt;margin-inline:18pt 1.25em",
            "direction:ltr;margin-block:0pt 0pt;margin-inline:18pt 1.25em",
            "direction:rtl;margin-block:0pt 0pt;margin-inline:0em -0.5em",
            "text-indent:-0.75em",
        ] {
            assert!(print.contains(css), "{css} in {print}");
        }
    }
    std::fs::write(output.join("strict-logical-edited.docx"), bytes)?;
    let check_properties =
        |props: &mut Option<Box<syntra_doc_engine::ExtendedProperties>>, stem: &str, kind: &str| {
            if stem != "strict" {
                assert!(props.is_none());
                return;
            }
            let p = props.as_mut().expect("missing extended properties");
            assert_eq!(p.manager.as_deref(), Some("林 & Lee"));
            assert_eq!(p.company.as_deref(), Some(" A < B "));
            assert_eq!(
                p.template.as_deref(),
                (kind == "docx").then_some("Letter.dotx")
            );
            assert_eq!(
                p.presentation_format.as_deref(),
                (kind == "pptx").then_some("Custom")
            );
            assert_eq!(
                p.hyperlink_base.as_deref(),
                Some("https://example.invalid/a/")
            );
            p.company = Some("新 <Company> & Co.".into());
        };
    let notice = |s: &str| s.contains("Strict OOXML") && s.contains("Transitional");
    for (stem, docx, xlsx, pptx) in [
        (
            "strict",
            include_bytes!("fixtures/strict.docx").as_slice(),
            include_bytes!("fixtures/strict.xlsx").as_slice(),
            include_bytes!("fixtures/strict.pptx").as_slice(),
        ),
        (
            "strict-units",
            include_bytes!("fixtures/strict-units.docx").as_slice(),
            include_bytes!("fixtures/strict-units.xlsx").as_slice(),
            include_bytes!("fixtures/strict-units.pptx").as_slice(),
        ),
    ] {
        let mut doc = docx_to_writer(docx)?;
        check_properties(&mut doc.metadata.extended_properties, stem, "docx");
        assert!(
            doc.metadata
                .import_diagnostics
                .iter()
                .any(|d| notice(&d.message))
        );
        assert_eq!(doc.find_replace("Strict 原文", "Strict 修改"), 1);
        let bytes = writer_to_docx(&doc)?;
        let mut reopened = docx_to_writer(&bytes)?;
        assert_eq!(
            reopened.metadata.extended_properties,
            doc.metadata.extended_properties
        );
        if stem == "strict-units" {
            for file in [&doc, &reopened] {
                let page = &file.page_settings;
                assert!((page.margin_top + 19.05).abs() < 0.01);
                for (mm, expected) in
                    page.body_margins_mm()
                        .into_iter()
                        .zip([19.05, 25.4 * 5. / 6., 12.7, 19.05])
                {
                    assert!((mm - expected).abs() < 0.01);
                }
                let format = &file.professional.paragraph_formats[0];
                assert_eq!(format.start_indent_pt, Some(36.));
                assert_eq!(format.end_indent_pt, Some(-6.));
                assert_eq!(format.first_line_indent_pt, Some(-18.));
                assert_eq!(format.line_height_pt, Some(18.));
            }
        }
        assert_eq!(reopened.find_replace("Strict 修改", "Checked"), 1);
        std::fs::write(output.join(format!("{stem}-edited.docx")), bytes)?;

        let mut book = xlsx_to_workbook(xlsx)?;
        check_properties(&mut book.metadata.extended_properties, stem, "xlsx");
        assert!(book.metadata.import_warnings.iter().any(|s| notice(s)));
        assert!(matches!(
            book.sheets[0].get_cell(0, 0).unwrap().value,
            CellValue::Number(7.)
        ));
        book.sheets[0].set_cell(0, 0, CellValue::Number(11.));
        book.recalculate();
        let bytes = workbook_to_xlsx(&book)?;
        let mut reopened = xlsx_to_workbook(&bytes)?;
        assert_eq!(
            reopened.metadata.extended_properties,
            book.metadata.extended_properties
        );
        reopened.recalculate();
        assert!(matches!(
            reopened.sheets[0].get_cell(0, 1).unwrap().value,
            CellValue::Number(33.)
        ));
        if stem == "strict-units" {
            for file in [&book, &reopened] {
                let [picture] = file.sheets[0].images.as_slice() else {
                    panic!("expected one Strict image")
                };
                assert_eq!(
                    picture.anchor_start,
                    syntra_doc_engine::calc::CellRef::new(3, 2)
                );
                let pos = &picture.drawing;
                assert_eq!(
                    (pos.offset_x, pos.offset_y, pos.width, pos.height),
                    (24., 8., 48., 32.)
                );
                assert_eq!(picture.crop, [0.125, 0.05, 0., 0.]);
            }
        }
        std::fs::write(output.join(format!("{stem}-edited.xlsx")), bytes)?;

        let mut deck = pptx_to_presentation(pptx)?;
        check_properties(&mut deck.metadata.extended_properties, stem, "pptx");
        assert!(deck.metadata.import_warnings.iter().any(|s| notice(s)));
        let SlideElement::TextBox(text) = &mut deck.slides[0].elements[0] else {
            panic!("missing Strict textbox")
        };
        assert_eq!(text.content[0].text, "Strict 原文");
        text.content[0].text = "Strict 修改".into();
        let bytes = presentation_to_pptx(&deck)?;
        let reopened = pptx_to_presentation(&bytes)?;
        assert_eq!(
            reopened.metadata.extended_properties,
            deck.metadata.extended_properties
        );
        for file in [&deck, &reopened] {
            let SlideElement::TextBox(text) = &file.slides[0].elements[0] else {
                panic!("missing copied textbox")
            };
            assert_eq!(text.content[0].text, "Strict 修改");
            if stem == "strict-units" {
                assert_eq!((text.x, text.y), (100., 50.));
                let inset = text.text_layout.as_ref().unwrap();
                assert_eq!(
                    (
                        inset.inset_left,
                        inset.inset_right,
                        inset.inset_top,
                        inset.inset_bottom
                    ),
                    (24., 16., 2., 4.8)
                );
                assert_eq!(
                    text.content[0].paragraph.as_ref().unwrap().line_height,
                    Some(1.25)
                );
            }
        }
        std::fs::write(output.join(format!("{stem}-edited.pptx")), bytes)?;
    }
    Ok(())
}

fn thread_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, SheetAxis};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/threads.xlsx");
    std::fs::write(output.join("threads.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    let id = book.sheets[0].id;
    let before = book.sheets[0].get_cell(1, 1).unwrap().comment.clone();
    assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 0, 1)));
    let bytes = workbook_to_xlsx(&book)?;
    let restored = xlsx_to_workbook(&bytes)?;
    assert_eq!(restored.sheets[0].get_cell(2, 1).unwrap().comment, before);
    assert_eq!(
        restored.metadata.comment_people,
        book.metadata.comment_people
    );
    std::fs::write(output.join("threads-edited.xlsx"), bytes)?;
    use syntra_doc_engine::calc::{CellComment, CellRef};
    let cell = book.sheets[0].cells.get_mut(&CellRef::new(2, 1)).unwrap();
    let Some(CellComment::Thread { messages }) = cell.comment.as_deref_mut() else {
        panic!("missing thread")
    };
    messages[2].parent_id = Some(messages[0].id);
    std::fs::write(output.join("threads-direct.xlsx"), workbook_to_xlsx(&book)?)?;
    Ok(())
}

fn notes_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, SheetAxis};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let original = include_bytes!("fixtures/sparse-structure.xlsx");
    std::fs::write(output.join("sparse-structure.xlsx"), original)?;
    let mut book = xlsx_to_workbook(original)?;
    let id = book.sheets[0].id;
    for axis in [SheetAxis::Row, SheetAxis::Column] {
        assert!(book.apply_axis_edit(id, AxisEdit::insert(axis, 0, 1)));
    }
    let edited = workbook_to_xlsx(&book)?;
    let restored = xlsx_to_workbook(&edited)?;
    assert_eq!(
        restored.sheets[0]
            .get_cell(60, 27)
            .unwrap()
            .note()
            .unwrap()
            .author,
        "Lin & Co."
    );
    std::fs::write(output.join("notes-edited.xlsx"), edited)?;
    Ok(())
}

fn drawing_area_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, SheetAxis};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/drawing-areas.xlsx");
    std::fs::write(output.join("drawing-areas.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    let id = book.sheets[0].id;
    assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 35, 1)));
    assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Column, 5, 1)));
    let bytes = workbook_to_xlsx(&book)?;
    let restored = xlsx_to_workbook(&bytes)?;
    let sheet = &restored.sheets[0];
    assert_eq!(sheet.print_areas.len(), 2);
    assert_eq!(sheet.print_areas[1].start.to_a1(), "H41");
    assert_eq!(sheet.charts[0].anchor_start.to_a1(), "G41");
    assert_eq!(
        sheet
            .images
            .iter()
            .find(|img| img.name == "second")
            .unwrap()
            .anchor_start
            .to_a1(),
        "J43"
    );
    std::fs::write(output.join("drawing-areas-edited.xlsx"), bytes)?;
    Ok(())
}

fn color_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{CellValue, ColorFilter, FilterRule};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let rich = include_bytes!("fixtures/rich-colors.xlsx");
    let rich_book = xlsx_to_workbook(rich)?;
    std::fs::write(output.join("rich-colors.xlsx"), rich)?;
    std::fs::write(
        output.join("rich-roundtrip.xlsx"),
        workbook_to_xlsx(&rich_book)?,
    )?;
    let source = include_bytes!("fixtures/colored.xlsx");
    std::fs::write(output.join("colored.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    for (stage, expected) in [
        ("original", [vec![2, 4, 5], vec![3, 4, 7]]),
        ("edited", [vec![4, 5, 6], vec![2, 3, 4, 7]]),
        ("replaced", [vec![2, 7], vec![2, 4, 5]]),
        ("defaults", [vec![8], vec![5, 6, 8]]),
    ] {
        match stage {
            "edited" => {
                book.sheets[0].set_cell(1, 1, CellValue::Number(90.));
                book.sheets[0].set_cell(5, 1, CellValue::Number(45.));
                book.sheets[1]
                    .cells
                    .get_mut(&syntra_doc_engine::calc::CellRef::new(1, 1))
                    .unwrap()
                    .format
                    .text_color = Some("#3366ff".into());
            }
            "defaults" => {
                use syntra_doc_engine::calc::CellRef;
                book.sheets[0]
                    .cells
                    .get_mut(&CellRef::new(2, 1))
                    .unwrap()
                    .format
                    .bg_color = Some("#FFFFFF".into());
                book.sheets[1]
                    .cells
                    .get_mut(&CellRef::new(1, 1))
                    .unwrap()
                    .format
                    .text_color = Some("#000000".into());
                for (sheet, font) in book.sheets.iter_mut().zip([false, true]) {
                    sheet
                        .auto_filter
                        .as_mut()
                        .unwrap()
                        .columns
                        .insert(1, FilterRule::Color(ColorFilter { font, rgb: None }));
                }
            }
            "replaced" => {
                for (sheet, text) in book.sheets.iter_mut().zip(["#dd2233", "#22cc66"]) {
                    sheet.auto_filter.as_mut().unwrap().columns.insert(
                        1,
                        FilterRule::Color(ColorFilter::parse(false, text).unwrap()),
                    );
                }
            }
            _ => (),
        }
        if stage != "original" {
            let bytes = workbook_to_xlsx(&book)?;
            book = xlsx_to_workbook(&bytes)?;
            std::fs::write(output.join(format!("colored-{stage}.xlsx")), bytes)?;
        }
        assert!(
            book.metadata.import_warnings.is_empty(),
            "{:?}",
            book.metadata.import_warnings
        );
        assert_eq!(book.sheets.len(), 2);
        for (sheet, rows) in book.sheets.iter().zip(expected) {
            assert!(
                sheet.hidden_rows.is_empty(),
                "{stage} {} {:?}",
                sheet.name,
                sheet.hidden_rows
            );
            let mask = sheet.filter_mask(false);
            assert_eq!(
                (2..=8).filter(|i| !mask.hidden(i - 1)).collect::<Vec<_>>(),
                rows,
                "{stage} {}",
                sheet.name
            );
        }
    }
    Ok(())
}

fn grouped_date_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{CellRef, CellValue, DateGroup, FilterRule};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    for (system, source) in [
        (
            1900,
            include_bytes!("fixtures/grouped-1900.xlsx").as_slice(),
        ),
        (
            1904,
            include_bytes!("fixtures/grouped-1904.xlsx").as_slice(),
        ),
    ] {
        std::fs::write(output.join(format!("grouped-{system}.xlsx")), source)?;
        let mut book = xlsx_to_workbook(source)?;
        let date1904 = system == 1904;
        assert_eq!(book.metadata.date1904, date1904);
        assert!(
            book.metadata.import_warnings.is_empty(),
            "{:?}",
            book.metadata.import_warnings
        );
        let sheet = &mut book.sheets[0];
        assert!(sheet.hidden_rows.is_empty());
        assert!(
            sheet
                .filter_mask(date1904)
                .hidden_rows()
                .eq([1, 4, 6, 9, 10])
        );
        let CellValue::Number(first) = sheet.cells[&CellRef::new(2, 1)].value else {
            panic!("Expected a serial date")
        };
        sheet.cells.get_mut(&CellRef::new(1, 1)).unwrap().value = CellValue::Number(first + 1.);
        sheet.cells.get_mut(&CellRef::new(3, 1)).unwrap().value = CellValue::Number(first + 29.);
        for (stage, expected) in [
            ("edited", vec![2, 3, 6, 8, 9]),
            ("regrouped", vec![3, 6, 7]),
        ] {
            if stage == "regrouped" {
                let rule = FilterRule::Values {
                    values: Default::default(),
                    blank: false,
                    dates: ["2024-02-01", "2025"]
                        .map(|v| DateGroup::parse(v).unwrap())
                        .into(),
                };
                book.sheets[0]
                    .auto_filter
                    .as_mut()
                    .unwrap()
                    .columns
                    .insert(1, rule);
            }
            let bytes = workbook_to_xlsx(&book)?;
            book = xlsx_to_workbook(&bytes)?;
            assert_eq!(book.metadata.date1904, date1904);
            let sheet = &book.sheets[0];
            assert!(sheet.hidden_rows.is_empty());
            let mask = sheet.filter_mask(date1904);
            assert!((2..=11).filter(|i| !mask.hidden(i - 1)).eq(expected));
            std::fs::write(output.join(format!("grouped-{system}-{stage}.xlsx")), bytes)?;
        }
    }
    Ok(())
}

fn rank_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::CellValue;
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    for (name, source, edited, threshold, initial, visible) in [
        (
            "ranked.xlsx",
            include_bytes!("fixtures/ranked.xlsx").as_slice(),
            "ranked-edited.xlsx",
            80.,
            vec![4, 5, 6],
            vec![3, 5],
        ),
        (
            "ranked-low.xlsx",
            include_bytes!("fixtures/ranked-low.xlsx").as_slice(),
            "ranked-bottom.xlsx",
            10.,
            vec![8, 9, 10],
            vec![8, 9, 10],
        ),
    ] {
        std::fs::write(output.join(name), source)?;
        let mut book = xlsx_to_workbook(source)?;
        assert!(book.metadata.import_warnings.is_empty());
        assert!(book.sheets[0].hidden_rows.is_empty());
        let mask = book.sheets[0].filter_mask(false);
        assert!((3..=10).filter(|r| !mask.hidden(r - 1)).eq(initial));
        book.sheets[0].set_cell(2, 2, CellValue::Number(80.));
        let bytes = workbook_to_xlsx(&book)?;
        book = xlsx_to_workbook(&bytes)?;
        assert!(book.sheets[0].hidden_rows.is_empty());
        let mask = book.sheets[0].filter_mask(false);
        assert_eq!(mask.rank_threshold(2), Some(threshold));
        assert!((3..=10).filter(|r| !mask.hidden(r - 1)).eq(visible));
        std::fs::write(output.join(edited), bytes)?;
    }
    Ok(())
}

fn filter_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, CellValue, SheetAxis};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/filtered.xlsx");
    std::fs::write(output.join("filtered.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    let sheet = &book.sheets[0];
    assert_eq!(
        sheet.hidden_rows.iter().copied().collect::<Vec<_>>(),
        [5, 10]
    );
    assert_eq!(
        sheet.filter_mask(false).hidden_rows().collect::<Vec<_>>(),
        [3, 4, 8]
    );
    let id = sheet.id;
    assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 1, 1)));
    assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Column, 2, 1)));
    book.sheets[0].set_cell(2, 2, CellValue::Text("Extra".into()));
    book.recalculate();
    let edited = workbook_to_xlsx(&book)?;
    std::fs::write(output.join("filtered-edited.xlsx"), &edited)?;
    let mut restored = xlsx_to_workbook(&edited)?;
    let sheet = &mut restored.sheets[0];
    assert_eq!(
        sheet.filter_mask(false).hidden_rows().collect::<Vec<_>>(),
        [4, 5, 9]
    );
    assert_eq!(
        sheet.hidden_rows.iter().copied().collect::<Vec<_>>(),
        [6, 11]
    );
    sheet.auto_filter = None;
    restored.recalculate();
    std::fs::write(
        output.join("filtered-cleared.xlsx"),
        workbook_to_xlsx(&restored)?,
    )?;
    Ok(())
}

fn visibility_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, SheetAxis, SheetEdit};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/visibility.xlsx");
    std::fs::write(output.join("visibility.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    let internal = book.sheets[2].id;
    assert!(book.apply_axis_edit(internal, AxisEdit::insert(SheetAxis::Row, 0, 1)));
    book.edit_sheet(book.sheets[3].id, SheetEdit::MoveTo(1))
        .map_err(|err| format!("{err:?}"))?;
    book.recalculate();
    std::fs::write(
        output.join("visibility-edited.xlsx"),
        workbook_to_xlsx(&book)?,
    )?;
    Ok(())
}

fn scoped_names_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, CellValue, SheetAxis, SheetEdit};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/scopes.xlsx");
    std::fs::write(output.join("scopes.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    let east = book.sheets[1].id;
    book.edit_sheet(east, SheetEdit::MoveTo(0))
        .map_err(|err| format!("{err:?}"))?;
    assert!(book.apply_axis_edit(east, AxisEdit::insert(SheetAxis::Row, 0, 1)));
    book.recalculate();
    let bytes = workbook_to_xlsx(&book)?;
    let mut restored = xlsx_to_workbook(&bytes)?;
    restored.recalculate();
    for model in [&book, &restored] {
        assert_eq!(model.named_ranges.len(), 4);
        for (index, row, col, expected) in
            [(0, 1, 1, 18.), (1, 0, 1, 5.), (1, 0, 2, 8.), (2, 0, 1, 72.)]
        {
            assert!(
                matches!(model.sheets[index].get_cell(row,col).unwrap().value, CellValue::Number(n) if n == expected)
            );
        }
    }
    std::fs::write(output.join("scopes-edited.xlsx"), bytes)?;
    Ok(())
}

fn print_fixture(
    output: &std::path::Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, CellRef, SheetAxis};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    std::fs::write(output.join(format!("{name}.xlsx")), bytes)?;
    let mut restored = xlsx_to_workbook(bytes)?;
    let id = restored.sheets[0].id;
    assert!(restored.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 1, 1)));
    assert!(restored.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Column, 1, 1)));
    restored.sheets.swap(0, 1);
    restored.recalculate();
    let bytes = workbook_to_xlsx(&restored)?;
    std::fs::write(output.join(format!("{name}-edited.xlsx")), &bytes)?;
    if name == "print-default" {
        for cell in restored.sheets[1].cells.values_mut() {
            cell.format.font_size = Some(12.);
        }
        std::fs::write(
            output.join("print-large-edited.xlsx"),
            workbook_to_xlsx(&restored)?,
        )?;
    }
    let roundtrip = xlsx_to_workbook(&bytes)?;
    let sheet = &roundtrip.sheets[1];
    assert_eq!(sheet.print_areas[0].start, CellRef::new(3, 2));
    assert_eq!(sheet.print_areas[0].end, CellRef::new(92, 4));
    assert_eq!(sheet.print_title_rows, Some([0, 0]));
    assert_eq!(sheet.print_title_columns, Some([0, 0]));
    assert!(sheet.hidden_rows.contains(&4) && sheet.hidden_columns.contains(&3));
    let pages = syntra_export::pdf::worksheet_pages(serde_json::to_value(&roundtrip)?, 1)?;
    assert_eq!(pages.matches("7123").count(), 1);
    assert_eq!(pages.matches("REPEAT").count(), 4);
    assert_eq!(pages.matches("LAST").count(), 1);
    for excluded in ["ID002", "OUTSIDE", "HIDDEN_COL", "AFTER"] {
        assert!(!pages.contains(excluded));
    }
    Ok(())
}

fn formula_fixtures(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/formula-errors.xlsx");
    std::fs::write(output.join("formula-errors.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    assert!(!book.recalculate().budget_exceeded);
    std::fs::write(
        output.join("formula-errors-saved.xlsx"),
        workbook_to_xlsx(&book)?,
    )?;
    let source = include_bytes!("fixtures/arrays.xlsx");
    std::fs::write(output.join("arrays.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    for stage in ["saved", "edited"] {
        if stage == "edited" {
            book.sheets[0].set_cell(1, 0, syntra_doc_engine::CellValue::Number(5.));
        }
        assert!(!book.recalculate().budget_exceeded);
        let bytes = workbook_to_xlsx(&book)?;
        book = xlsx_to_workbook(&bytes)?;
        std::fs::write(output.join(format!("arrays-{stage}.xlsx")), bytes)?;
    }
    for (system, source) in [
        (
            1900,
            include_bytes!("fixtures/functions-1900.xlsx").as_slice(),
        ),
        (
            1904,
            include_bytes!("fixtures/functions-1904.xlsx").as_slice(),
        ),
    ] {
        let name = format!("functions-{system}");
        std::fs::write(output.join(format!("{name}.xlsx")), source)?;
        let mut book = xlsx_to_workbook(source)?;
        for stage in ["recalculated", "edited"] {
            if stage == "edited" {
                book.sheets[0].set_cell(1, 0, syntra_doc_engine::CellValue::Number(12.));
            }
            assert!(!book.recalculate().budget_exceeded);
            let bytes = workbook_to_xlsx(&book)?;
            book = xlsx_to_workbook(&bytes)?;
            std::fs::write(output.join(format!("{name}-{stage}.xlsx")), bytes)?;
        }
    }
    Ok(())
}

fn linked_series_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{AxisEdit, CellValue, SheetAxis, SheetEdit};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    for (stem, source) in [
        (
            "linked-series",
            include_bytes!("fixtures/linked-series.xlsx").as_slice(),
        ),
        (
            "named-series",
            include_bytes!("fixtures/named-series.xlsx").as_slice(),
        ),
    ] {
        std::fs::write(output.join(format!("{stem}.xlsx")), source)?;
        let mut book = xlsx_to_workbook(source)?;
        let data = book.sheets[1].id;
        let places = book.sheets[2].id;
        let anchor = book.sheets[0].charts[0].anchor_start.clone();
        for id in [data, places] {
            assert!(book.apply_axis_edit(id, AxisEdit::insert(SheetAxis::Row, 2, 1)));
            assert!(book.apply_axis_edit(id, AxisEdit::delete(SheetAxis::Row, 4, 1)));
        }
        assert!(book.apply_axis_edit(data, AxisEdit::insert(SheetAxis::Column, 1, 1)));
        book.sheets[1].set_cell(0, 2, CellValue::Text("Revenue".into()));
        book.sheets[1].set_cell(2, 2, CellValue::Number(15.));
        book.sheets[1].set_cell(2, 3, CellValue::Number(8.));
        book.sheets[2].set_cell(2, 0, CellValue::Text("North".into()));
        book.edit_sheet(data, SheetEdit::Rename("Q2's Net".into()))
            .unwrap();
        book.edit_sheet(data, SheetEdit::MoveTo(2)).unwrap();
        let edited = workbook_to_xlsx(&book)?;
        let saved = xlsx_to_workbook(&edited)?;
        let report = &saved.sheets[0];
        assert_eq!(report.charts[0].anchor_start, anchor);
        let chart = saved.chart_data(report, &report.charts[0], 100_000)?.data;
        assert_eq!(chart.labels, ["East", "North", "West"]);
        assert_eq!(chart.datasets[0].values, [10., 15., 20.]);
        assert_eq!(chart.datasets[1].values, [1., 8., 2.]);
        std::fs::write(output.join(format!("{stem}-edited.xlsx")), edited)?;
    }
    for (stem, source) in [
        (
            "dynamic-series",
            include_bytes!("fixtures/dynamic-series.xlsx").as_slice(),
        ),
        (
            "index-series",
            include_bytes!("fixtures/index-series.xlsx").as_slice(),
        ),
    ] {
        std::fs::write(output.join(format!("{stem}.xlsx")), source)?;
        let mut book = xlsx_to_workbook(source)?;
        let inputs = book.sheets[1].id;
        let report = &book.sheets[0];
        assert_eq!(
            book.chart_data(report, &report.charts[0], 100)?
                .data
                .datasets[0]
                .values,
            [10., 20.]
        );
        assert!(book.apply_axis_edit(inputs, AxisEdit::insert(SheetAxis::Column, 1, 1)));
        book.sheets[1].set_cell(0, 2, CellValue::Text("Revenue".into()));
        book.sheets[1].set_cell(3, 2, CellValue::Number(17.));
        book.sheets[1].set_cell(2, 3, CellValue::Number(7.5));
        book.sheets[2].set_cell(2, 0, CellValue::Text("Central".into()));
        if stem == "index-series" {
            book.sheets[2].set_cell(3, 1, CellValue::Number(1.));
        }
        std::fs::write(
            output.join(format!("{stem}-edited.xlsx")),
            workbook_to_xlsx(&book)?,
        )?;
    }
    Ok(())
}

fn scatter_axes_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::{calc::CellValue, slides::SlideElement};
    use syntra_export::{pptx, xlsx};
    let sheet = include_bytes!("fixtures/scatter-axes.xlsx");
    let slides = include_bytes!("fixtures/scatter-axes.pptx");
    std::fs::write(output.join("scatter-axes.xlsx"), sheet)?;
    std::fs::write(output.join("scatter-axes.pptx"), slides)?;
    let mut book = xlsx::xlsx_to_workbook(sheet)?;
    book.sheets[1].set_cell(1, 2, CellValue::Number(4.));
    let mut deck = pptx::pptx_to_presentation(slides)?;
    let SlideElement::Chart(c) = &mut deck.slides[0].elements[0] else {
        panic!("scatter chart")
    };
    c.data.datasets[1].x_values.as_mut().unwrap()[0] = Some(4.);
    std::fs::write(
        output.join("scatter-axes-edited.xlsx"),
        xlsx::workbook_to_xlsx(&book)?,
    )?;
    std::fs::write(
        output.join("scatter-axes-edited.pptx"),
        pptx::presentation_to_pptx(&deck)?,
    )?;
    Ok(())
}

fn embedded_formula_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::{calc::CellValue, slides::SlideElement};
    use syntra_export::pptx;
    let bytes = include_bytes!("fixtures/embedded-formulas.pptx");
    let mut deck = pptx::pptx_to_presentation(bytes)?;
    std::fs::write(output.join("embedded-formulas.pptx"), bytes)?;
    std::fs::write(
        output.join("embedded-formulas-saved.pptx"),
        pptx::presentation_to_pptx(&deck)?,
    )?;
    let SlideElement::Chart(chart) = &mut deck.slides[0].elements[0] else {
        panic!()
    };
    chart.edit_workbook(|book| {
        book.sheets[0].set_cell(1, 1, CellValue::Number(1.));
        book.sheets[0].set_cell(7, 3, CellValue::Number(3.));
        book.sheets[0].set_cell(4, 4, CellValue::Text("Central".into()));
    })?;
    assert_eq!(chart.data.datasets[0].name, "Adjusted net");
    assert_eq!(chart.data.datasets[0].values, [9., 21., 12.]);
    std::fs::write(
        output.join("embedded-formulas-edited.pptx"),
        pptx::presentation_to_pptx(&deck)?,
    )?;
    Ok(())
}

fn label_positions_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::slides::SlideElement;
    use syntra_export::pptx;
    let bytes = include_bytes!("fixtures/label-positions.pptx");
    let mut deck = pptx::pptx_to_presentation(bytes)?;
    std::fs::write(output.join("label-positions.pptx"), bytes)?;
    for stage in ["saved", "edited"] {
        let SlideElement::Chart(chart) = &mut deck.slides[0].elements[0] else {
            panic!()
        };
        if stage == "edited" {
            let style = chart.data.presentation.as_mut().unwrap();
            style.horizontal = true;
            style.value_axis.reversed = true;
            style.labels.defaults.position = Some("inEnd".to_owned());
        }
        let bytes = pptx::presentation_to_pptx(&deck)?;
        std::fs::write(output.join(format!("label-positions-{stage}.pptx")), bytes)?;
    }
    Ok(())
}

fn filtered_pivot_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::{CellRef, CellValue};
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let source = include_bytes!("fixtures/report-pivots.xlsx");
    std::fs::write(output.join("report-pivots.xlsx"), source)?;
    let mut book = xlsx_to_workbook(source)?;
    let data = &mut book.sheets[0];
    data.set_cell(2, 1, CellValue::Number(30.));
    // Swap the first two distinct channels and extend all three source ranges.
    for col in 0..4 {
        let a = CellRef::new(1, col);
        let b = CellRef::new(4, col);
        let first = data.cells.remove(&a).unwrap();
        let second = data.cells.insert(b, first).unwrap();
        data.cells.insert(a, second);
    }
    for (col, value) in [
        CellValue::Text("North".into()),
        CellValue::Number(9.),
        CellValue::Text("Web".into()),
        CellValue::Text("Paid".into()),
    ]
    .into_iter()
    .enumerate()
    {
        data.set_cell(9, col as u32, value);
    }
    assert_eq!(book.pivot_tables.len(), 3);
    for i in 0..3 {
        book.pivot_tables[i].source_end.row = 9;
        book.refresh_pivot(book.pivot_tables[i].id)?;
    }
    let mut restored = xlsx_to_workbook(&workbook_to_xlsx(&book)?)?;
    for i in 0..3 {
        restored.refresh_pivot(restored.pivot_tables[i].id)?;
        assert_eq!(restored.pivot_tables[i].output_rows, 3);
    }
    std::fs::write(
        output.join("report-pivots-edited.xlsx"),
        workbook_to_xlsx(&restored)?,
    )?;
    Ok(())
}

fn spill_fixture(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::calc::CellValue;
    use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
    let src = include_bytes!("fixtures/spill.xlsx");
    std::fs::write(output.join("spill.xlsx"), src)?;
    let mut book = xlsx_to_workbook(src)?;
    for (stage, rows) in [("grown", 3), ("shrunk", 1), ("blocked", 5), ("restored", 5)] {
        book.sheets[0].set_cell(0, 0, CellValue::Number(rows as f64));
        if stage == "restored" {
            book.sheets[0].set_cell(5, 3, CellValue::Empty);
        }
        book.recalculate();
        let bytes = workbook_to_xlsx(&book)?;
        std::fs::write(output.join(format!("spill-{stage}.xlsx")), &bytes)?;
        book = xlsx_to_workbook(&bytes)?;
    }
    Ok(())
}

fn writer_grid(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::writer::Block;
    use syntra_export::docx::{docx_to_writer, writer_to_docx};
    let source = include_bytes!("fixtures/writer-grid.docx");
    std::fs::write(output.join("writer-grid.docx"), source)?;
    let mut doc = docx_to_writer(source)?;
    let Block::Table(table) = &mut doc.body[0] else {
        return Err("Missing table".into());
    };
    let Block::Paragraph(p) = &mut table.rows[3].cells[0].blocks[0] else {
        return Err("Missing edit target".into());
    };
    p.runs[0].text.push('!');
    std::fs::write(output.join("grid-edited.docx"), writer_to_docx(&doc)?)?;
    Ok(())
}

fn review_fixtures(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        review_changes,
    };
    use syntra_export::docx::{docx_to_writer, writer_to_docx};
    for (file, prefix, bytes) in [
        (
            "review-boundaries.docx",
            "boundaries",
            include_bytes!("fixtures/review-boundaries.docx").as_slice(),
        ),
        (
            "review-transitions.docx",
            "transitions",
            include_bytes!("fixtures/review-transitions.docx").as_slice(),
        ),
        (
            "review-edges.docx",
            "edges",
            include_bytes!("fixtures/review-edges.docx").as_slice(),
        ),
        (
            "review-mixed.docx",
            "review",
            include_bytes!("fixtures/review-mixed.docx").as_slice(),
        ),
    ] {
        std::fs::write(output.join(file), bytes)?;
        let doc = docx_to_writer(bytes)?;
        let base = serde_json::to_value(&doc)?;
        let marks = &doc.professional.revisions;
        let partial = if prefix != "review" {
            review_changes(
                &base,
                Some(
                    marks
                        .get(if prefix == "boundaries" { 4 } else { 0 })
                        .ok_or("Missing paragraph mark")?
                        .id,
                ),
                Accept,
            )?
        } else {
            let id = |text| {
                marks
                    .iter()
                    .find(|m| m.text == text)
                    .map(|m| m.id)
                    .ok_or("Missing revision")
            };
            let first = review_changes(&base, Some(id("+")?), Reject)?;
            review_changes(&first, Some(id("!")?), Accept)?
        };
        for (name, content) in [
            ("partial", partial),
            ("accepted", review_changes(&base, None, Accept)?),
            ("rejected", review_changes(&base, None, Reject)?),
            ("saved", base),
        ] {
            let bytes = writer_to_docx(&serde_json::from_value(content)?)?;
            std::fs::write(output.join(format!("{prefix}-{name}.docx")), bytes)?;
        }
    }
    Ok(())
}

fn transition_fixtures(output: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use syntra_doc_engine::slides::*;
    use syntra_export::pptx::{pptx_to_presentation, presentation_to_pptx};
    let source = include_bytes!("fixtures/transition-sounds.pptx");
    std::fs::write(output.join("transition-sounds.pptx"), source)?;
    let mut sounds = pptx_to_presentation(source)?;
    sounds.slides[0]
        .transition
        .as_mut()
        .unwrap()
        .advance_after_ms = Some(4500);
    let saved = presentation_to_pptx(&sounds)?;
    let copy = pptx_to_presentation(&saved)?;
    for (before, after) in sounds.slides.iter().zip(&copy.slides) {
        assert_eq!(before.transition, after.transition);
    }
    std::fs::write(output.join("transition-sounds-edited.pptx"), saved)?;
    let mut deck = Presentation::new("Slide change".into());
    deck.add_slide(SlideLayout::Blank);
    for (slide, color) in deck.slides.iter_mut().zip(["#EE1122", "#1133EE"]) {
        slide.background = Background::Solid(color.into());
        slide.add_shape(912., 0., 96., 1080., ShapeType::Rectangle);
        let SlideElement::Shape(bar) = &mut slide.elements[0] else {
            unreachable!()
        };
        bar.fill_color = Some("#FFFFFF".into());
    }
    let mut vertical = deck.clone();
    for slide in &mut vertical.slides {
        let SlideElement::Shape(bar) = &mut slide.elements[0] else {
            unreachable!()
        };
        (bar.x, bar.y, bar.width, bar.height) = (0., 492., 1920., 96.);
    }
    // Keep both slides identical across effects, then exercise re-import
    // and the actual export path used by the slideshow tests.
    let mut export = |name: &str, effect: TransitionEffect| -> TestResult {
        let deck = if name.ends_with("_u") || name.ends_with("_d") {
            &mut vertical
        } else {
            &mut deck
        };
        deck.slides[0].transition = (name == "timed_push").then(|| Transition {
            advance_on_click: false,
            advance_after_ms: Some(4000),
            ..Default::default()
        });
        deck.slides[1].transition = Some(Transition {
            effect,
            speed: Some(TransitionSpeed::Slow),
            duration_ms: Some(1600),
            ..Default::default()
        });
        let copy = pptx_to_presentation(&presentation_to_pptx(&deck)?)?;
        for (before, after) in deck.slides.iter().zip(&copy.slides) {
            assert_eq!(before.transition, after.transition);
        }
        std::fs::write(
            output.join(format!("{name}.pptx")),
            presentation_to_pptx(&copy)?,
        )?;
        Ok(())
    };
    for name in ["push", "timed_push"] {
        export(
            name,
            TransitionEffect::Push {
                dir: SideDirection::Left,
            },
        )?;
    }
    for (axis, orient) in [
        ("horz", Orientation::Horizontal),
        ("vert", Orientation::Vertical),
    ] {
        for (name, effect) in [
            ("blinds", TransitionEffect::Blinds { dir: orient }),
            ("checker", TransitionEffect::Checker { dir: orient }),
            ("comb", TransitionEffect::Comb { dir: orient }),
            ("randomBar", TransitionEffect::RandomBar { dir: orient }),
        ] {
            export(&format!("{name}_{axis}"), effect)?;
        }
        for (direction, dir) in [("in", InOut::In), ("out", InOut::Out)] {
            export(
                &format!("split_{axis}_{direction}"),
                TransitionEffect::Split { orient, dir },
            )?;
        }
    }
    for spokes in [1, 2, 3, 4, 8] {
        export(
            &format!("wheel_{spokes}"),
            TransitionEffect::Wheel { spokes },
        )?;
    }
    for (direction, dir) in [
        ("l", HorizontalDirection::Left),
        ("r", HorizontalDirection::Right),
    ] {
        export(&format!("flip_{direction}"), TransitionEffect::Flip { dir })?;
    }
    export(
        "fade",
        TransitionEffect::Fade {
            through_black: false,
        },
    )?;
    for (direction, dir) in [("in", InOut::In), ("out", InOut::Out)] {
        export(&format!("zoom_{direction}"), TransitionEffect::Zoom { dir })?;
    }
    export("newsflash", TransitionEffect::Newsflash)?;
    export(
        "push_r",
        TransitionEffect::Push {
            dir: SideDirection::Right,
        },
    )?;
    for (suffix, side) in [("l", SideDirection::Left), ("r", SideDirection::Right)] {
        let dir = EightDirection::Side(side);
        export(&format!("cover_{suffix}"), TransitionEffect::Cover { dir })?;
        export(&format!("pull_{suffix}"), TransitionEffect::Pull { dir })?;
    }
    for (suffix, side) in [("u", SideDirection::Up), ("d", SideDirection::Down)] {
        let dir = EightDirection::Side(side);
        export(
            &format!("push_{suffix}"),
            TransitionEffect::Push { dir: side },
        )?;
        export(
            &format!("wipe_{suffix}"),
            TransitionEffect::Wipe { dir: side },
        )?;
        export(&format!("cover_{suffix}"), TransitionEffect::Cover { dir })?;
        export(&format!("pull_{suffix}"), TransitionEffect::Pull { dir })?;
    }
    export("dissolve", TransitionEffect::Dissolve)?;
    export("random", TransitionEffect::Random)?;
    for (corner, dir) in [
        ("lu", CornerDirection::TopLeft),
        ("ru", CornerDirection::TopRight),
        ("ld", CornerDirection::BottomLeft),
        ("rd", CornerDirection::BottomRight),
    ] {
        export(
            &format!("strips_{corner}"),
            TransitionEffect::Strips { dir },
        )?;
    }
    export("wedge", TransitionEffect::Wedge)?;
    export("circle", TransitionEffect::Circle)?;
    export("diamond", TransitionEffect::Diamond)?;
    export("plus", TransitionEffect::Plus)?;

    let mut catalog = Presentation::new("Transition settings".into());
    catalog.slides[0].transition = Some(Transition {
        advance_after_ms: Some(0),
        advance_on_click: false,
        ..Default::default()
    });
    for key in Transition::EFFECTS {
        let effect = match key {
            "cover" => TransitionEffect::Cover {
                dir: EightDirection::Corner(CornerDirection::BottomRight),
            },
            "pull" => TransitionEffect::Pull {
                dir: EightDirection::Side(SideDirection::Down),
            },
            "wipe" => TransitionEffect::Wipe {
                dir: SideDirection::Up,
            },
            "fade" => TransitionEffect::Fade {
                through_black: true,
            },
            "wheel" => TransitionEffect::Wheel { spokes: 8 },
            "split" => TransitionEffect::Split {
                dir: InOut::In,
                orient: Orientation::Vertical,
            },
            "flip" => TransitionEffect::Flip {
                dir: HorizontalDirection::Right,
            },
            _ => Transition::preset(key).unwrap().effect,
        };
        catalog.add_slide(SlideLayout::Blank).transition = Some(Transition {
            effect,
            sound: None,
            duration_ms: Some(725),
            speed: Some(TransitionSpeed::Med),
            advance_on_click: false,
            advance_after_ms: Some(3900),
        });
    }
    let reopened = pptx_to_presentation(&presentation_to_pptx(&catalog)?)?;
    assert_eq!(catalog.slides.len(), reopened.slides.len());
    for (a, b) in catalog.slides.iter().zip(&reopened.slides) {
        assert_eq!(a.transition, b.transition);
    }
    std::fs::write(
        output.join("transitions.pptx"),
        presentation_to_pptx(&reopened)?,
    )?;
    Ok(())
}
