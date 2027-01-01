use super::*;
use std::io::Seek;

fn fixture(data: &[u8]) -> fs::File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(data).unwrap();
    file.rewind().unwrap();
    file
}

// Use the production print path for both sides. A comment containing a Han
// character requests the full font without changing the rendered document.
#[test]
#[ignore = "requires both pinned print fonts and a real headless browser"]
fn compare_print_fonts() {
    let browser = browser_path().unwrap();
    let folder = std::env::var_os("SYNTRA_PRINT_FONT_OUTPUT").map(PathBuf::from);
    if let Some(root) = &folder {
        fs::create_dir(root).unwrap();
    }
    let mut cases = Vec::new();
    for name in ["citations", "columns", "pictures", "anchors"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../export/tests/fixtures/writer-{name}.docx"));
        let doc = syntra_export::docx::docx_to_writer(&fs::read(path).unwrap()).unwrap();
        let value = serde_json::to_value(doc).unwrap();
        let html = syntra_export::pdf::document_to_print_html(&value, "writer")
            .unwrap()
            .html;
        cases.push((name, html, true));
    }
    for (name, heading, body, compact) in [
        ("symbols", "École Ω", "Az • ΕΛΛΑΣ — Привет → ①", true),
        ("margin", "中文页眉", "Margin text", false),
        ("body", "Header", "中文正文", false),
    ] {
        let html = format!(
            r#"<!doctype html><html><head><meta charset="utf-8"><style>
            @page{{margin:20mm;@top-center{{content:'{heading}';font:14pt 'Office CJK'}}}}
            body{{font:18pt 'Office CJK'}}</style></head><body>{body}</body></html>"#
        );
        cases.push((name, html, compact));
    }
    let mut rows = Vec::new();
    for (i, (name, html, compact)) in cases.iter().enumerate() {
        for reference in [i % 2 == 0, i % 2 != 0] {
            let source = if reference {
                format!("{html}<!--文-->")
            } else {
                html.clone()
            };
            let mode = if reference { "reference" } else { "actual" };
            let start = Instant::now();
            let mut input_size = 0;
            let mut job = PrintJob::new(start + PRINT_TIMEOUT);
            let bytes = job
                .print(&source, |url, output| {
                    let path = url.to_file_path().unwrap();
                    input_size = fs::metadata(&path).unwrap().len();
                    print_command(Command::new(&browser), url, output)
                })
                .unwrap();
            let elapsed = start.elapsed().as_micros();
            let font_size = if *compact && !reference {
                234_764
            } else {
                10_539_216
            };
            let size = source.len()
                + FONT_PREFIX.len()
                + FONT_SUFFIX.len()
                + FONT_PROBE.len()
                + 4 * usize::div_ceil(font_size, 3);
            assert_eq!(input_size, size as u64, "{name} {mode}");
            if let Some(root) = &folder {
                fs::write(root.join(format!("{name}-{mode}.pdf")), &bytes).unwrap();
            }
            rows.push(serde_json::json!({
                "case": name, "mode": mode, "font_bytes": font_size,
                "workspace_bytes": input_size, "elapsed_us": elapsed,
                "sha256": format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes)),
            }));
        }
    }
    if let Some(root) = folder {
        fs::write(
            root.join("prints.json"),
            serde_json::to_vec_pretty(&rows).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn compact_print_font_covers_only_the_matching_layouts() {
    let dir = tempfile::tempdir().unwrap();
    let choose = |html| {
        layout_font(dir.path(), html).unwrap().map(|mut file| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            bytes
        })
    };
    assert_eq!(choose("English"), None);
    fs::write(dir.path().join("syntra-cjk.ttf"), b"full").unwrap();
    assert_eq!(choose("Latin"), Some(b"full".to_vec()));
    fs::write(dir.path().join("syntra-compact.ttf"), b"small").unwrap();
    for html in ["English", "École — Αθήνα • Други ١٢٣ ॥", "\u{2fff}"] {
        assert_eq!(choose(html).unwrap(), b"small", "{html}");
    }
    for html in [
        "\u{3000}",
        "<style>@page{@top-center{content:'页'}}</style><body>42",
        "<p>漢字</p>",
        "かな",
        "한글",
        "𠀀",
    ] {
        assert_eq!(choose(html).unwrap(), b"full", "{html}");
    }
}

#[test]
fn streamed_font_keeps_body_and_csp_intact_and_checks_limits_before_writing() {
    use base64::Engine;
    let head = "<head><meta http-equiv=\"Content-Security-Policy\" content=\"font-src data:\">";
    let body = "中文 📝</body>";
    let html = format!("{head}{HEAD_END}{body}");
    let mut out = Vec::new();
    write_layout(&mut out, &html, None).unwrap();
    assert_eq!(out, html.as_bytes());
    for len in [1, 2, 3, 65537] {
        out.clear();
        let data = vec![0xab; len];
        write_layout(&mut out, &html, Some(fixture(&data))).unwrap();
        let b64 = STANDARD.encode(data);
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            format!("{head}{FONT_PREFIX}{b64}{FONT_SUFFIX}{HEAD_END}{FONT_PROBE}{body}")
        );
    }
    for len in [0, 32 * 1024 * 1024 + 1] {
        out.clear();
        let file = fixture(&[]);
        file.set_len(len).unwrap();
        assert!(write_layout(&mut out, &html, Some(file)).is_err());
        assert!(out.is_empty());
    }
}

