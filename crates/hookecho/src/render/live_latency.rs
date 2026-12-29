//! Percentiles over the bounded revision traces: one row per provider and stage, each with its
//! sample count and the clock it was read from. A percentile the sample cannot support is null.

use super::live_trace::RevisionTrace;
use std::collections::BTreeMap;

/// Both ends read from one monotonic clock on this machine.
const MONOTONIC: &str = "client monotonic clock; both ends on this machine";
/// Both ends read from this machine's UTC clock, which may be stepped between them.
const CLIENT_UTC: &str = "client UTC clock; both ends on this machine";
/// The start is another computer's clock, so its offset from ours is inside the number.
const CROSS_CLOCK: &str =
    "start on the source's UTC clock, end on this machine's; includes the unknown offset between them";

#[derive(Clone, Debug, serde::Serialize)]
pub struct StageSummary {
    pub provider: String,
    pub stage: &'static str,
    pub clock: &'static str,
    /// Revisions from this provider that measured this stage.
    pub samples: usize,
    /// Revisions from this provider that did not.
    pub not_measured: usize,
    /// Below zero proves the clocks disagree. Kept in the percentiles, never clamped.
    pub negative_samples: usize,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub unavailable_reason: Option<&'static str>,
}

/// Nearest-rank percentile of sorted samples; None until at least one sample can lie above it.
pub fn percentile(sorted: &[f64], percent: usize) -> Option<f64> {
    let need = 100_usize.div_ceil(100 - percent).max(1);
    if sorted.len() < need {
        return None;
    }
    sorted
        .get((sorted.len() * percent).div_ceil(100).max(1) - 1)
        .copied()
}

type Read = fn(&RevisionTrace) -> Option<f64>;

fn ms(us: Option<u64>) -> Option<f64> {
    us.map(|us| us as f64 / 1000.0)
}

const STAGES: [(&str, &str, Read); 9] = [
    ("last_radial_to_first_byte", CROSS_CLOCK, |r| {
        let last = r.identity.raw_acquisition.as_ref()?.last_radial_unix_ms()?;
        Some((r.first_byte_unix_ms? - last) as f64)
    }),
    ("published_to_first_byte", CROSS_CLOCK, |r| {
        Some((r.first_byte_unix_ms? - r.published_unix_ms?) as f64)
    }),
    ("first_byte_to_complete", CLIENT_UTC, |r| {
        ms(r.first_byte_to_complete_us)
    }),
    ("decode_work", MONOTONIC, |r| ms(r.decode_work_us)),
    ("receipt_to_accept", MONOTONIC, |r| {
        ms(r.receipt_to_accept_us)
    }),
    ("receipt_to_gpu_callback", MONOTONIC, |r| {
        ms(r.receipt_to_gpu_callback_us)
    }),
    ("receipt_to_present_returned", MONOTONIC, |r| {
        ms(r.receipt_to_present_returned_us)
    }),
    ("last_radial_to_accept", CROSS_CLOCK, |r| {
        let last = r.identity.raw_acquisition.as_ref()?.last_radial_unix_ms()?;
        Some((r.accepted_unix_ms - last) as f64)
    }),
    ("receipt_to_visible_presentation", MONOTONIC, |r| {
        ms(r.receipt_to_visible_presentation_us)
    }),
];

