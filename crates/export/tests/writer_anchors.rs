mod support;
use syntra_doc_engine::writer::{Block, PictureAnchor, PicturePosition, WriterDocument};
use syntra_export::{
    docx::{docx_to_writer, writer_to_docx},
    pdf::document_to_print_html,
};

const SOURCE: &[u8] = include_bytes!("fixtures/writer-anchors.docx");

fn anchors(doc: &WriterDocument) -> Vec<&PictureAnchor> {
    doc.body
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(p.runs.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|r| r.picture.as_ref()?.anchor.as_ref())
        .collect()
}

#[test]
fn image_relationship_order_does_not_depend_on_generated_picture_ids() {
    let save = |reverse: bool| {
        let mut doc = docx_to_writer(SOURCE).unwrap();
        let mut id = 0u128;
        for block in &mut doc.body {
            if let Block::Paragraph(p) = block {
                for picture in p.runs.iter_mut().filter_map(|run| run.picture.as_mut()) {
                    id += 1;
                    picture.image.id = uuid::Uuid::from_u128(if reverse { !id } else { id });
                }
            }
        }
        assert_eq!(id, 17);
        writer_to_docx(&doc).unwrap()
    };
    assert!(
        save(false) == save(true),
        "Model UUID order changed the DOCX package"
    );
}

#[test]
fn page_anchor_reference_simple_override_and_contour_survive_repeated_saves() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    assert_eq!(doc.find_replace("PaperTitle", "PaperTitle!"), 1);
    let expected = serde_json::to_value(anchors(&doc)).unwrap();
    for _ in 0..2 {
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        let a = anchors(&doc);
        assert_eq!(a.len(), 17);
        for (j, axis) in ["inside", "outside", "insideMargin", "outsideMargin"]
            .iter()
            .enumerate()
        {
            for frame in &a[9 + j * 2..11 + j * 2] {
                for placement in [&frame.horizontal, &frame.vertical] {
                    let (origin, align) = if j < 2 {
                        ("margin", *axis)
                    } else {
                        (*axis, "center")
                    };
                    assert_eq!(placement.origin, origin);
                    assert!(matches!(&placement.position, PicturePosition::Align(v) if v == align));
                }
            }
        }
        assert_eq!(serde_json::to_value(&a).unwrap(), expected);
        assert_eq!(a[0].vertical.origin, "page");
        assert_eq!(a[1].horizontal.origin, "margin");
        assert!(matches!(&a[1].vertical.position,PicturePosition::Align(v) if v=="bottom"));
        assert_eq!(a[2].simple, Some([1219200, 1143000]));
        assert!(matches!(
            &a[2].vertical.position,
            PicturePosition::Offset(1524000)
        ));
        for (i, mode) in [(4, "wrapTight"), (5, "wrapThrough")] {
            assert_eq!(a[i].wrap, mode);
            assert_eq!(a[i].wrap_side, "right");
            assert!(a[i].contour_edited);
            assert_eq!(
                a[i].contour,
                [[0, 0], [21600, 0], [10800, 21600], [0, 21600], [0, 0]]
            );
        }
        assert!(a[7].layer > a[8].layer && !a[7].behind && a[8].behind);
        let print = document_to_print_html(&serde_json::to_value(&doc).unwrap(), "writer").unwrap();
        assert_eq!(print.html.matches("shape-outside:polygon(").count(), 2);
        assert_eq!(print.html.matches(" data-page-anchor ").count(), 13);
        assert_eq!(print.html.matches("class=\"writer-sheet\"").count(), 16);
    }
}

#[test]
fn reject_malformed_anchor_points_and_excessive_or_flat_contours() {
    for (old, new) in [
        ("<wp:simplePos x=\"1219200\" y=\"1143000\"/>", ""),
        ("x=\"1219200\"", "x=\"-9999999999\""),
        ("<wp:start x=\"0\"", "<wp:lineTo x=\"0\""),
        ("<wp:lineTo x=\"21600\"", "<wp:start x=\"21600\""),
        (
            "<wp:lineTo x=\"10800\" y=\"21600\"/>\n<wp:lineTo x=\"0\" y=\"21600\"/>",
            "",
        ),
        (
            "</wp:wrapPolygon>",
            &format!(
                "{}</wp:wrapPolygon>",
                "<wp:lineTo x=\"1\" y=\"2\"/>".repeat(4096)
            ),
        ),
    ] {
        let err = docx_to_writer(&support::change(SOURCE, old, new)).unwrap_err();
        assert!(err.message.contains("picture"), "{err:?}");
    }
    let mut doc = docx_to_writer(SOURCE).unwrap();
    for block in &mut doc.body {
        if let Block::Paragraph(p) = block {
            for r in &mut p.runs {
                if let Some(a) = r
                    .picture
                    .as_mut()
                    .and_then(|v| v.anchor.as_mut())
                    .filter(|a| a.wrap == "wrapTight")
                {
                    a.contour = vec![[i32::MIN, i32::MIN], [0, 0], [i32::MAX, i32::MAX]];
                }
            }
        }
    }
    assert!(writer_to_docx(&doc).unwrap_err().contains("Degenerate"));
}