#[test]
fn truncated_oversized_or_unfinished_output_is_rejected() {
    for data in [
        b"" as &[u8],
        b"%PDF-1.7",
        b"junk%%EOF",
        b"%PDF-1.7\n%%EOF\npartial",
    ] {
        assert!(read_pdf(fixture(data)).is_err());
    }
    let huge = fixture(b"%PDF-1.7");
    huge.set_len(MAX_PDF_BYTES + 1).unwrap();
    assert!(read_pdf(huge).is_err());
    let finished = b"%PDF-1.7\n%%EOF\r\n";
    assert_eq!(read_pdf(fixture(finished)).unwrap(), finished);
}

#[test]
fn completed_prints_keep_slots_until_deferred_profile_removal_even_on_invalid_output() {
    static ACTIVE: BrowserPool = BrowserPool::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    runtime.spawn_blocking(move || wait.recv_timeout(Duration::from_secs(10)).unwrap());
    let mut paths = Vec::new();
    {
        let _guard = runtime.enter();
        for i in 0..6 {
            let bytes: &[u8] = if i % 2 == 0 {
                b"%PDF-1.7\n%%EOF\n"
            } else {
                b"truncated"
            };
            let slot = ACTIVE
                .reserve(Instant::now() + Duration::from_secs(1))
                .unwrap();
            let directory = Arc::new(tempfile::tempdir().unwrap());
            let output = directory.path().join("output.pdf");
            fs::write(&output, bytes).unwrap();
            let (slot, transferred) = slot.after_status(true);
            assert_eq!(transferred, i < 2);
            let result = PrintJob::read_output(&output);
            slot.defer(runtime.handle().clone(), directory, || {});
            assert_eq!(result.is_ok(), bytes.starts_with(b"%PDF"));
            paths.push(output);
        }
    }
    assert_eq!(ACTIVE.usage(), (4, 2));
    assert!(
        ACTIVE
            .reserve(Instant::now() + Duration::from_millis(25))
            .is_err()
    );
    assert!(paths.iter().all(|path| path.is_file()));
    release.send(()).unwrap();
    drop(runtime);
    assert_eq!(ACTIVE.usage(), (0, 0));
    assert!(paths.iter().all(|path| !path.exists()));
}

#[cfg(windows)]
#[test]
fn shared_profile_retries_windows_delete_after_the_last_browser_exits() {
    use std::os::windows::fs::OpenOptionsExt;
    static POOL: BrowserPool = BrowserPool::new();
    let reserve = || {
        POOL.reserve(Instant::now() + Duration::from_secs(2))
            .unwrap()
    };
    let original = Arc::new(tempfile::tempdir().unwrap());
    let retry = Arc::clone(&original);
    let root = original.path().to_owned();
    let profile = root.join("replacement.profile");
    fs::create_dir(&profile).unwrap();
    let path = profile.join("Preferences");
    fs::write(&path, "locked").unwrap();
    let handle = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    reserve().clean(original);
    assert!(path.is_file());
    let (slot, _) = reserve().after_status(true);
    let mut handle = Some(handle);
    let mut delays = Vec::new();
    slot.clean_with(retry, |pause| {
        assert_eq!(POOL.usage(), (0, 1));
        delays.push(pause.as_millis());
        if delays.len() == 3 {
            drop(handle.take());
        }
    });
    assert_eq!(delays, [20, 40, 80]);
    assert!(!root.exists());
    assert_eq!(POOL.usage(), (0, 0));
}