/// Summarise `traces` per provider. A stage nobody measured still has a row, with no percentiles.
pub fn summarise(traces: &[RevisionTrace]) -> Vec<StageSummary> {
    let mut providers: BTreeMap<&str, Vec<&RevisionTrace>> = BTreeMap::new();
    for trace in traces {
        providers
            .entry(trace.identity.provider.as_deref().unwrap_or("unknown"))
            .or_default()
            .push(trace);
    }
    let mut out = Vec::new();
    for (provider, rows) in providers {
        for (stage, clock, read) in STAGES {
            let mut values: Vec<f64> = rows.iter().filter_map(|row| read(row)).collect();
            values.sort_by(f64::total_cmp);
            let p99 = percentile(&values, 99);
            out.push(StageSummary {
                provider: provider.to_owned(),
                stage,
                clock,
                samples: values.len(),
                not_measured: rows.len() - values.len(),
                negative_samples: values.iter().filter(|v| **v < 0.0).count(),
                p50_ms: percentile(&values, 50),
                p95_ms: percentile(&values, 95),
                p99_ms: p99,
                max_ms: values.last().copied(),
                unavailable_reason: if values.is_empty() {
                    Some("no revision measured this stage")
                } else if p99.is_none() {
                    Some("p95 needs 20 samples and p99 needs 100")
                } else {
                    None
                },
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::live_trace::{tests::identity, RevisionTraces};
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_percentile_needs_enough_samples_to_mean_something() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&values, 50), Some(50.0));
        assert_eq!(percentile(&values, 95), Some(95.0));
        assert_eq!(percentile(&values, 99), Some(99.0));
        assert_eq!(percentile(&values[..99], 99), None);
        assert_eq!(percentile(&values[..20], 95), Some(19.0));
        assert_eq!(percentile(&values[..19], 95), None);
        assert_eq!(percentile(&values[..1], 50), None);
        assert_eq!(percentile(&[], 50), None);
    }

    #[test]
    fn providers_are_never_pooled_and_unmeasured_stages_say_so() {
        let traces = RevisionTraces::default();
        for revision in 1..=20 {
            let mut id = identity(revision);
            if revision > 15 {
                id.provider = Some("another adapter".into());
            }
            traces.accept(id, Some(Duration::from_millis(revision)), None, None);
        }
        let summary = summarise(&traces.snapshot());
        let row = |provider: &str, stage: &str| {
            summary
                .iter()
                .find(|s| s.provider == provider && s.stage == stage)
                .unwrap()
        };
        assert_eq!(row("test adapter", "receipt_to_accept").samples, 15);
        assert_eq!(row("another adapter", "receipt_to_accept").samples, 5);
        assert_eq!(
            row("another adapter", "receipt_to_accept").p50_ms,
            Some(18.0)
        );
        let visible = row("test adapter", "receipt_to_visible_presentation");
        assert_eq!((visible.samples, visible.not_measured), (0, 15));
        assert!(visible.p50_ms.is_none() && visible.unavailable_reason.is_some());
    }

    #[test]
    fn an_unknown_radial_clock_never_becomes_a_delay() {
        let traces = RevisionTraces::default();
        for (revision, unknown) in [(1, 0), (2, 0), (3, 1)] {
            let mut id = identity(revision);
            id.raw_acquisition = Some(super::super::live_trace::RawAcquisition {
                elevation_number: 1,
                observed_radials: 120,
                unknown_clock_radials: unknown,
                known_interval_unix_ms: Some([1_000, 2_000]),
            });
            traces.accept(id, None, None, None);
        }
        let summary = summarise(&traces.snapshot());
        for (stage, samples) in [
            ("last_radial_to_accept", 2),
            ("last_radial_to_first_byte", 0),
        ] {
            let row = summary.iter().find(|s| s.stage == stage).unwrap();
            assert_eq!((row.samples, row.not_measured), (samples, 3 - samples));
        }
    }

    #[test]
    fn a_source_clock_ahead_of_ours_shows_as_negative_not_zero() {
        let at = |ms| chrono::DateTime::from_timestamp_millis(ms).unwrap();
        let traces = RevisionTraces::default();
        for revision in 1..=2 {
            traces.accept(
                identity(revision),
                None,
                Some(wxdata::live::Transfer {
                    first_byte: at(1_000),
                    complete: at(1_100),
                    published: Some(at(3_000)),
                }),
                None,
            );
        }
        let summary = summarise(&traces.snapshot());
        let row = summary
            .iter()
            .find(|s| s.stage == "published_to_first_byte")
            .unwrap();
        assert_eq!((row.negative_samples, row.p50_ms), (2, Some(-2_000.0)));
        assert!(row.clock.contains("offset"));
    }
}