#[test]
fn wrapping_images_follow_physical_reflow_and_do_not_consume_field_slots() {
    use syntra_export::pdf::{PageProbe, render_pdf_layers};
    let mut doc = docx_to_writer(SOURCE).unwrap();
    doc.body.retain(|b| matches!(b, Block::Paragraph(p) if p.runs.iter().any(|r|
        r.picture.as_ref().and_then(|p| p.anchor.as_ref()).is_some_and(|a| a.wrap == "wrapSquare")
    )));
    assert_eq!(doc.body.len(), 1);
    let Block::Paragraph(p) = &mut doc.body[0] else {
        unreachable!()
    };
    let run = p.runs.iter_mut().find(|r| r.picture.is_some()).unwrap();
    run.link = None;
    let anchor = run.picture.as_mut().unwrap().anchor.as_mut().unwrap();
    anchor.horizontal.position = PicturePosition::Align("inside".into());
    anchor.wrap_side = "largest".into();
    doc.professional.first_section.page_number_start = Some(2);
    let content = serde_json::json!(doc);
    for (pages, error) in [
        (vec![0, 1, 1], None),
        (vec![0, 1, 0], Some("did not stabilize")),
        (vec![2], Some("outside its section")),
    ] {
        let mut pages = pages.into_iter();
        let mut layouts = Vec::new();
        let result = render_pdf_layers(
            &content,
            "writer",
            |_, _, count| {
                assert_eq!(count, 2);
                let first = PageProbe {
                    pages: 2,
                    ..Default::default()
                };
                Ok(vec![
                    first,
                    PageProbe {
                        page: pages.next().unwrap(),
                        ..first
                    },
                ]
                .into())
            },
            |html| {
                layouts.push(html.to_owned());
                Ok(vec![1])
            },
        );
        assert_eq!(pages.len(), 0);
        if let Some(error) = error {
            assert!(result.unwrap_err().contains(error));
            assert!(layouts.iter().all(|html| html.contains("writer.invalid")));
        } else {
            result.unwrap();
            assert_eq!(layouts.len(), 4);
            for (i, html) in layouts.iter().enumerate() {
                assert!(html.contains(PictureAnchor::sheet_style(i >= 2)));
                assert_eq!(html.contains("writer.invalid"), i < 3);
                assert_eq!(html.matches("<img ").count(), 1);
            }
        }
    }
}

#[test]
fn text_anchor_axes_follow_independently_unless_simple_position_overrides_them() {
    let doc = docx_to_writer(SOURCE).unwrap();
    let mut picture = doc
        .body
        .iter()
        .find_map(|b| {
            let Block::Paragraph(p) = b else { return None };
            p.runs
                .iter()
                .filter_map(|r| r.picture.as_deref())
                .find(|pic| pic.anchor.as_ref().is_some_and(|a| a.wrap == "wrapNone"))
        })
        .unwrap()
        .clone();
    let anchor = picture.anchor.as_mut().unwrap();
    anchor.simple = None;
    anchor.horizontal.origin = "character".into();
    anchor.horizontal.position = PicturePosition::Offset(76200);
    anchor.vertical.origin = "line".into();
    anchor.vertical.position = PicturePosition::Offset(-25400);
    assert!(!anchor.page_relative());
    let (style, _) = picture.styles().unwrap();
    assert!(style.contains("left:auto;margin-left:calc(0px + 8px)"));
    assert!(style.contains("top:auto;margin-top:calc(0px + -"));
    picture.anchor.as_mut().unwrap().horizontal.origin = "column".into();
    let (style, _) = picture.styles().unwrap();
    assert!(!style.contains("left:auto") && style.contains("top:auto"));
    let anchor = picture.anchor.as_mut().unwrap();
    anchor.horizontal.origin = "character".into();
    anchor.simple = Some([9525, 19050]);
    assert!(anchor.page_relative());
    let (style, _) = picture.styles().unwrap();
    assert!(!style.contains("left:auto") && !style.contains("top:auto"));
}

