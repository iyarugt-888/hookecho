//! What the app says about an experimental tornado marker, in one place: its name, when its scan
//! was made, what it is not, and which official tornado warning covers it.
//!
//! The detector's own tier names ("Tornado confirmed") read as a statement about a tornado. They
//! are frozen with the marker that was tested (`docs/verification/marker-holdout`) and stay in the
//! files and the local API that carry them. What a person reads uses the words here.

use chrono::{DateTime, Utc};
use wxdata::detection_lineage::DetectionLineage;
use wxdata::overlay::GeoFeature;
use wxdata::tornado_id::Tier;

/// A scan that ended longer ago than this is called old beside its marker.
const OLD_MIN: i64 = 15;
/// And past this it is an archived one, given with its date. It raises no alert.
const PAST_MIN: i64 = 25;

/// What it is not, wherever a marker is opened.
pub const NOT: &str =
    "Experimental radar marker from HookEcho. Not a warning, and not a confirmed tornado.";

/// The same in one CSV field, for rows that are pasted somewhere without the app around them.
pub const NOT_CSV: &str = "experimental radar marker; not a warning or a confirmed tornado";

/// How often it was wrong (`docs/verification/marker-holdout/results.md`, any tier: found 0.18 to
/// 0.52 of the tornadoes, 0.29 to 0.71 of the markers false, in the five sets with tornadoes).
pub const HOW_SURE: &str =
    "On unseen storms with tornadoes it missed about half to four fifths of \
     them, and 3 to 7 in 10 markers had no tornado. No marker is not an all-clear.";

/// Where there is no marker to open.
pub const NO_ALL_CLEAR: &str = "No marker is not an all-clear";

pub fn title(t: Tier) -> &'static str {
    match t {
        Tier::Possible => "Possible tornado signature",
        Tier::Likely => "Likely tornado signature",
        Tier::Debris => "Possible debris signature",
        Tier::Confirmed => "Signature near a tornado report",
    }
}

/// The tier in one word.
pub fn short(t: Tier) -> &'static str {
    match t {
        Tier::Possible => "Possible",
        Tier::Likely => "Likely",
        Tier::Debris => "Debris",
        Tier::Confirmed => "Reported",
    }
}

/// The marker's letter: the tier's own, but R for one near a report, which C (confirmed) was not.
pub fn glyph(t: Tier) -> &'static str {
    match t {
        Tier::Confirmed => "R",
        _ => t.glyph(),
    }
}

/// When the scan behind a verdict ended, else the volume's own time.
pub fn scanned(l: &DetectionLineage) -> Option<DateTime<Utc>> {
    let ended = |c: &wxdata::level2::temporal::TemporalCoverage| {
        c.acquisition_range_ms()
            .and_then(|(_, end)| DateTime::from_timestamp_millis(end))
    };
    l.inputs.as_ref().and_then(ended).or(l.volume_time)
}

/// Whether a scan is too old to say anything about now, or its time is unknown.
pub fn past(scan: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    scan.is_none_or(|t| (now - t).num_minutes() > PAST_MIN)
}

/// "scan 20:16Z", "old scan 20:16Z, 18 min ago", "archived scan 2013-05-20 20:16Z".
pub fn when(scan: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(t) = scan else {
        return "scan time unknown".into();
    };
    let ago = (now - t).num_minutes();
    if past(scan, now) {
        format!("archived scan {}", t.format("%Y-%m-%d %H:%MZ"))
    } else if ago > OLD_MIN {
        format!("old scan {}, {ago} min ago", t.format("%H:%MZ"))
    } else {
        format!("scan {}", t.format("%H:%MZ"))
    }
}

/// The official tornado warning over a point, for beside the marker and before it: the text, and
/// whether there is one in effect at `at`. `warnings` is `None` when there is no list to look in.
pub fn official(
    (warnings, at): (Option<&[GeoFeature]>, DateTime<Utc>),
    lon: f64,
    lat: f64,
) -> (String, bool) {
    let over = warnings
        .unwrap_or_default()
        .iter()
        .filter(|f| f.contains(lon, lat))
        .filter_map(|f| f.alert.as_ref())
        .filter(|a| a.event.starts_with("Tornado") && a.event != "Tornado Watch")
        .filter(|a| a.expires.is_none_or(|t| t > at))
        .map(|a| a.event.as_str())
        .min();
    match over {
        Some(event) => (format!("OFFICIAL: {event} in effect here"), true),
        None if warnings.is_some() => ("No official tornado warning loaded here".into(), false),
        None => ("Official warnings not loaded".into(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIERS: [Tier; 4] = [Tier::Possible, Tier::Likely, Tier::Debris, Tier::Confirmed];

    #[test]
    fn no_marker_is_named_a_tornado_a_warning_or_confirmed() {
        for t in TIERS {
            for words in [title(t), short(t)] {
                let words = words.to_lowercase();
                assert!(!words.contains("confirmed") && !words.contains("warning"));
                assert!(!words.starts_with("tornado"));
            }
            assert!(title(t).to_lowercase().contains("signature"));
            assert_ne!(glyph(t), "C");
        }
        assert!(NOT.contains("Not a warning"));
        assert!(NOT_CSV.contains("not a warning") && !NOT_CSV.contains(','));
        assert!(HOW_SURE.contains("not an all-clear"));
    }

    #[test]
    fn a_scan_says_when_it_is_old_or_archived() {
        let t: DateTime<Utc> = "2013-05-20T20:16:00Z".parse().unwrap();
        let after = |m| t + chrono::Duration::minutes(m);
        assert_eq!(when(Some(t), after(3)), "scan 20:16Z");
        assert_eq!(when(Some(t), after(18)), "old scan 20:16Z, 18 min ago");
        assert!(!past(Some(t), after(18)));
        assert_eq!(
            when(Some(t), after(60 * 24 * 365)),
            "archived scan 2013-05-20 20:16Z"
        );
        assert!(past(Some(t), after(26)));
        assert_eq!(when(None, after(3)), "scan time unknown");
        assert!(past(None, after(3)));
    }

    /// The figures in the words are the ones in the published table.
    #[test]
    fn the_error_rates_are_the_holdouts() {
        let table = include_str!("../../../docs/verification/marker-holdout/results.md");
        let any = table.split("## Marker, any tier").nth(1).unwrap();
        let any = any.split("\n## ").next().unwrap();
        let first = |cell: &str| cell.split_whitespace().next()?.parse::<f64>().ok();
        let (mut found, mut wrong) = (Vec::new(), Vec::new());
        for row in any.lines().filter(|l| l.starts_with("| ")) {
            let cells: Vec<&str> = row.split('|').map(str::trim).collect();
            if let (Some(pod), Some(far)) = (first(cells[5]), first(cells[7])) {
                found.push(pod);
                wrong.push(far);
            }
        }
        assert_eq!(found.len(), 5);
        let span = |v: &[f64]| {
            let low = v.iter().copied().fold(1.0, f64::min);
            (low, v.iter().copied().fold(0.0, f64::max))
        };
        assert_eq!(span(&found), (0.18, 0.52));
        assert_eq!(span(&wrong), (0.29, 0.71));
    }
}
