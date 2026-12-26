//! How long each stage of preparing a set of linked views takes, for the throughput test
//! (`app::volume_throughput_tests`). In the app itself it is the call and nothing more.

/// Run `f`, noting its time under `stage` in a test build.
#[inline(always)]
pub(crate) fn timed<T>(stage: &'static str, f: impl FnOnce() -> T) -> T {
    #[cfg(not(test))]
    {
        let _ = stage;
        f()
    }
    #[cfg(test)]
    {
        let t = wxdata::clock::Instant::now();
        let out = f();
        note(stage, t.elapsed().as_secs_f64() * 1e3);
        out
    }
}

#[cfg(test)]
static NOTED: std::sync::Mutex<Vec<(&'static str, f64)>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) fn note(stage: &'static str, ms: f64) {
    NOTED.lock().unwrap().push((stage, ms));
}

/// Everything noted since the last call.
#[cfg(test)]
pub(crate) fn take() -> Vec<(&'static str, f64)> {
    std::mem::take(&mut NOTED.lock().unwrap())
}
