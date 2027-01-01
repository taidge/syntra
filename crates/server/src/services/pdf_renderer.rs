//! Sandboxed browser printing of self-contained, application-generated HTML.
//! This never navigates to a user URL or grants access to arbitrary local files.

use base64::{engine::general_purpose::STANDARD, write::EncoderWriter};
use std::{
    ffi::OsString,
    fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_HTML_BYTES: usize = 64 * 1024 * 1024;
const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
const BROWSER_FAILURE: &str =
    "PDF renderer failed. Check the browser installation and sandbox support on the server.";
pub(crate) const PRINT_TIMEOUT: Duration = Duration::from_secs(35);

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(name))
        .find(|path| path.is_file())
}

fn browser_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("SYNTRA_PDF_BROWSER") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path).ok_or_else(|| {
            "SYNTRA_PDF_BROWSER must name an installed Chrome, Chromium or Edge executable".into()
        });
    }
    let names = if cfg!(windows) {
        vec!["chrome.exe", "msedge.exe", "chromium.exe"]
    } else {
        vec![
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "microsoft-edge",
        ]
    };
    for name in names {
        if let Some(path) = on_path(name) {
            return Ok(path);
        }
    }
    for path in [
        "C:/Program Files/Google/Chrome/Application/chrome.exe",
        "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
        "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
        "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    ] {
        if Path::new(path).is_file() {
            return Ok(path.into());
        }
    }
    // Playwright's installed browser is useful in CI and developer installs.
    // Reading these standard locations does not redirect any cache or temp path.
    let mut roots = Vec::new();
    if let Some(path) = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH").filter(|path| path != "0") {
        roots.push(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(path).join("ms-playwright"));
    }
    if let Some(path) = std::env::var_os("XDG_CACHE_HOME") {
        roots.push(PathBuf::from(path).join("ms-playwright"));
    }
    if let Some(path) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(path).join(".cache/ms-playwright"));
    }
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut versions = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.strip_prefix("chromium-")?
                    .parse::<u32>()
                    .ok()
                    .map(|version| (version, entry.path()))
            })
            .collect::<Vec<_>>();
        versions.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        for (_, directory) in versions {
            for relative in [
                "chrome-win/chrome.exe",
                "chrome-win64/chrome.exe",
                "chrome-linux/chrome",
                "chrome-linux64/chrome",
                "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
            ] {
                let path = directory.join(relative);
                if path.is_file() {
                    return Ok(path);
                }
            }
        }
    }
    Err("PDF export requires Chrome, Chromium or Edge on the server. Install a supported browser or set SYNTRA_PDF_BROWSER to its executable.".into())
}

