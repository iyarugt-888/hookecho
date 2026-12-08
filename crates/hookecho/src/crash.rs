//! Last-panic reporting: write a report when the app dies, show it the next time it starts.
//!
//! A panic on a phone goes to logcat, and a panic on the desktop goes to a terminal nobody
//! launched the app from — so a crash the user could describe in one sentence arrives as "it just
//! closed". This writes what actually happened to a file beside the settings, and the app offers
//! it back on the next start with a Copy button, which is the difference between a bug report and
//! a shrug.
//!
//! The report deliberately carries nothing identifying: the panic message, the source location
//! inside this repo, the app version, the OS name, and a timestamp. No hostname, no environment,
//! no filesystem paths of the user's own.

use std::backtrace::Backtrace;

/// Install the panic hook: log as before, and additionally leave a report behind.
pub fn install_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".to_string());
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        let report = format_report(&msg, location.as_deref(), &Backtrace::capture().to_string());
        // wxdata decodes malformed GRIB defensively, catching the panics gribberish throws on
        // odd packings. Those are handled, not crashes — leaving a "the app crashed" report for
        // one is a lie the user then reports as a bug.
        if wxdata::task::panic_guarded() {
            previous(info);
            return;
        }
        if let Some(p) = crate::paths::crash_file() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(p, report);
        }
        previous(info);
    }));
}

/// The report body. Split out so a test can assert what does — and does not — end up in it.
pub fn format_report(msg: &str, location: Option<&str>, backtrace: &str) -> String {
    format!(
        "HookEcho {} on {}\n{}\n\npanic: {msg}\nat {}\n\n{backtrace}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        chrono::Utc::now().format("%Y-%m-%d %H:%M:%SZ"),
        location.unwrap_or("unknown location"),
    )
}

/// The report left by the previous run, if there is one.
pub fn take_report() -> Option<String> {
    let p = crate::paths::crash_file()?;
    std::fs::read_to_string(p).ok().filter(|s| !s.is_empty())
}

/// Forget the last report — the user has seen it.
pub fn dismiss() {
    if let Some(p) = crate::paths::crash_file() {
        let _ = std::fs::remove_file(p);
    }
}

// The GPU running out of memory. wgpu's default answer to an error nothing captured is a panic,
// and on a phone, whose GPU shares the system's memory, "Out of Memory" from an upload is the
// memory pressure the trims answer, not a bug: so it is noted, and the next frame gives back
// what can be rebuilt (see `take_gpu_oom`). Any other error still panics, with its report, unless
// memory has already run out this run: a resource whose allocation failed is invalid, and each
// use of it is an error of its own that would otherwise turn the recovery into a crash.