fn observe_stops(expected: &[(bool, bool)], work: impl FnOnce()) {
    let log = tempfile::NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(log.reopen().unwrap())
        .finish();
    tracing::subscriber::with_default(subscriber, work);
    let text = fs::read_to_string(log.path()).unwrap();
    let stops: Vec<_> = text
        .lines()
        .filter(|s| s.contains("PDF browser stopped"))
        .collect();
    assert_eq!(stops.len(), expected.len(), "{text}");
    let mut remaining = None;
    for (line, &(receipt, restart)) in stops.into_iter().zip(expected) {
        println!("{line}");
        let fields: std::collections::HashMap<_, _> = line
            .split_whitespace()
            .filter_map(|pair| pair.split_once('='))
            .collect();
        let ms = |key: &str| fields[key].parse::<u64>().unwrap();
        assert!(ms("browser_pid") > 0);
        assert_eq!(fields["kill_ok"], "true");
        assert!(ms("stop_ms") <= ms("kill_return_ms") && ms("kill_return_ms") <= ms("exit_ms"));
        assert_eq!(fields.contains_key("receipt_ms"), receipt);
        if receipt {
            assert!(ms("first_output_ms") <= ms("receipt_ms") && ms("receipt_ms") <= ms("stop_ms"));
        }
        assert_eq!(fields["restart"], restart.to_string());
        if let Some(limit) = remaining {
            // Millisecond fields round down independently.
            assert!(ms("timeout_ms") <= limit + 1, "{text}");
        }
        remaining = restart.then(|| ms("timeout_ms").saturating_sub(ms("stop_ms")));
    }
}

#[test]
fn published_waits_free_capacity_only_for_success_and_stay_bounded() {
    static ACTIVE: BrowserPool = BrowserPool::new();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut pending = Vec::new();
    // Two killed browsers and two published successes previously consumed
    // every slot. Keep all four waits live while starting two more prints.
    for (code, expected) in [
        (1, false),
        (259, false),
        (0, true),
        (0, true),
        (0, false),
        (0, false),
    ] {
        let slot = ACTIVE
            .reserve(Instant::now() + Duration::from_secs(1))
            .unwrap();
        let (slot, transferred) = slot.after_status(code == 0);
        assert_eq!(transferred, expected);
        let directory = Arc::new(tempfile::tempdir().unwrap());
        let path = directory.path().to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        slot.defer(runtime.handle().clone(), directory, move || {
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
        });
        pending.push((tx, path));
    }
    assert_eq!(ACTIVE.usage(), (4, 2));
    assert!(!ACTIVE.has_spare());
    assert!(
        ACTIVE
            .reserve(Instant::now() + Duration::from_millis(10))
            .is_err()
    );
    assert!(pending.iter().all(|(_, path)| path.is_dir()));
    for (tx, _) in &pending {
        tx.send(()).unwrap();
    }
    drop(runtime);
    assert_eq!(ACTIVE.usage(), (0, 0));
    assert!(ACTIVE.has_spare());
    assert!(pending.iter().all(|(_, path)| !path.exists()));
}

#[test]
fn released_cleanup_slots_promote_only_live_successes_in_publication_order() {
    static POOL: BrowserPool = BrowserPool::new();
    let reserve = || {
        POOL.reserve(Instant::now() + Duration::from_secs(2))
            .unwrap()
    };
    let published = || reserve().after_status(true).0;
    let (first, second) = (published(), published());
    let failed = reserve().after_status(false).0;
    let (third, fourth, fifth) = (published(), published(), published());
    assert_eq!(POOL.usage(), (4, 2));
    drop(second);
    assert_eq!(POOL.usage(), (3, 2));
    let next = reserve();
    drop(fourth);
    assert_eq!(POOL.usage(), (3, 2));
    let last = reserve();
    std::thread::scope(|scope| {
        let waiter = scope.spawn(reserve);
        drop(first);
        let permit = waiter.join().unwrap();
        assert_eq!(POOL.usage(), (4, 2));
        drop(third);
        assert_eq!(POOL.usage(), (4, 1));
        drop(fifth);
        assert_eq!(POOL.usage(), (4, 0));
        drop((failed, next, last, permit));
    });
    assert_eq!(POOL.usage(), (0, 0));
}

