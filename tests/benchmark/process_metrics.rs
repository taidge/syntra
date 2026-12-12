//! Whole-process peak working set. Missing platform support yields null in benchmark JSON.
#[cfg(windows)]
pub fn peak_rss_bytes() -> Option<u64> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("pwsh")
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "(Get-Process -Id {}).PeakWorkingSet64",
            std::process::id()
        ))
        .output()
        .ok()?;
    std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[cfg(not(windows))]
pub fn peak_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let high = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    Some(high.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
}
