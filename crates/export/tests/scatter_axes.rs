use syntra_doc_engine::{calc::CellValue, slides::SlideElement};
use syntra_export::{pdf, pptx, xlsx};

const SHEET: &[u8] = include_bytes!("fixtures/scatter-axes.xlsx");
const SLIDES: &[u8] = include_bytes!("fixtures/scatter-axes.pptx");

fn check_plot(model: serde_json::Value, kind: &str, second: f64) {
    let html = pdf::document_to_print_html(&model, kind).unwrap().html;
    let points: Vec<_> = html
        .split("<circle cx=\"")
        .skip(1)
        .map(|pt| {
            let (x, rest) = pt.split_once("\" cy=\"").unwrap();
            (
                x.parse::<f64>().unwrap(),
                rest.split('"').next().unwrap().parse::<f64>().unwrap(),
            )
        })
        .collect();
    assert_eq!(points.len(), 5, "{points:?}");
    let (x0, y0) = points[0];
    let (x2, y2) = points[2];
    assert!(x2 < x0 && y0 > y2, "{points:?}");
    for (&(x, y), (dx, dy)) in
        points
            .iter()
            .zip([(0., 0.), (4., 3.), (8., 6.), (second + 2., 2.), (2., 4.)])
    {
        assert!(((x - x0) / (x2 - x0) * 8. - dx).abs() < 1e-5, "{points:?}");
        assert!(((y - y0) / (y2 - y0) * 6. - dy).abs() < 1e-5, "{points:?}");
    }
}

#[test]
fn xlsx_scatter_follows_each_source_before_and_after_edit() {
    let mut book = xlsx::xlsx_to_workbook(SHEET).unwrap();
    check_plot(serde_json::json!(book), "calc", 10.);
    book.sheets[1].set_cell(1, 2, CellValue::Number(4.));
    check_plot(serde_json::json!(book), "calc", 4.);
    let saved = xlsx::xlsx_to_workbook(&xlsx::workbook_to_xlsx(&book).unwrap()).unwrap();
    check_plot(serde_json::json!(saved), "calc", 4.);
}

#[test]
fn pptx_scatter_preserves_pairs_and_sparse_positions_in_workbook() {
    let mut deck = pptx::pptx_to_presentation(SLIDES).unwrap();
    check_plot(serde_json::json!(deck), "slides", 10.);
    let SlideElement::Chart(c) = &mut deck.slides[0].elements[0] else {
        panic!()
    };
    c.data.datasets[1].x_values.as_mut().unwrap()[0] = Some(4.);
    let mut saved =
        pptx::pptx_to_presentation(&pptx::presentation_to_pptx(&deck).unwrap()).unwrap();
    check_plot(serde_json::json!(saved), "slides", 4.);
    let SlideElement::Chart(c) = &mut saved.slides[0].elements[0] else {
        panic!()
    };
    c.edit_workbook(|book| {
        for col in [0, 2] {
            book.sheets[0].set_cell(2, col, CellValue::Empty);
        }
    })
    .unwrap();
    let sparse = pptx::pptx_to_presentation(&pptx::presentation_to_pptx(&saved).unwrap()).unwrap();
    let SlideElement::Chart(c) = &sparse.slides[0].elements[0] else {
        panic!()
    };
    assert_eq!(
        c.data.datasets[0].x_values.as_ref().unwrap(),
        &[Some(-2.), None, Some(6.)]
    );
    assert_eq!(
        c.data.datasets[1].x_values.as_ref().unwrap(),
        &[Some(4.), None]
    );
    assert_eq!(
        pdf::document_to_print_html(&serde_json::json!(sparse), "slides")
            .unwrap()
            .html
            .matches("<circle cx=")
            .count(),
        3
    );
}
