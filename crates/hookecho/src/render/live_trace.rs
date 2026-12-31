//! Bounded accepted-update evidence. Monotonic client stages are never compared with
//! source UTC, and GPU completion is never substituted for visible presentation.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone, Debug, serde::Serialize)]
pub struct RevisionIdentity {
    pub receiver_pane: usize,
    pub site: Option<String>,
    /// Adapter label only, never an endpoint or credentials.
    pub provider: Option<String>,
    pub volume: String,
    /// Source volume start as the feed's own metadata states it, not the acquisition time of
    /// every gate; null when the feed did not state it.
    pub volume_start_unix_ms: Option<i64>,
    pub accepted_revision: u64,
    pub raw_acquisition: Option<RawAcquisition>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct RawAcquisition {
    pub elevation_number: usize,
    pub observed_radials: usize,
    pub unknown_clock_radials: usize,
    /// Bounds of valid clocks in this update only; not every gate in the merged scan.
    pub known_interval_unix_ms: Option<[i64; 2]>,
}

impl RawAcquisition {
    pub fn from_coverage(coverage: &wxdata::live::RadialCoverage) -> Self {
        Self::from_radials(
            coverage.progress.elevation_number,
            &coverage.radials,
            |time| coverage.believes(time),
        )
    }

    /// When the last radial of this update was scanned. Only when every radial's clock is known:
    /// an unknown one may be the last, and a delay measured from an earlier radial would be wrong.
    pub fn last_radial_unix_ms(&self) -> Option<i64> {
        self.known_interval_unix_ms
            .filter(|_| self.unknown_clock_radials == 0)
            .map(|[_, last]| last)
    }

