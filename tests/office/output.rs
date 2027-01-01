//! A regular test uses a disposable directory. The Office evidence runner
//! supplies a new root and collects each passing test's files separately.
use std::path::{Path, PathBuf};

pub type TestResult = Result<(), Box<dyn std::error::Error>>;

pub fn run(write: impl FnOnce(&Path) -> TestResult) -> TestResult {
    if let Some(parent) = std::env::var_os("SYNTRA_OFFICE_TEST_OUTPUT") {
        let current = std::thread::current();
        let test = current.name().ok_or("Missing libtest name")?;
        let path = PathBuf::from(parent).join(test.replace("::", "."));
        std::fs::create_dir(&path)?;
        write(&path)
    } else {
        let temp = tempfile::tempdir()?;
        write(temp.path())
    }
}
