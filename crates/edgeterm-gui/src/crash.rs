//! Crash reports for the native build: panics and fatal startup errors are
//! written to the config directory and offered once on the next launch.

use std::backtrace::Backtrace;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_REPORTS: usize = 20;
static IN_HOOK: AtomicBool = AtomicBool::new(false);

/// Installs a panic hook that writes a report before delegating to the
/// previous hook (or the default).
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !IN_HOOK.swap(true, Ordering::SeqCst) {
            let message = if let Some(payload) = info.payload().downcast_ref::<&str>() {
                (*payload).to_string()
            } else if let Some(payload) = info.payload().downcast_ref::<String>() {
                payload.clone()
            } else {
                "unknown panic payload".to_string()
            };
            let location = info.location().map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            });
            let report = format_report(&message, location.as_deref(), Some(&capture_backtrace()));
            let _ = save_report(&report);
            let _ = std::io::stderr().write_all(report.as_bytes());
            IN_HOOK.store(false, Ordering::SeqCst);
        }
        previous(info);
    }));
}

/// Records a fatal non-panic error (for example an `eframe` startup failure).
pub fn report_fatal(context: &str, message: &str) {
    let report = format_report(
        &format!("{context}: {message}"),
        None,
        Some(&capture_backtrace()),
    );
    let _ = save_report(&report);
}

fn capture_backtrace() -> String {
    Backtrace::force_capture().to_string()
}

fn crash_dir() -> PathBuf {
    edgeterm_core::store::config_dir().join("crashes")
}

fn format_report(message: &str, location: Option<&str>, backtrace: Option<&str>) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let mut report = String::new();
    report.push_str("EdgeTerm crash report\n");
    report.push_str(&format!("version: {}\n", env!("CARGO_PKG_VERSION")));
    report.push_str(&format!("time: {millis}\n"));
    report.push_str(&format!(
        "platform: {} {}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    if let Some(location) = location {
        report.push_str(&format!("location: {location}\n"));
    }
    report.push_str(&format!("\nmessage: {message}\n"));
    if let Some(backtrace) = backtrace
        && !backtrace.trim().is_empty()
    {
        report.push_str("\nbacktrace:\n");
        report.push_str(backtrace.trim_end());
        report.push('\n');
    }
    report
}

fn save_report_in(dir: &Path, report: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let path = dir.join(format!("pending-{millis:013}.txt"));
    std::fs::write(&path, report).map_err(|error| error.to_string())?;
    prune_reports(dir);
    Ok(path)
}

fn save_report(report: &str) -> Result<PathBuf, String> {
    save_report_in(&crash_dir(), report)
}

fn prune_reports(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut reports: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("pending-") && name.ends_with(".txt"))
        })
        .collect();
    reports.sort();
    while reports.len() > MAX_REPORTS {
        let oldest = reports.remove(0);
        let _ = std::fs::remove_file(oldest);
    }
}

fn take_pending_report_in(dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut reports: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("pending-") && name.ends_with(".txt"))
        })
        .collect();
    reports.sort();
    let newest = reports.pop()?;
    let text = std::fs::read_to_string(&newest).ok();
    let _ = std::fs::remove_file(&newest);
    text
}

/// Returns the newest unreported crash report and marks it as seen.
pub fn take_pending_report() -> Option<String> {
    take_pending_report_in(&crash_dir())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn report_contains_fields() {
        let report = format_report("boom", Some("main.rs:1:1"), Some("frame 0"));
        assert!(report.contains("EdgeTerm crash report"));
        assert!(report.contains("message: boom"));
        assert!(report.contains("location: main.rs:1:1"));
        assert!(report.contains("frame 0"));
    }

    #[test]
    fn pending_report_is_offered_once() {
        let dir = tempfile::tempdir().unwrap();
        save_report_in(dir.path(), "first").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        save_report_in(dir.path(), "second").unwrap();
        assert_eq!(
            take_pending_report_in(dir.path()).as_deref(),
            Some("second")
        );
        assert_eq!(take_pending_report_in(dir.path()).as_deref(), Some("first"));
        assert_eq!(take_pending_report_in(dir.path()), None);
    }

    #[test]
    fn old_reports_are_pruned() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..(MAX_REPORTS + 3) {
            let name = format!("pending-{:013}.txt", index);
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        save_report_in(dir.path(), "latest").unwrap();
        let count = std::fs::read_dir(dir.path()).unwrap().count();
        assert!(count <= MAX_REPORTS);
    }
}
