//! Run alone in a fresh process so the high-water mark belongs to this fixture.
use syntra_doc_engine::{
    DrawElement, Whiteboard,
    whiteboard::{DrawPath, Point},
};
use uuid::Uuid;

#[path = "../../../tests/benchmark/process_metrics.rs"]
mod process_metrics;

#[test]
#[ignore = "opt-in peak working set measurement"]
fn merge_large_layers() {
    const LAYERS: usize = 256;
    const POINTS: usize = 16_384;
    let mut board = Whiteboard::new("Large drawing".into());
    board.canvas_width = 8192.;
    board.canvas_height = 4096.;
    board.layers.clear();
    for i in 0..LAYERS {
        let layer = board.add_layer(i.to_string());
        if i % 8 == 7 {
            layer.opacity = 0.5;
        }
        layer.elements.push(DrawElement::Path(DrawPath {
            id: Uuid::from_u128(i as u128 + 1),
            points: (0..POINTS)
                .map(|j| Point::new((j % 8192) as f32, ((i * 16 + j / 8192) % 4096) as f32))
                .collect(),
            stroke_color: "#000000".into(),
            stroke_width: 1.,
            fill_color: None,
            closed: false,
        }));
    }
    let buffers = |board: &Whiteboard| {
        board
            .layers
            .iter()
            .flat_map(|l| &l.elements)
            .map(|item| {
                let DrawElement::Path(path) = item else {
                    unreachable!()
                };
                (path.id, path.points.as_ptr(), path.points.len())
            })
            .collect::<Vec<_>>()
    };
    let original = buffers(&board);
    let before = process_metrics::peak_rss_bytes();
    board.flatten_layers();
    let after = process_metrics::peak_rss_bytes();
    assert_eq!(board.layers.len(), LAYERS / 4);
    assert_eq!(buffers(&board), original);
    println!(
        "{}",
        serde_json::json!({
            "layers": LAYERS, "merged_layers": board.layers.len(), "points": POINTS * LAYERS,
            "peak_before_bytes": before, "peak_after_bytes": after,
        })
    );
}
