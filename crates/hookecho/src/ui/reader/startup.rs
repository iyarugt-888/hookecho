//! The Android activity and its view can become available on different frames.
use std::time::Duration;
use wxdata::clock::Instant;

#[derive(Default)]
pub(super) struct Startup {
    attempts: u8,
    next: Option<Instant>,
}

impl Startup {
    pub(super) fn due(&self, now: Instant) -> bool {
        self.attempts == 0 || self.next.is_some_and(|t| now >= t)
    }

    pub(super) fn remaining(&self, now: Instant) -> Option<Duration> {
        self.next.map(|t| t.saturating_duration_since(now))
    }

    /// Only a missing activity or view merits another frame. Never keep a broken
    /// JNI binding or an already connected reader polling at display frequency.
    pub(super) fn finish(&mut self, now: Instant, waiting: bool) -> Option<Duration> {
        self.attempts += 1;
        let delay = match (waiting, self.attempts) {
            (true, n @ 1..=6) => Some(Duration::from_millis(50 << n)),
            _ => None,
        };
        self.next = delay.map(|d| now + d);
        delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delayed_view_attaches_once() {
        let mut s = Startup::default();
        let now = Instant::now();
        assert!(s.due(now));
        let delay = s.finish(now, true).unwrap();
        assert!(!s.due(now));
        assert_eq!(s.remaining(now + delay / 2), Some(delay / 2));
        assert!(s.due(now + delay));
        assert_eq!(s.finish(now + delay, false), None);
        assert!(!s.due(now + Duration::from_secs(60)));
        assert_eq!(s.remaining(now), None);
    }

    #[test]
    fn retries_stop_even_without_a_view() {
        let mut s = Startup::default();
        let mut now = Instant::now();
        for ms in [100, 200, 400, 800, 1600, 3200] {
            assert!(s.due(now));
            let d = Duration::from_millis(ms);
            assert_eq!(s.finish(now, true), Some(d));
            now += d;
        }
        assert!(s.due(now));
        assert_eq!(s.finish(now, true), None);
        assert!(!s.due(now + Duration::from_secs(60)));
        assert_eq!(s.remaining(now), None);
    }
}