#[test]
fn measured_picture_layout_skips_plain_pages_and_never_returns_a_probe() {
    use syntra_export::pdf::print_with_page_anchors;
    let mut calls = 0;
    let plain = "<p>ordinary text</p>";
    let result = print_with_page_anchors(
        &docx_to_writer(SOURCE).unwrap(),
        plain,
        |_, _, _| unreachable!(),
        |layout| {
            calls += 1;
            assert_eq!(layout, plain);
            Ok(vec![1])
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(result.bytes, [1]);

    let doc = docx_to_writer(SOURCE).unwrap();
    let html = document_to_print_html(&serde_json::json!(doc), "writer")
        .unwrap()
        .html;
    let mut prints = vec![];
    let error = print_with_page_anchors(
        &doc,
        &html,
        |data, prefix, count| {
            assert_eq!(data, [2]);
            assert!(prefix.starts_with("https://writer.invalid/"));
            assert_eq!(count, 13);
            Ok(vec![syntra_export::pdf::PageProbe::default(); count - 1].into())
        },
        |page| {
            prints.push(page.to_owned());
            Ok(vec![2])
        },
    )
    .unwrap_err();
    assert!(error.contains("Incomplete"));
    assert_eq!(prints.len(), 1);
    assert_eq!(prints[0].matches("https://writer.invalid/").count(), 13);
}

#[test]
fn measured_picture_origins_follow_probe_ids_and_reject_ambiguous_links() {
    use lopdf::{Document, Object, dictionary};
    use syntra_export::pdf_import::writer_anchor_origins;
    let prefix = "https://writer.invalid/run/";
    let mut pdf = Document::with_version("1.5");
    let pages = pdf.new_object_id();
    let links = [("run/1?lines=0.6,1.0,1.8",80),("another/0",24),("body/source/0",40),("run/0",29)].map(|(suffix,x)| {
        Object::Dictionary(dictionary!{
            "Type"=>"Annot","Subtype"=>"Link",
            "Rect"=>vec![x.into(),100.into(),(x+12).into(),101.into()],
            "A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal(format!("https://writer.invalid/{suffix}"))}
        })
    });
    let page = pdf.add_object(dictionary! {
        "Type"=>"Page","Parent"=>pages,
        "MediaBox"=>vec![9.into(),0.into(),300.into(),500.into()],
        "Annots"=>links.to_vec()
    });
    pdf.objects.insert(
        pages,
        Object::Dictionary(dictionary! {
            "Type"=>"Pages", "Count"=>1, "Kids"=>vec![page.into()]
        }),
    );
    let catalog = pdf.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    pdf.trailer.set("Root", catalog);
    let mut bytes = vec![];
    pdf.save_to(&mut bytes).unwrap();
    let measured = writer_anchor_origins(&bytes, prefix, 2).unwrap();
    assert_eq!(measured.line_starts.len(), 1);
    assert_eq!(measured.line_starts[&1], [(0, 6), (1, 0), (1, 8)]);
    assert_eq!(
        measured
            .positions
            .into_iter()
            .map(|p| (p.page, p.x, p.y, p.width, p.height))
            .collect::<Vec<_>>(),
        [(0, 20., 399., 12., 1.), (0, 71., 399., 12., 1.)]
    );
    assert!(
        writer_anchor_origins(&bytes, prefix, 3)
            .unwrap_err()
            .contains("Missing")
    );
    assert!(
        writer_anchor_origins(&bytes, prefix, 1)
            .unwrap_err()
            .contains("index")
    );
    pdf.get_dictionary_mut(page).unwrap().set(
        "Annots",
        vec![
            links[0].clone(),
            links[0].clone(),
            links[2].clone(),
            links[2].clone(),
        ],
    );
    bytes.clear();
    pdf.save_to(&mut bytes).unwrap();
    let source = writer_anchor_origins(&bytes, "https://writer.invalid/body/", 1).unwrap();
    assert_eq!(source.positions[0].x, 31.);
    assert!(
        writer_anchor_origins(&bytes, prefix, 2)
            .unwrap_err()
            .contains("Repeated")
    );
}

#[test]
fn row_end_probe_uses_only_a_clipped_continuation_on_the_next_page() {
    use lopdf::{Document, Object, dictionary};
    use syntra_export::pdf_import::writer_anchor_origins;
    let prefix = "https://writer.invalid/run/";
    let measure = |suffix: &str, second_top: f32, height: f32| {
        let mut pdf = Document::with_version("1.5");
        let pages = pdf.new_object_id();
        let kids = [40.5, second_top].map(|top| {
            let uri = Object::string_literal(format!("{prefix}{suffix}0"));
            let link = dictionary! {
                "Type"=>"Annot","Subtype"=>"Link",
                "Rect"=>vec![36.into(),(top-height).into(),37.into(),top.into()],
                "A"=>dictionary!{"S"=>"URI","URI"=>uri}
            };
            Object::Reference(pdf.add_object(dictionary! {
                "Type"=>"Page","Parent"=>pages,
                "MediaBox"=>vec![0.into(),0.into(),432.into(),360.into()],
                "Annots"=>vec![Object::Dictionary(link)]
            }))
        });
        pdf.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type"=>"Pages","Count"=>2,"Kids"=>kids.to_vec()
            }),
        );
        let catalog = pdf.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
        pdf.trailer.set("Root", catalog);
        let mut bytes = vec![];
        pdf.save_to(&mut bytes).unwrap();
        writer_anchor_origins(&bytes, prefix, 1)
    };
    let end = measure("end/", 324., 0.5).unwrap().positions[0];
    assert_eq!((end.page, end.y, end.height), (1, 36., 0.5));
    for result in [
        measure("", 324., 0.5),
        measure("end/", 40.5, 0.5),
        measure("end/", 324., 1.),
    ] {
        assert!(result.unwrap_err().contains("Repeated"));
    }
}