    fn from_radials(
        elevation_number: usize,
        radials: &[(u16, i64)],
        believes: impl Fn(i64) -> bool,
    ) -> Self {
        let mut known_interval_unix_ms: Option<[i64; 2]> = None;
        let mut unknown_clock_radials = 0;
        for &(_, time) in radials {
            if !believes(time) {
                unknown_clock_radials += 1;
            } else {
                known_interval_unix_ms = Some(match known_interval_unix_ms {
                    None => [time, time],
                    Some([first, last]) => [first.min(time), last.max(time)],
                });
            }
        }
        Self {
            elevation_number,
            observed_radials: radials.len(),
            unknown_clock_radials,
            known_interval_unix_ms,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct DrawIdentity {
    pub pane: usize,
    pub tilt: usize,
    pub moment: String,
    /// Derived products keep their identity; a REF input does not make their output raw REF.
    pub product_key: Option<u64>,
    pub column_max: bool,
    pub clean_reflectivity: bool,
    pub previous_visit: Option<usize>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct RevisionTrace {
    pub identity: RevisionIdentity,
    /// Elapsed from the provider's client receipt boundary. This is not necessarily
    /// first byte, and completed-volume providers can omit it altogether.
    pub receipt_to_accept_us: Option<u64>,
    pub decode_work_us: Option<u64>,
    pub decode_work_unavailable_reason: Option<&'static str>,
    pub receipt_to_queue_writes_us: Option<u64>,
    pub receipt_to_gpu_callback_us: Option<u64>,
    pub first_2d_upload: Option<DrawIdentity>,
    pub gpu_observation: &'static str,
    /// This machine's clock when the response headers were in; the first byte came no later.
    pub first_byte_unix_ms: Option<i64>,
    pub first_byte_unavailable_reason: Option<&'static str>,
    /// Response headers → whole body, both on this machine's clock.
    pub first_byte_to_complete_us: Option<u64>,
    /// The source server's clock (`Last-Modified`, whole seconds). Never this machine's.
    pub published_unix_ms: Option<i64>,
    /// This machine's clock when the app accepted the revision.
    pub accepted_unix_ms: i64,
    /// Receipt → the same pane prepared its next frame. In a window that happens only after the
    /// swap-chain present call for the frame that drew this revision returned, so this bounds
    /// "present returned" from above (idle time before the next frame included); without a
    /// window (headless harnesses) there is no present call and it bounds only the next frame.
    /// It says nothing about scan-out; null when the next frame came too late to bound it.
    pub receipt_to_present_returned_us: Option<u64>,
    pub receipt_to_visible_presentation_us: Option<u64>,
    pub presentation_unavailable_reason: &'static str,
}

/// What became of every live delivery to one pane, so the latency samples can be read against what
/// they leave out. Kept across source changes, unlike the samples, and never holds a payload.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct DeliveryTally {
    /// New revisions shown. Each has, or had, one row in the traces.
    pub accepted: u64,
    /// The update already on screen, delivered again (a reconnect). Shown, but not timed: its age
    /// is how long the app was away, not how long the data took.
    pub repeated: u64,
    /// Refused: older than what the pane had.
    pub rejected_older: u64,
    /// Refused: from a subscription since replaced, or for a radar since left.
    pub rejected_retired: u64,
    /// Refused: the pane had gone to the archive or was playing a loop.
    pub rejected_not_live: u64,
    /// Completed volumes from the poll refused for being older than what the pane had.
    pub rejected_polls: u64,
    /// Accepted revisions with at least one radial whose clock was missing or unbelievable.
    pub unknown_clock_revisions: u64,
    /// Times the provider or its endpoint changed under the pane.
    pub source_changes: u64,
}

#[derive(Default)]
pub(super) struct RevisionTraces(Mutex<VecDeque<RevisionTrace>>);

fn micros(d: Duration) -> u64 {
    d.as_micros().min(u64::MAX as u128) as u64
}

impl RevisionTraces {
    pub(super) const CAPACITY: usize = 128;

    pub(super) fn accept(
        &self,
        identity: RevisionIdentity,
        receipt_to_accept: Option<Duration>,
        transfer: Option<wxdata::live::Transfer>,
        decode_work: Option<Duration>,
    ) {
        let mut rows = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rows.push_back(RevisionTrace {
            identity,
            receipt_to_accept_us: receipt_to_accept.map(micros),
            decode_work_us: decode_work.map(micros),
            decode_work_unavailable_reason: decode_work
                .is_none()
                .then_some("adapter does not observe decode work"),
            receipt_to_queue_writes_us: None,
            receipt_to_gpu_callback_us: None,
            first_2d_upload: None,
            gpu_observation: "no_observed_2d_upload",
            first_byte_unix_ms: transfer.map(|t| t.first_byte.timestamp_millis()),
            first_byte_unavailable_reason: transfer
                .is_none()
                .then_some("provider receipt does not expose a first-byte UTC clock"),
            // A clock stepped backwards mid-transfer leaves the duration unknown, not zero.
            first_byte_to_complete_us: transfer
                .and_then(|t| (t.complete - t.first_byte).to_std().ok())
                .map(micros),
            published_unix_ms: transfer
                .and_then(|t| t.published)
                .map(|t| t.timestamp_millis()),
            accepted_unix_ms: chrono::Utc::now().timestamp_millis(),
            receipt_to_present_returned_us: None,
            receipt_to_visible_presentation_us: None,
            presentation_unavailable_reason: "no compositor or external display observer attached",
        });
        if rows.len() > Self::CAPACITY {
            rows.pop_front();
        }
    }

    fn update(&self, revision: Option<u64>, update: impl FnOnce(&mut RevisionTrace)) {
        let Some(revision) = revision else { return };
        let mut rows = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.identity.accepted_revision == revision)
        {
            update(row);
        }
        // A late callback for an evicted revision is discarded, never attached to the newest.
    }

    pub(super) fn queued(
        &self,
        revision: Option<u64>,
        elapsed: Duration,
        draw: Option<&DrawIdentity>,
    ) {
        self.update(revision, |row| {
            if row.receipt_to_queue_writes_us.is_none() {
                row.receipt_to_queue_writes_us = Some(micros(elapsed));
                row.first_2d_upload = draw.cloned();
                row.gpu_observation = "awaiting_callback";
            }
        });
    }

    pub(super) fn gpu_done(&self, revision: Option<u64>, elapsed: Duration) {
        self.update(revision, |row| {
            if row.receipt_to_queue_writes_us.is_some() && row.receipt_to_gpu_callback_us.is_none()
            {
                row.receipt_to_gpu_callback_us = Some(micros(elapsed));
                row.gpu_observation = "callback_observed_not_presentation";
            }
        });
    }

    /// The pane prepared its next frame: the present call for the frame that drew `revision` has
    /// returned. Only for a revision whose writes were queued, and only the first time.
    pub(super) fn present_returned(&self, revision: Option<u64>, elapsed: Duration) {
        self.update(revision, |row| {
            if row.receipt_to_queue_writes_us.is_some()
                && row.receipt_to_present_returned_us.is_none()
            {
                row.receipt_to_present_returned_us = Some(micros(elapsed));
            }
        });
    }

    pub(super) fn unobserved(&self, revision: Option<u64>) {
        self.update(revision, |row| {
            row.gpu_observation = "callback_registration_too_late"
        });
    }

    pub(super) fn snapshot(&self) -> Vec<RevisionTrace> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn source_bounds_exclude_unknown_clocks_without_replacing_them_with_volume_start() {
        let sane = |t| (1..i64::MAX).contains(&t);
        let source =
            RawAcquisition::from_radials(3, &[(1, 0), (2, 2000), (3, 1000), (4, i64::MAX)], sane);
        assert_eq!(source.elevation_number, 3);
        assert_eq!(source.observed_radials, 4);
        assert_eq!(source.unknown_clock_radials, 2);
        assert_eq!(source.known_interval_unix_ms, Some([1000, 2000]));
        assert_eq!(
            RawAcquisition::from_radials(3, &[(1, 0)], sane).known_interval_unix_ms,
            None
        );
    }

    pub(in crate::render) fn identity(revision: u64) -> RevisionIdentity {
        RevisionIdentity {
            receiver_pane: 1,
            site: Some("KTLX".into()),
            provider: Some("test adapter".into()),
            volume: "KTLX20261013_000000".into(),
            volume_start_unix_ms: Some(1791849600000),
            accepted_revision: revision,
            raw_acquisition: None,
        }
    }

    #[test]
    fn callbacks_follow_their_revision_and_unuploaded_updates_remain_visible() {
        let trace = RevisionTraces::default();
        for revision in 1..=3 {
            trace.accept(
                identity(revision),
                Some(Duration::from_micros(10)),
                None,
                Some(Duration::from_micros(3)),
            );
        }
        let draw = DrawIdentity {
            pane: 2,
            tilt: 1,
            moment: "REF".into(),
            product_key: None,
            column_max: false,
            clean_reflectivity: false,
            previous_visit: None,
        };
        trace.queued(Some(1), Duration::from_micros(20), Some(&draw));
        trace.queued(Some(3), Duration::from_micros(30), Some(&draw));
        trace.gpu_done(Some(3), Duration::from_micros(50));
        trace.gpu_done(Some(1), Duration::from_micros(70));
        trace.gpu_done(Some(1), Duration::from_micros(90)); // repeated observation keeps the first
        trace.present_returned(Some(2), Duration::from_micros(40)); // never queued: ignored
        trace.present_returned(Some(3), Duration::from_micros(45));
        trace.present_returned(Some(3), Duration::from_micros(99)); // the first bound stands
        let rows = trace.snapshot();
        assert_eq!(rows[1].receipt_to_present_returned_us, None);
        assert_eq!(rows[2].receipt_to_present_returned_us, Some(45));
        assert_eq!(rows[0].receipt_to_present_returned_us, None);
        assert_eq!(rows[0].receipt_to_gpu_callback_us, Some(70));
        assert_eq!(rows[2].receipt_to_gpu_callback_us, Some(50));
        assert_eq!(rows[1].receipt_to_queue_writes_us, None);
        assert_eq!(rows[0].first_2d_upload.as_ref().unwrap().pane, 2);
        assert!(rows
            .iter()
            .all(|r| r.receipt_to_visible_presentation_us.is_none()));
        let json = serde_json::to_value(&rows[1]).unwrap();
        assert!(json["first_byte_unix_ms"].is_null());
        assert!(json["receipt_to_visible_presentation_us"].is_null());
        assert!(json["presentation_unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("no compositor"));
    }

    #[test]
    fn transfer_clocks_are_recorded_as_given_and_never_invented() {
        let at = |ms| chrono::DateTime::from_timestamp_millis(ms).unwrap();
        let trace = RevisionTraces::default();
        let transfer = |first, complete, published| wxdata::live::Transfer {
            first_byte: at(first),
            complete: at(complete),
            published,
        };
        trace.accept(
            identity(1),
            None,
            Some(transfer(5_000, 5_250, Some(at(4_000)))),
            None,
        );
        trace.accept(identity(2), None, Some(transfer(5_000, 4_000, None)), None);
        trace.accept(identity(3), None, None, None);
        let rows = trace.snapshot();
        assert_eq!(rows[0].first_byte_unix_ms, Some(5_000));
        assert_eq!(rows[0].first_byte_unavailable_reason, None);
        assert_eq!(rows[0].first_byte_to_complete_us, Some(250_000));
        assert_eq!(rows[0].published_unix_ms, Some(4_000));
        assert_eq!(rows[1].first_byte_to_complete_us, None, "the clock stepped");
        assert_eq!(rows[1].published_unix_ms, None);
        assert_eq!(rows[2].first_byte_unix_ms, None);
        assert!(rows[2].first_byte_unavailable_reason.is_some());
    }

    #[test]
    fn missing_decode_work_is_null_and_measured_zero_remains_distinct() {
        let trace = RevisionTraces::default();
        trace.accept(identity(1), None, None, None);
        trace.accept(identity(2), None, None, Some(Duration::ZERO));
        let rows = serde_json::to_value(trace.snapshot()).unwrap();
        assert!(rows[0]["decode_work_us"].is_null());
        assert!(rows[0]["decode_work_unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("does not observe"));
        assert_eq!(rows[1]["decode_work_us"], 0);
        assert!(rows[1]["decode_work_unavailable_reason"].is_null());
    }

    #[test]
    fn bounded_history_and_missing_receipts_cannot_acquire_foreign_callbacks() {
        let trace = RevisionTraces::default();
        for revision in 0..=RevisionTraces::CAPACITY as u64 {
            trace.accept(identity(revision), None, None, None);
        }
        trace.gpu_done(Some(0), Duration::from_secs(1));
        trace.gpu_done(None, Duration::from_secs(2));
        let rows = trace.snapshot();
        assert_eq!(rows.len(), RevisionTraces::CAPACITY);
        assert_eq!(rows[0].identity.accepted_revision, 1);
        assert!(rows
            .iter()
            .all(|r| r.receipt_to_accept_us.is_none() && r.receipt_to_gpu_callback_us.is_none()));
        trace.queued(Some(2), Duration::from_micros(20), None);
        trace.unobserved(Some(2));
        assert_eq!(
            trace.snapshot()[1].gpu_observation,
            "callback_registration_too_late"
        );
        assert_eq!(trace.snapshot()[1].receipt_to_gpu_callback_us, None);
        assert!(
            RevisionTraces::default().snapshot().is_empty(),
            "a new subscription starts empty"
        );
    }
}