#[cfg(not(target_arch = "wasm32"))]
/// The GPU ran out of memory and nothing has given any back yet.
static GPU_OOM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(not(target_arch = "wasm32"))]
/// The GPU has run out of memory at some point in this run.
static GPU_OOM_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(target_arch = "wasm32"))]
/// The device's handler for an error nothing captured (`Device::on_uncaptured_error`).
pub fn gpu_error(e: wgpu::Error) {
    use std::sync::atomic::Ordering::Relaxed;
    match e {
        wgpu::Error::OutOfMemory { .. } => {
            log::error!("wgpu: out of memory; trimming");
            GPU_OOM_SEEN.store(true, Relaxed);
            if !GPU_OOM.swap(true, Relaxed) {
                note_memory_warning("GPU out of memory");
            }
        }
        other if GPU_OOM_SEEN.load(Relaxed) => {
            log::error!("wgpu error after running out of memory: {other}");
        }
        other => panic!("wgpu error: {other}"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Whether the GPU ran out of memory since this was last asked: the frame then trims.
pub fn take_gpu_oom() -> bool {
    GPU_OOM.swap(false, std::sync::atomic::Ordering::Relaxed)
}

// An exit with no panic: Android stopping the app, nearly always for memory, leaves no report
// above. So while the app is on screen it keeps a note of what it is showing, taken down when it
// goes to the background or exits; a note still there at the next start is a death on screen.

/// What the last written note said, so an unchanged frame writes nothing.
static ON_SCREEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Memory warnings since the app last came on screen.
static WARNINGS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn on_screen_file() -> Option<std::path::PathBuf> {
    crate::paths::crash_file().map(|p| p.with_file_name("on-screen.txt"))
}

/// The note's body: when, what was on screen, and any memory warnings.
fn on_screen_body(what: &str, warnings: &[String]) -> String {
    let mut s = format!(
        "on screen at {}\n{what}",
        chrono::Utc::now().format("%Y-%m-%d %H:%M:%SZ")
    );
    for w in warnings {
        s.push_str(&format!("\nmemory warning: {w}"));
    }
    s
}

/// Note what the app is showing (written only when it changed).
pub fn note_on_screen(what: &str) {
    let mut last = ON_SCREEN.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_deref() == Some(what) {
        return;
    }
    *last = Some(what.to_owned());
    let warnings = WARNINGS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(p) = on_screen_file() {
        let _ = std::fs::write(p, on_screen_body(what, &warnings));
    }
}

/// A memory warning from the system, added to the note.
pub fn note_memory_warning(level: &str) {
    let mut warnings = WARNINGS.lock().unwrap_or_else(|e| e.into_inner());
    warnings.push(format!(
        "{level} at {}",
        chrono::Utc::now().format("%H:%M:%SZ")
    ));
    let what = ON_SCREEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let (Some(what), Some(p)) = (what, on_screen_file()) {
        let _ = std::fs::write(p, on_screen_body(&what, &warnings));
    }
}

/// The app went to the background or is exiting: take the note down.
pub fn note_off_screen() {
    *ON_SCREEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    WARNINGS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    if let Some(p) = on_screen_file() {
        let _ = std::fs::remove_file(p);
    }
}

/// The report for a run that ended on screen without a panic, if the last one did; read once.
pub fn take_unexplained_exit() -> Option<String> {
    let p = on_screen_file()?;
    let note = std::fs::read_to_string(&p).ok()?;
    let _ = std::fs::remove_file(p);
    Some(unexplained_report(&note))
}

fn unexplained_report(note: &str) -> String {
    format!(
        "HookEcho {} on {}\n\nIt closed while on screen without a Rust panic: most likely the \
         system stopped it, which on a phone is nearly always for memory.\n\n{note}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Out of memory is noted and handed to the next frame once, not panicked on; and what
    /// follows it (errors from the resources that failed to allocate) is only logged.
    #[test]
    fn the_gpu_running_out_of_memory_trims_instead_of_crashing() {
        let oom = || wgpu::Error::OutOfMemory {
            source: Box::new(std::io::Error::other("test")),
        };
        gpu_error(oom());
        gpu_error(oom());
        assert!(take_gpu_oom());
        assert!(!take_gpu_oom(), "one trim per run of errors");
        gpu_error(wgpu::Error::Validation {
            source: Box::new(std::io::Error::other("test")),
            description: "a buffer that failed to allocate".into(),
        });
        note_off_screen();
    }

    #[test]
    fn an_exit_on_screen_says_what_was_showing() {
        let note = on_screen_body(
            "sheet TornadoHistory (Half); history 12 scans, 5 of 12 read",
            &["moderate at 20:16:00Z".to_owned()],
        );
        let r = unexplained_report(&note);
        assert!(r.contains("without a Rust panic"));
        assert!(r.contains("history 12 scans, 5 of 12 read"));
        assert!(r.contains("memory warning: moderate"));
        assert!(r.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn the_report_says_what_broke_and_nothing_about_who_was_running_it() {
        let r = format_report(
            "index out of bounds",
            Some("src/app.rs:12:3"),
            "<backtrace>",
        );
        assert!(r.contains("index out of bounds"));
        assert!(r.contains("src/app.rs:12:3"));
        assert!(r.contains(env!("CARGO_PKG_VERSION")));
        assert!(r.contains(std::env::consts::OS));
        // Nothing from the user's own machine.
        let home = std::env::var("HOME").unwrap_or_else(|_| "/nonexistent-home".into());
        assert!(!r.contains(&home));
        assert!(!r.to_lowercase().contains("user="));
    }
}
