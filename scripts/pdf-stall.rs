//! Browser stand-in for test-e2e.ps1 -PdfStall. No network or document parsing.
use std::{env, fs, path::PathBuf, process, thread, time::Duration};

fn main() {
    let path = env::args()
        .find_map(|arg| arg.strip_prefix("--print-to-pdf=").map(PathBuf::from))
        .expect("missing browser output");
    let instance = env::current_exe().unwrap().parent().unwrap().to_owned();
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(matches!(name, "document.pdf" | "replacement.pdf"));
    if !instance.join("before-output").exists() {
        // The renderer must discard even a complete-looking file plus receipt.
        let stale = b"%PDF-1.7\nstale\n%%EOF\n";
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, stale))
            .unwrap();
        eprintln!("{} bytes written to file {}", stale.len(), path.display());
    }
    fs::write(
        instance.join(format!("stall-{}", process::id())),
        path.to_str().unwrap(),
    )
    .unwrap();
    thread::sleep(Duration::from_secs(55));
}
