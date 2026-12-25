//! SCIT storm-cell tables from the Storm Tracking Information product (NST, code 58): the
//! `STORM POSITION/FORECAST` table's current position, movement, forecast track and errors.
//!
//! Token-walkers, not fixed columns, so they survive RPG-build column drift and page splits;
//! an unparsed row is skipped and never panics. Shared by the desktop (`wxdata::level3`) and
//! the watch and car (`hookecho-lite`).

use crate::decimal;
use std::collections::HashMap;

/// A whitespace field: a numeric pair (`294/ 83`), or a forecast-gap marker.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    Pair(f32, f32),
    NoData,
    New,
}

/// True if `tok` looks like a SCIT cell id (two alphanumerics with at least one letter+digit).
pub fn is_cell_id(tok: &str) -> bool {
    tok.len() == 2
        && tok.chars().all(|c| c.is_ascii_alphanumeric())
        && tok.chars().any(|c| c.is_ascii_digit())
        && tok.chars().any(|c| c.is_ascii_alphabetic())
}

/// Collapse `294/ 83` (any run of spaces after the slash) into `294/83` so slash pairs survive
/// whitespace tokenizing.
fn collapse_slashes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '/' {
            while chars.peek() == Some(&' ') {
                chars.next();
            }
        }
    }
    out
}

/// Parse a collapsed line's whitespace tokens into ordered [`Field`]s (one per data column).
fn fields_of(line: &str) -> Vec<Field> {
    let mut out = Vec::new();
    for tok in collapse_slashes(line).split_whitespace() {
        if let Some((a, b)) = tok.split_once('/') {
            if let (Some(a), Some(b)) = (decimal::parse(a.trim()), decimal::parse(b.trim())) {
                out.push(Field::Pair(a, b));
                continue;
            }
        }
        match tok {
            "NEW" => out.push(Field::New),
            "DATA" => out.push(Field::NoData), // the leading "NO" is ignored
            _ => {}
        }
    }
    out
}

/// One row of the NST `STORM POSITION/FORECAST` table. Positions are azimuth (degrees) and
/// range (nautical miles) from the radar.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionForecast {
    /// Current position.
    pub az: f32,
    pub range: f32,
    /// The bearing the cell moves TOWARD (the table lists direction-from; flipped once here).
    pub mvt_deg: f32,
    /// Speed, knots.
    pub mvt_kt: f32,
    /// Forecast positions: (minutes ahead, az, range nm), for the 15/30/45/60-minute slots
    /// the table fills.
    pub fcst: Vec<(u16, f32, f32)>,
    /// Forecast and mean error, nautical miles.
    pub fcst_err: f32,
    pub mean_err: f32,
}

/// Parse the `STORM POSITION/FORECAST` table into per-cell current position, movement, forecast
/// track (15/30/45/60 min), and error metrics.
pub fn parse_position_forecast(tabular: &str) -> HashMap<String, PositionForecast> {
    let mut out = HashMap::new();
    for line in tabular.lines() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        // Rows look like: `P  O7  294/ 83  202/ 15  297/ 83 ...  0.5/ 0.6`.
        let id = toks.iter().find(|t| is_cell_id(t));
        let Some(&id) = id else { continue };
        let fields = fields_of(line);
        // cur, mvt, f15, f30, f45, f60, err = 7 columns.
        if fields.len() < 7 {
            continue;
        }
        let Field::Pair(az, range) = fields[0] else {
            continue;
        };
        let Field::Pair(mvt_deg, mvt_kt) = fields[1] else {
            continue;
        };
        // P58 encodes MOVEMENT as direction-FROM (meteorological convention, like a wind):
        // a cell moving due east is listed as 270°. Everything downstream (arrival cones,
        // chase HUD, rain-arrival, follow prediction) treats mvt_deg as the bearing the cell
        // moves TOWARD, so flip it here once. Verified against real products — e.g. O7 in
        // the test table below moves ~022° while the raw table says 202°.
        let mvt_deg = (mvt_deg + 180.0).rem_euclid(360.0);
        let mut fcst = Vec::new();
        for (slot, min) in [15u16, 30, 45, 60].iter().enumerate() {
            if let Field::Pair(a, r) = fields[2 + slot] {
                fcst.push((*min, a, r));
            }
        }
        let Field::Pair(fcst_err, mean_err) = fields[6] else {
            continue;
        };
        out.insert(
            id.to_string(),
            PositionForecast {
                az,
                range,
                mvt_deg,
                mvt_kt,
                fcst,
                fcst_err,
                mean_err,
            },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_nst_table_gives_every_moving_cell_its_track() {
        // KTLX NST, 2020-03-31 00:02:54Z: ten cells over two table pages, M9 just born.
        let raw = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/nst_tlx.l3"
        ))
        .unwrap();
        let p = crate::decode(&raw).unwrap();
        let m = parse_position_forecast(p.tabular.as_deref().unwrap());
        assert_eq!(m.len(), 9, "every cell but the new one");
        assert!(!m.contains_key("M9"), "a NEW cell has no movement yet");
        for c in p.cells.iter().filter(|c| c.id != "M9") {
            assert!(m.contains_key(&c.id), "{} has a row", c.id);
        }
        let g9 = &m["G9"];
        assert_eq!((g9.az, g9.range), (44.0, 66.0));
        // 231° is the direction the cell comes from; it heads 051°.
        assert_eq!((g9.mvt_deg, g9.mvt_kt), (51.0, 44.0));
        assert_eq!(
            g9.fcst,
            vec![
                (15, 45.0, 77.0),
                (30, 46.0, 88.0),
                (45, 46.0, 99.0),
                (60, 47.0, 110.0)
            ]
        );
        // T3 is on the second page; E9's track stops after 15 minutes.
        assert_eq!(m["T3"].fcst.len(), 4);
        assert_eq!(m["E9"].fcst, vec![(15, 93.0, 46.0)]);
    }
}