#[test]
fn queued_prints_keep_order_when_the_head_and_a_later_request_time_out() {
    static POOL: BrowserPool = BrowserPool::new();
    let reserve = |ms| POOL.reserve(Instant::now() + Duration::from_millis(ms));
    let mut held: Vec<_> = (0..4).map(|_| reserve(5000).unwrap()).collect();
    let wait_for = |count| {
        let deadline = Instant::now() + Duration::from_secs(4);
        while POOL.waiting() != count {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    std::thread::scope(|scope| {
        let begin = |ms| scope.spawn(move || reserve(ms));
        let first = begin(750);
        wait_for(1);
        let second = begin(8000);
        wait_for(2);
        let third = begin(300);
        wait_for(3);
        let fourth = begin(8000);
        wait_for(4);
        assert!(third.join().unwrap().is_err());
        assert!(first.join().unwrap().is_err());
        assert_eq!(POOL.waiting(), 2);
        held.pop();
        let next = second.join().unwrap().unwrap();
        assert_eq!(POOL.waiting(), 1);
        drop(next);
        drop(fourth.join().unwrap().unwrap());
        assert_eq!(POOL.waiting(), 0);
    });
    drop(held);
    assert_eq!(POOL.usage(), (0, 0));
}

#[test]
fn saturated_cleanup_bounds_admission_and_retains_workspaces() {
    use std::sync::mpsc;
    static POOL: BrowserPool = BrowserPool::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut pending = Vec::new();
    let _entered = runtime.enter();
    for _ in 0..4 {
        let directory = Arc::new(tempfile::tempdir().unwrap());
        let path = directory.path().join("document.html");
        fs::write(&path, "input").unwrap();
        let (release, wait) = mpsc::channel();
        let (started, ready) = mpsc::channel();
        POOL.reserve(Instant::now() + Duration::from_secs(2))
            .unwrap()
            .reap(true, directory, move |deferred| {
                started.send(deferred).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
                Ok(())
            })
            .unwrap();
        assert!(ready.recv_timeout(Duration::from_secs(5)).unwrap());
        pending.push((release, path));
    }
    assert_eq!(POOL.usage(), (4, 0));
    let deadline = Instant::now() + Duration::from_millis(70);
    let log = tempfile::NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(log.reopen().unwrap())
        .finish();
    let blocked = tracing::subscriber::with_default(subscriber, || {
        let _span = tracing::info_span!("pdf_export", request_id = "blocked").entered();
        POOL.reserve(deadline)
    });
    let text = fs::read_to_string(log.path()).unwrap();
    assert!(
        text.contains("request_id=") && text.contains("blocked"),
        "{text}"
    );
    assert!(
        text.contains("PDF browser capacity timeout capacity_ms="),
        "{text}"
    );
    assert!(!text.contains("browser_pid="));
    assert!(matches!(blocked,Err(msg) if msg.contains("timed out waiting for browser capacity")));
    assert!(Instant::now() >= deadline);
    assert!(pending.iter().all(|(_, path)| path.is_file()));
    pending[0].0.send(()).unwrap();
    let next = POOL
        .reserve(Instant::now() + Duration::from_secs(5))
        .unwrap();
    assert_eq!(POOL.usage(), (4, 0));
    assert_eq!(
        next.reap(false, Arc::new(tempfile::tempdir().unwrap()), |deferred| {
            assert!(!deferred);
            Err("wait failed".to_owned())
        })
        .unwrap_err(),
        "wait failed"
    );
    for (release, _) in &pending[1..] {
        release.send(()).unwrap();
    }
    drop(_entered);
    drop(runtime);
    assert_eq!(POOL.usage(), (0, 0));
    assert!(pending.iter().all(|(_, path)| !path.exists()));
}

#[test]
fn deadline_rejects_stalled_browser_before_and_after_output() {
    const CHILD: &str = "SYNTRA_TEST_PDF_STALL";
    if std::env::var_os(CHILD).is_some() {
        std::thread::sleep(Duration::from_secs(20));
        return;
    }
    let directory = Arc::new(tempfile::tempdir().unwrap());
    // Run simultaneous waiters as in concurrent Writer exports. Even an
    // apparently finished file must never turn a stalled process into success.
    std::thread::scope(|scope| {
        for (name, data, phase) in [
            ("empty", &b""[..], "before PDF output"),
            ("partial", b"%PDF-1.7\n%%EOF\nmore", "during PDF output"),
            (
                "trailer",
                b"%PDF-1.7\n%%EOF\r\n",
                "after PDF trailer while waiting for browser exit",
            ),
        ] {
            let directory = Arc::clone(&directory);
            let output = directory.path().join(name);
            if !data.is_empty() {
                fs::write(&output, data).unwrap();
            }
            scope.spawn(move || {
                let mut command = Command::new(std::env::current_exe().unwrap());
                command
                    .env(CHILD, "1")
                    .arg("deadline_rejects_stalled_browser_before_and_after_output")
                    .stdout(Stdio::null());
                let job = PrintJob {
                    deadline: Instant::now() + Duration::from_millis(250),
                    exit_grace: Some(Duration::from_millis(30)),
                };
                observe_stops(&[(false, false)], || {
                    let error = job
                        .run_browser(command, &output, 0, directory)
                        .err()
                        .unwrap();
                    assert_eq!(error, format!("PDF rendering timed out {phase}"));
                });
            });
        }
    });
}

#[test]
fn stalled_writer_discards_the_first_file_and_reuses_the_document_deadline() {
    const CHILD: &str = "SYNTRA_TEST_PDF_RESTART";
    const OLD: &[u8] = b"%PDF-1.7\nstale\n%%EOF\n";
    const GOOD: &[u8] = b"%PDF-1.7\nreplacement\n%%EOF\n";
    if let Some(path) = std::env::var_os(CHILD) {
        let path = PathBuf::from(path);
        match std::env::var("MODE").unwrap().as_str() {
            "normal" => fs::write(path, GOOD).unwrap(),
            "empty" => (),
            mode => {
                fs::write(&path, OLD).unwrap();
                eprintln!("{} bytes written to file {}", OLD.len(), path.display());
                if mode == "error" {
                    std::process::exit(2);
                }
                std::thread::sleep(Duration::from_secs(20));
            }
        }
        return;
    }

    let command = |output: &Path, mode| {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("stalled_writer_discards_the_first_file")
            .arg("--nocapture")
            .env(CHILD, output)
            .env("MODE", mode);
        cmd
    };
    let page = "<html><head></head><body>test</body></html>";
    let mut budget = Duration::from_millis(950);
    for (first, second) in [("stall", "normal"), ("stall", "empty"), ("error", "normal")] {
        let started = Instant::now();
        let deadline = started + Duration::from_secs(8);
        let mut job = PrintJob {
            deadline,
            exit_grace: Some(Duration::from_millis(100)),
        };
        let mut paths = Vec::new();
        let result = job.print(page, |url, path| {
            assert!(url.to_file_path().unwrap().is_file());
            assert!(!path.exists());
            paths.push(path.to_owned());
            command(path, if paths.len() == 1 { first } else { second })
        });
        assert_eq!(deadline, job.deadline);
        if first == "error" {
            assert_eq!(paths.len(), 1);
            assert!(result.unwrap_err().contains("renderer failed"));
            continue;
        }
        assert_eq!(paths.len(), 2);
        // Under load, two real subprocess launches can outlast 950 ms.
        // Size the timeout case from the two completed restart attempts.
        budget = budget.max(started.elapsed() * 2);
        assert_ne!(paths[0], paths[1]);
        assert!(job.exit_grace.is_none());
        if second == "empty" {
            assert!(result.unwrap_err().contains("did not produce"));
        } else {
            assert_eq!(result.unwrap(), GOOD);
        }
        assert!(paths.iter().all(|p| !p.exists()));
    }

    let mut job = PrintJob {
        deadline: Instant::now() + budget.min(Duration::from_secs(8)),
        exit_grace: Some(Duration::from_millis(50)),
    };
    let mut calls = 0;
    observe_stops(&[(true, true), (true, false)], || {
        let result = job.print(page, |_, path| {
            calls += 1;
            command(path, "stall")
        });
        assert_eq!(calls, 2);
        assert!(result.unwrap_err().contains("timed out"));
    });
    job.print(page, |_, _| panic!("started after deadline"))
        .unwrap_err();
}

#[cfg(windows)]
#[test]
fn published_status_distinguishes_live_success_and_failure() {
    const MODE: &str = "SYNTRA_PDF_EXIT_TEST";
    if let Ok(mode) = std::env::var(MODE) {
        if mode == "live" {
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        std::process::exit(mode.parse().unwrap());
    }
    for mode in ["live", "0", "2"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("published_status_distinguishes_live_success_and_failure")
            .env(MODE, mode)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        if mode == "live" {
            let observed = process_exit_code(&child);
            child.kill().unwrap();
            child.wait().unwrap();
            assert_eq!(observed, Some(259));
            assert_eq!(ExitProbe::default().record(0, 1, observed), None);
        } else {
            let status = child.wait().unwrap();
            assert_eq!(process_exit_code(&child), Some(mode.parse().unwrap()));
            assert_eq!(status.success(), mode == "0");
        }
    }
}

#[test]
fn write_receipt_requires_matching_size_file_and_complete_trailer() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("page.pdf");
    let log = dir.path().join("browser.log");
    let bytes = b"%PDF-1.7\n%%EOF\n";
    fs::write(&output, bytes).unwrap();
    let receipt = format!("{} bytes written to file {}", bytes.len(), output.display());
    for wrong in [
        format!("0{receipt}"),
        format!("{receipt}.other"),
        receipt.replace("page.pdf", "pages.pdf"),
    ] {
        fs::write(&log, wrong).unwrap();
        assert!(!write_confirmed(&output, &log));
    }
    fs::write(&log, format!("{}\r\n", receipt)).unwrap();
    assert!(write_confirmed(&output, &log));
    fs::write(&output, vec![0; bytes.len()]).unwrap();
    assert!(!write_confirmed(&output, &log));
}

// Chromium startup tracing is restricted to this fixed synthetic document.
// No trace containing user content is created by the server.
#[test]
#[ignore = "needs release CJK asset and Chrome with startup tracing"]
fn two_page_chinese_cold_print() {
    use syntra_doc_engine::writer::{Block, WriterDocument};
    assert!(bundled_font("中文").unwrap().is_some());
    let mut model = WriterDocument::new("PDF writer".into());
    model.add_paragraph("PDF writer 中文导出");
    model.body.push(Block::PageBreak);
    model.add_paragraph("Writer second page");
    let html = syntra_export::pdf::document_to_print_html(&serde_json::json!(model), "writer")
        .unwrap()
        .html;
    let directory = tempfile::tempdir().unwrap();
    let trace = directory.path().join("startup.json");
    let mut command = Command::new(browser_path().unwrap());
    command
        .args([
            "--trace-startup=loading,blink,fonts,printing,devtools.timeline,startup",
            "--trace-startup-format=json",
        ])
        .arg(format!("--trace-startup-file={}", trace.display()));
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let mut once = Some(command);
        PrintJob {
            deadline: Instant::now() + PRINT_TIMEOUT,
            exit_grace: None,
        }
        .print(&html, |url, output| {
            print_command(once.take().unwrap(), url, output)
        })
        .unwrap();
    });
    let data: serde_json::Value = serde_json::from_reader(fs::File::open(trace).unwrap()).unwrap();
    let events = data["traceEvents"].as_array().unwrap();
    let time = |e: &serde_json::Value| e["ts"].as_f64().unwrap();
    let request = events
        .iter()
        .find(|e| {
            e["name"] == "ResourceSendRequest"
                && e["args"]["data"]["url"]
                    .as_str()
                    .is_some_and(|u| u.starts_with("file:///") && u.ends_with("/document.html"))
        })
        .unwrap();
    let start = time(
        events
            .iter()
            .find(|e| e["name"] == "Startup.BrowserMainEntryPoint")
            .unwrap(),
    );
    let navigation = time(request);
    let event = |name: &str| {
        events
            .iter()
            .filter(|e| e["pid"] == request["pid"] && e["name"] == name)
            .map(time)
            .filter(|t| *t >= navigation)
            .min_by(f64::total_cmp)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let dom = event("MarkDOMContent");
    let update = event("StyleEngine::InvalidateStyleAndLayoutForFontUpdates");
    assert!(start <= navigation && navigation <= dom && navigation <= update);
    println!(
        "Chromium milestones from BrowserMainEntryPoint, ms: request {:.1}, DOM {:.1}, font update {:.1}",
        (navigation - start) / 1000.,
        (dom - start) / 1000.,
        (update - start) / 1000.
    );
}

// Use the actual command and its stderr. Only the wrapper stays alive after
// the first successful Chrome process, forcing a clean second print.
#[test]
#[ignore = "requires Chrome or Chromium with the headless PDF command"]
fn writer_reprints_tables_and_notes_when_browser_shutdown_stalls() {
    const URL: &str = "SYNTRA_TEST_PRINT_URL";
    const OUTPUT: &str = "SYNTRA_TEST_PRINT_PATH";
    const TEST: &str = "writer_reprints_tables_and_notes_when_browser_shutdown_stalls";
    if let Some(output) = std::env::var_os(OUTPUT) {
        let url = reqwest::Url::parse(&std::env::var(URL).unwrap()).unwrap();
        let mut chrome = print_command(
            Command::new(browser_path().unwrap()),
            &url,
            Path::new(&output),
        );
        assert!(chrome.status().unwrap().success());
        std::thread::sleep(Duration::from_secs(50));
        panic!("expected the parent to reap this wrapper");
    }

    use syntra_export::{docx::docx_to_writer, pdf::print_pdf, pdf_import};
    let chrome = browser_path().unwrap();
    std::thread::scope(|threads| {
        for (name, bytes) in [
            (
                "grid",
                include_bytes!("../../../../export/tests/fixtures/writer-grid.docx").as_slice(),
            ),
            (
                "citations",
                include_bytes!("../../../../export/tests/fixtures/writer-citations.docx")
                    .as_slice(),
            ),
        ] {
            let chrome = &chrome;
            threads.spawn(move || {
                let model = serde_json::to_value(docx_to_writer(bytes).unwrap()).unwrap();
                let mut job = PrintJob::new(Instant::now() + PRINT_TIMEOUT);
                let mut calls = 0;
                let mut passes = 0;
                let pdf = print_pdf(
                    &model,
                    "writer",
                    pdf_import::writer_anchor_origins,
                    |page| {
                        passes += 1;
                        job.print(page, |url, path| {
                            calls += 1;
                            if calls == 1 {
                                let mut wrapper = Command::new(std::env::current_exe().unwrap());
                                wrapper
                                    .arg(TEST)
                                    .args(["--ignored", "--nocapture"])
                                    .env(URL, url.as_str())
                                    .env(OUTPUT, path);
                                wrapper
                            } else {
                                print_command(Command::new(chrome), url, path)
                            }
                        })
                    },
                )
                .unwrap();
                assert_eq!(calls, passes + 1);
                assert!(job.exit_grace.is_none());
                let result = pdf_import::pdf_to_writer(&pdf, name).unwrap();
                let text = result.document.project_text(Default::default());
                assert!(text.contains("EditHere"), "{name}: {text}");
                if name == "citations" {
                    assert!(passes > 1);
                    assert!(text.contains("SecondNote"), "{text}");
                } else {
                    assert!(result.page_count > 1);
                }
                println!(
                    "Writer {name} recovered in {calls} launches, {passes} layout passes, {} pages",
                    result.page_count
                );
            });
        }
    });
}

#[test]
fn windows_status_history_retains_the_first_publication_until_a_slot_is_free() {
    let mut probe = ExitProbe::default();
    assert_eq!(probe.record(10, 12, Some(259)), None);
    assert_eq!(probe.record(13, 20, None), None);
    assert_eq!(probe.first_status_ms, None);
    assert_eq!(probe.record(30, 32, Some(0)), Some(0));
    assert_eq!(probe.record(82, 83, Some(0)), Some(0));
    assert_eq!(probe.first_status_ms, Some(32));
    assert_eq!(probe.longest_query_ms, 7);
    assert_eq!((probe.still_active, probe.query_errors), (1, 1));
    assert_eq!(ExitProbe::default().record(1, 2, Some(5)), Some(5));
}
