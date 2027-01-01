//! Real browser capacity probe. The HTTP worker limit is independently
//! exercised by pdf-deadline.api.spec.ts. No artificial waits in the printer.
use std::{fs, path::PathBuf, sync::Barrier};
use syntra_doc_engine::WriterDocument;
use syntra_server::services::pdf_renderer;

#[test]
#[ignore = "needs Chrome, an empty SYNTRA_OFFICE_OUTPUT subdirectory and inspect-pdf-exit.py"]
fn concurrent_browser_permits() {
    const WORKERS: usize = 12;
    const JOBS: usize = 8;
    let root = PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    fs::create_dir(&root).unwrap();
    fs::write(root.join("capacity.pid"), std::process::id().to_string()).unwrap();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(fs::File::create(root.join("server.stdout.log")).unwrap())
        .init();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let gate = Barrier::new(WORKERS);
    std::thread::scope(|scope| {
        for worker in 0..WORKERS {
            let (root, gate, runtime) = (&root, &gate, &runtime);
            scope.spawn(move || {
                let _entered = runtime.enter();
                gate.wait();
                for round in 0..JOBS {
                    let ticket = format!("Print{:03}", round * WORKERS + worker);
                    let _span = tracing::info_span!("probe", %ticket).entered();
                    let mut document = WriterDocument::new(ticket.clone());
                    document.add_paragraph(&ticket);
                    let result = pdf_renderer::render(&serde_json::json!(document), "writer");
                    match result {
                        Ok(bytes) => fs::write(root.join(format!("{ticket}.pdf")), bytes).unwrap(),
                        Err(error) => {
                            fs::write(root.join(format!("{ticket}.error")), error).unwrap()
                        }
                    }
                }
            });
        }
    });
    drop(runtime);
    for id in 0..WORKERS * JOBS {
        assert!(
            root.join(format!("Print{id:03}.pdf")).is_file(),
            "Print{id:03} failed"
        );
    }
}
