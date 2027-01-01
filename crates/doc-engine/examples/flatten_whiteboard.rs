//! Pipe a browser fixture through the actual layer merge before re-rendering it.
use syntra_doc_engine::Whiteboard;

fn main() -> serde_json::Result<()> {
    let mut board: Whiteboard = serde_json::from_reader(std::io::stdin().lock())?;
    board.flatten_layers();
    serde_json::to_writer(std::io::stdout().lock(), &board)
}