fn bundled_font(html: &str) -> io::Result<Option<fs::File>> {
    let root = std::env::var_os("SYNTRA_STATIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| "static".into());
    layout_font(&root.join("assets/pdf-vendor"), html)
}

fn layout_font(directory: &Path, html: &str) -> io::Result<Option<fs::File>> {
    // The print serializers emit non-ASCII text literally, even in @page
    // content. Check the whole layout before adding the hidden probe. The
    // compact font has every source glyph below U+3000 plus the probe.
    if !html.chars().any(|c| c >= '\u{3000}') {
        match fs::File::open(directory.join("syntra-compact.ttf")) {
            Ok(font) => return Ok(Some(font)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    match fs::File::open(directory.join("syntra-cjk.ttf")) {
        Ok(font) => Ok(Some(font)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

// The invisible body glyph forces Chrome to load the font even when the only
// visible CJK text is in an @page margin box. Keep the data-only CSP intact.
const HEAD_END: &str = "</head><body>";
const FONT_PREFIX: &str =
    "<style>@font-face{font-family:'Office CJK';src:url(data:font/ttf;base64,";
const FONT_SUFFIX: &str = ");font-weight:100 900;font-style:normal;}</style>";
const FONT_PROBE: &str = "<span aria-hidden=\"true\" style=\"position:fixed;opacity:0;pointer-events:none;font-family:'Office CJK';font-size:1px\">文</span>";

fn write_layout(mut out: impl Write, html: &str, font: Option<fs::File>) -> io::Result<()> {
    if let Some(font) = font {
        let size = font.metadata()?.len();
        let available = MAX_HTML_BYTES
            .saturating_sub(html.len() + FONT_PREFIX.len() + FONT_SUFFIX.len() + FONT_PROBE.len());
        if !(1..=32 * 1024 * 1024).contains(&size) || size.div_ceil(3) * 4 > available as u64 {
            return Err(io::Error::other(
                "Embedded PDF font is empty or exceeds the rendering budget",
            ));
        }
        let (head, body) = html
            .split_once(HEAD_END)
            .ok_or_else(|| io::Error::other("Missing print layout body"))?;
        write!(out, "{head}{FONT_PREFIX}")?;
        let mut encoder = EncoderWriter::new(&mut out, &STANDARD);
        if io::copy(&mut font.take(size + 1), &mut encoder)? != size {
            return Err(io::Error::other("Font size changed during PDF export"));
        }
        encoder.finish()?;
        drop(encoder);
        write!(out, "{FONT_SUFFIX}{HEAD_END}{FONT_PROBE}{body}")?;
    } else {
        out.write_all(html.as_bytes())?;
    }
    out.flush()
}

fn diagnostic(path: &Path) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else {
        return String::new();
    };
    let _ = file.seek(SeekFrom::End(-8192));
    let mut bytes = Vec::new();
    let _ = file.take(8192).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

/// One budget covers all pagination probes, the final print and at most one
/// replacement of a browser stuck shutting down. Never use its output.
struct PrintJob {
    deadline: Instant,
    exit_grace: Option<Duration>,
}

pub fn render(content: &serde_json::Value, kind: &str) -> Result<Vec<u8>, String> {
    render_until(content, kind, Instant::now() + PRINT_TIMEOUT, None)
}

pub(crate) enum WriterOutput {
    Html,
    NotePreview,
}

pub(crate) fn writer_layout_until(
    doc: syntra_doc_engine::WriterDocument,
    output: WriterOutput,
    deadline: Instant,
    request_id: Option<uuid::Uuid>,
) -> Result<Vec<u8>, String> {
    use syntra_doc_engine::writer::{ReviewDecision, reviewed_document};
    let _span =
        request_id.map(|id| tracing::info_span!("writer_layout", request_id = %id).entered());
    let mut job = PrintJob::new(deadline);
    let print = |page: &str| {
        let path = browser_path()?;
        job.print(page, |url, output| {
            print_command(Command::new(&path), url, output)
        })
    };
    match output {
        WriterOutput::Html => syntra_export::writer_to_html(doc, ReviewDecision::Accept, print)
            .map(String::into_bytes),
        WriterOutput::NotePreview => {
            let doc = reviewed_document(doc, ReviewDecision::Accept)?;
            let values = syntra_export::pdf::note_preview(
                &doc,
                syntra_export::pdf_import::writer_anchor_origins,
                print,
            )?;
            serde_json::to_vec(&syntra_core::dto::ApiResponse::ok(values))
                .map_err(|e| e.to_string())
        }
    }
}

pub(crate) fn render_until(
    content: &serde_json::Value,
    kind: &str,
    deadline: Instant,
    request_id: Option<uuid::Uuid>,
) -> Result<Vec<u8>, String> {
    let _span = request_id.map(|id| tracing::info_span!("pdf_export", request_id = %id).entered());
    if Instant::now() >= deadline {
        return Err("PDF rendering timed out before layout".into());
    }
    let path = browser_path()?;
    let mut job = PrintJob::new(deadline);
    let bytes = syntra_export::pdf::print_pdf(
        content,
        kind,
        syntra_export::pdf_import::writer_anchor_origins,
        |page| {
            job.print(page, |url, output| {
                print_command(Command::new(&path), url, output)
            })
        },
    )?;
    if Instant::now() >= deadline {
        return Err("PDF rendering timed out while assembling document".into());
    }
    Ok(bytes)
}

fn print_command(mut command: Command, file_url: &reqwest::Url, output: &Path) -> Command {
    let mut print_argument = OsString::from("--print-to-pdf=");
    print_argument.push(output.as_os_str());
    let mut profile_argument = OsString::from("--user-data-dir=");
    profile_argument.push(output.with_extension("profile"));
    command
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--no-pdf-header-footer",
            "--print-background",
            "--force-color-profile=srgb",
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--timeout=25000",
            "--virtual-time-budget=3000",
        ])
        .arg(print_argument)
        .arg(profile_argument)
        .arg(file_url.as_str());
    command
}

// Windows can publish the final exit code well before the process handle
// signals. A receipt alone or STILL_ACTIVE is never a successful print.
#[cfg(windows)]
fn process_exit_code(child: &std::process::Child) -> Option<u32> {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetExitCodeProcess(process: RawHandle, code: *mut u32) -> i32;
    }
    let mut code = 0;
    // SAFETY: child owns the open process handle throughout the synchronous
    // query and code is writable DWORD storage. No handle is transferred.
    let ok = unsafe { GetExitCodeProcess(child.as_raw_handle(), &mut code) };
    (ok != 0).then_some(code)
}

// Track the first final status independently of the availability of a
// cleanup worker. A failed query gives no evidence about the exit code.
#[derive(Default)]
struct ExitProbe {
    still_active: u32,
    query_errors: u32,
    longest_query_ms: u64,
    first_status_ms: Option<u64>,
}

#[cfg(any(windows, test))]
impl ExitProbe {
    fn record(&mut self, start: u64, end: u64, result: Option<u32>) -> Option<u32> {
        self.longest_query_ms = self.longest_query_ms.max(end - start);
        match result {
            None => self.query_errors += 1,
            Some(259) => self.still_active += 1,
            Some(code) => {
                self.first_status_ms.get_or_insert(end);
                return Some(code);
            }
        }
        None
    }
}

mod pool;
use pool::{BrowserPool, BrowserSlot};
static BROWSERS: BrowserPool = BrowserPool::new();

impl BrowserSlot {
    fn clean(self, workspace: Arc<tempfile::TempDir>) {
        self.clean_with(workspace, std::thread::sleep);
    }

    fn clean_with(self, workspace: Arc<tempfile::TempDir>, mut pause: impl FnMut(Duration)) {
        // A restart shares the input directory. Only the last owner removes
        // it, still holding a permit through any transient Windows file locks.
        let Some(directory) = Arc::into_inner(workspace) else {
            return;
        };
        let started = Instant::now();
        let path = directory.keep();
        let mut retries = 0u32;
        let removed = loop {
            match fs::remove_dir_all(&path) {
                Ok(()) => break true,
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        && matches!(path.try_exists(), Ok(false)) =>
                {
                    break true;
                }
                // A closing Chrome profile can still contain locked files or
                // gain a final file while being removed. Bound the retry cost.
                Err(e)
                    if cfg!(windows)
                        && retries < 6
                        && matches!(e.raw_os_error(), Some(32 | 33 | 145)) =>
                {
                    pause(Duration::from_millis(20 << retries));
                    retries += 1;
                }
                Err(error) => {
                    tracing::warn!(slot_id = self.id, %error, "Could not remove PDF workspace");
                    break false;
                }
            }
        };
        tracing::debug!(
            slot_id = self.id,
            cleanup_ms = started.elapsed().as_millis() as u64,
            retries,
            removed,
            "PDF workspace cleanup"
        );
    }

    fn defer(
        self,
        runtime: tokio::runtime::Handle,
        workspace: Arc<tempfile::TempDir>,
        wait: impl FnOnce() + Send + 'static,
    ) {
        let span = tracing::Span::current();
        runtime.spawn_blocking(move || {
            span.in_scope(|| {
                wait();
                self.clean(workspace);
            });
        });
    }

    fn reap(
        self,
        pending: bool,
        directory: Arc<tempfile::TempDir>,
        wait: impl FnOnce(bool) -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        if pending && let Ok(runtime) = tokio::runtime::Handle::try_current() {
            self.defer(runtime, directory, move || {
                if let Err(error) = wait(true) {
                    tracing::warn!(%error, "PDF browser cleanup failed");
                }
            });
            return Ok(());
        }
        let result = wait(false);
        self.clean(directory);
        result
    }
}

enum BrowserExit {
    Printed(Vec<u8>),
    Restart(Arc<tempfile::TempDir>),
}

impl PrintJob {
    fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            exit_grace: Some(Duration::from_secs(3)),
        }
    }

    fn print(
        &mut self,
        html: &str,
        mut browser: impl FnMut(&reqwest::Url, &Path) -> Command,
    ) -> Result<Vec<u8>, String> {
        if Instant::now() >= self.deadline {
            return Err("PDF rendering timed out before PDF output".into());
        }
        if html.len() > MAX_HTML_BYTES {
            return Err("Printable document exceeds the PDF rendering budget".into());
        }
        let preparing = Instant::now();
        let mut directory = tempfile::Builder::new()
            .prefix("syntra-pdf-")
            .tempdir()
            .map(Arc::new)
            .map_err(|error| format!("Could not create PDF workspace: {error}"))?;
        let input = directory.path().join("document.html");
        fs::File::create(&input)
            .and_then(|file| {
                write_layout(
                    BufWriter::with_capacity(65536, file),
                    html,
                    bundled_font(html)?,
                )
            })
            .map_err(|error| format!("Could not prepare PDF document: {error}"))?;
        let file_url =
            reqwest::Url::from_file_path(&input).map_err(|_| "Invalid PDF workspace path")?;
        let mut output = directory.path().join("document.pdf");
        let mut prepare_ms = preparing.elapsed().as_millis() as u64;
        let bytes = loop {
            let command = browser(&file_url, &output);
            match self.run_browser(command, &output, prepare_ms, directory)? {
                BrowserExit::Printed(bytes) => break bytes,
                BrowserExit::Restart(workspace) => {
                    directory = workspace;
                    self.exit_grace = None;
                    prepare_ms = 0; // Same input, fresh log, profile and output.
                    output = directory.path().join("replacement.pdf");
                }
            }
        };
        if Instant::now() >= self.deadline {
            return Err("PDF rendering timed out while collecting output".into());
        }
        Ok(bytes)
    }

    fn read_output(output: &Path) -> Result<Vec<u8>, String> {
        let file = fs::File::open(output).map_err(|_| {
            tracing::warn!(diagnostic = %diagnostic(&output.with_extension("log")), "PDF browser produced no document");
            "PDF renderer did not produce a document".to_owned()
        });
        file.and_then(read_pdf)
    }

    fn run_browser(
        &self,
        mut command: Command,
        output: &Path,
        prepare_ms: u64,
        directory: Arc<tempfile::TempDir>,
    ) -> Result<BrowserExit, String> {
        let log_path = output.with_extension("log");
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log_path).map_err(|error| error.to_string())?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let queued = Instant::now();
        let slot = BROWSERS.reserve(self.deadline)?;
        let slot_id = slot.id;
        let started = Instant::now();
        let capacity_ms = started.duration_since(queued).as_millis() as u64;
        let timeout = self
            .deadline
            .checked_duration_since(started)
            .filter(|d| !d.is_zero())
            .ok_or("PDF rendering timed out before PDF output")?;
        let mut child = command
            .spawn()
            .map_err(|error| format!("Could not start PDF renderer: {error}"))?;
        let elapsed_ms = move || started.elapsed().as_millis() as u64;
        let spawn_ms = elapsed_ms();
        let mut first_output_ms = None;
        let mut previous_ms = spawn_ms;
        let mut longest_poll_ms = 0;
        let mut written_at: Option<Instant> = None;
        let probe = ExitProbe::default();
        #[cfg(windows)]
        let mut probe = probe;
        let since_start = move |t: Instant| t.duration_since(started).as_millis() as u64;
        loop {
            let status = child.try_wait();
            if first_output_ms.is_none() && fs::metadata(output).is_ok_and(|m| m.len() > 0) {
                first_output_ms = Some(elapsed_ms());
            }
            let poll_ms = elapsed_ms();
            longest_poll_ms = longest_poll_ms.max(poll_ms - previous_ms);
            previous_ms = poll_ms;
            if let Ok(Some(status)) = status {
                let exited_ok = status.success();
                let (slot, _) = slot.after_status(exited_ok);
                tracing::info!(
                    prepare_ms,
                    capacity_ms,
                    spawn_ms,
                    first_output_ms,
                    longest_poll_ms,
                    slot_id,
                    browser_pid = child.id(),
                    still_active = probe.still_active,
                    query_errors = probe.query_errors,
                    longest_query_ms = probe.longest_query_ms,
                    first_status_ms = probe.first_status_ms,
                    receipt_ms = written_at.map(since_start),
                    exit_ms = poll_ms,
                    exited_ok,
                    "PDF browser exited"
                );
                let result = if !exited_ok {
                    tracing::warn!(diagnostic = %diagnostic(&log_path), "PDF browser exited unsuccessfully");
                    Err(BROWSER_FAILURE.into())
                } else if Instant::now() >= self.deadline {
                    Err("PDF rendering timed out waiting for browser exit".into())
                } else {
                    Self::read_output(output)
                };
                if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                    slot.defer(runtime, directory, || {});
                } else {
                    slot.clean(directory);
                }
                return result.map(BrowserExit::Printed);
            }
            // Chromium emits this receipt after writing the complete file.
            // It is only a signal to start measuring the shutdown delay. It
            // cannot prove page load or print success. Unknown formats retain
            // the ordinary deadline and exit-status checks.
            // Keep observing the replacement too. Only the first confirmed
            // stall can consume the document's single restart allowance.
            if first_output_ms.is_some()
                && written_at.is_none()
                && write_confirmed(output, &log_path)
            {
                written_at = Some(Instant::now());
            }
            #[cfg(windows)]
            if let Ok(None) = status
                && let Some(written) = written_at
                && let Some(code) = {
                    let before = elapsed_ms();
                    let result = process_exit_code(&child);
                    probe.record(before, elapsed_ms(), result)
                }
                && let Ok(runtime) = tokio::runtime::Handle::try_current()
            {
                let published_ms = elapsed_ms();
                let (slot, transferred) = slot.after_status(code == 0);
                let retired_ms = transferred.then(elapsed_ms);
                // Finish reading before handing off the last workspace owner.
                // A fast reaper must not leave profile removal to the request.
                let result = if code == 0 {
                    Self::read_output(output)
                } else {
                    Err(BROWSER_FAILURE.into())
                };
                slot.defer(runtime, directory, move || {
                    let wait_start_ms = elapsed_ms();
                    let final_status = child.wait();
                    let exit_ms = elapsed_ms();
                    tracing::info!(
                        prepare_ms,
                        capacity_ms,
                        spawn_ms,
                        first_output_ms,
                        longest_poll_ms,
                        slot_id,
                        browser_pid = child.id(),
                        still_active = probe.still_active,
                        query_errors = probe.query_errors,
                        longest_query_ms = probe.longest_query_ms,
                        first_status_ms = probe.first_status_ms,
                        receipt_ms = since_start(written),
                        published_ms,
                        published_code = code,
                        retired_ms,
                        wait_start_ms,
                        exit_ms,
                        deferred = true,
                        "PDF browser exited"
                    );
                    if !matches!(final_status, Ok(s) if s.code().map(|n| n as u32) == Some(code)) {
                        tracing::warn!(?final_status, code, "PDF browser exit status mismatch");
                    }
                });
                return result.map(BrowserExit::Printed);
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let restart = written_at
                .zip(self.exit_grace)
                .is_some_and(|(at, grace)| at.elapsed() >= grace && remaining >= grace)
                && BROWSERS.has_spare();
            if status.is_ok() && !remaining.is_zero() && !restart {
                std::thread::sleep(Duration::from_millis(50).min(remaining));
                continue;
            }

            // Reading the receipt can itself block. Timestamp the actual
            // termination request and separate it from waiting for exit.
            let stop_ms = elapsed_ms();
            let killed = child.kill();
            let kill_return_ms = elapsed_ms();
            let kill_ok = killed.is_ok();
            let pending = !matches!(child.try_wait(), Ok(Some(_)));
            let bytes = fs::metadata(output).map_or(0, |m| m.len());
            let phase = if bytes == 0 {
                "before PDF output"
            } else if has_pdf_trailer(output, bytes) {
                "after PDF trailer while waiting for browser exit"
            } else {
                "during PDF output"
            };
            let deadline = self.deadline;
            let restart = restart && status.is_ok() && kill_ok;
            let retry = restart.then(|| Arc::clone(&directory));
            slot.reap(pending, directory, move |deferred| {
                let wait_start_ms = elapsed_ms();
                child
                    .wait()
                    .map_err(|error| format!("Could not reap PDF browser: {error}"))?;
                let exit_ms = elapsed_ms();
                tracing::warn!(
                    prepare_ms,
                    capacity_ms,
                    spawn_ms,
                    first_output_ms,
                    bytes,
                    phase,
                    longest_poll_ms,
                    timeout_ms = timeout.as_millis() as u64,
                    slot_id,
                    browser_pid = child.id(),
                    still_active = probe.still_active,
                    query_errors = probe.query_errors,
                    longest_query_ms = probe.longest_query_ms,
                    first_status_ms = probe.first_status_ms,
                    stop_ms,
                    kill_return_ms,
                    kill_ok,
                    pending,
                    wait_start_ms,
                    exit_ms,
                    deferred,
                    restart = restart && (deferred || Instant::now() < deadline),
                    receipt_ms = written_at.map(since_start),
                    "PDF browser stopped"
                );
                Ok(())
            })?;
            if let Err(error) = status {
                return Err(format!("PDF renderer process failed: {error}"));
            }
            if let Some(workspace) = retry
                && Instant::now() < deadline
            {
                return Ok(BrowserExit::Restart(workspace));
            }
            return Err(format!("PDF rendering timed out {phase}"));
        }
    }
}

fn write_confirmed(output: &Path, log: &Path) -> bool {
    let Ok(meta) = fs::metadata(output) else {
        return false;
    };
    let bytes = meta.len();
    if !(1..=MAX_PDF_BYTES).contains(&bytes) {
        return false;
    }
    let expected = format!("{bytes} bytes written to file {}", output.display());
    diagnostic(log).lines().any(|line| line == expected) && has_pdf_trailer(output, bytes)
}

fn has_pdf_trailer(path: &Path, bytes: u64) -> bool {
    use std::io::{Seek, SeekFrom};
    let mut tail = [0; 64];
    let len = bytes.min(tail.len() as u64) as usize;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    file.seek(SeekFrom::Start(bytes - len as u64)).is_ok()
        && file.read_exact(&mut tail[..len]).is_ok()
        && tail[..len].trim_ascii_end().ends_with(b"%%EOF")
}

fn read_pdf(file: fs::File) -> Result<Vec<u8>, String> {
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if size == 0 || size > MAX_PDF_BYTES {
        return Err("PDF output exceeds the rendering budget".into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != size
        || !bytes.starts_with(b"%PDF-")
        || !bytes.trim_ascii_end().ends_with(b"%%EOF")
    {
        return Err("PDF renderer returned an invalid or incomplete document".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
