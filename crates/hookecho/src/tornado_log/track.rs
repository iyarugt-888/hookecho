//! One tornado's track as a file other programs read: GeoJSON for GIS work, KML for Google Earth
//! and most mapping apps. Its path is a line through its verdicts, in time order; each verdict is
//! a point carrying when it was, its tier, score, rotation and lowest correlation coefficient.

use super::{Entry, Tornado};
use wxdata::gis::{Geometry, GisFeature};
use wxdata::tornado_id::Tier;

/// A history explorer track as the log keeps a tornado: its scans with a verdict, and their
/// summary. `None` when none of its scans made one.
pub fn from_history(
    site: &str,
    track: &crate::tornado_history::Track,
) -> Option<(Vec<Entry>, Tornado)> {
    let entries: Vec<Entry> = track
        .points
        .iter()
        .filter_map(|p| {
            Some(Entry {
                site: site.to_owned(),
                volume: p.volume.clone(),
                time: p.time,
                tier: p.tier?,
                score: p.score,
                lon: p.lon,
                lat: p.lat,
                vrot_ms: p.vrot_ms,
                min_cc: p.min_cc,
                logged_at: p.time,
                width: p.width,
            })
        })
        .collect();
    let first = entries.first()?;
    let last = entries.last()?;
    let peak = entries
        .iter()
        .max_by(|a, b| a.tier.cmp(&b.tier).then(a.score.total_cmp(&b.score)))?;
    let fold = |f: fn(&Entry) -> Option<f32>, pick: fn(f32, f32) -> f32| {
        entries.iter().filter_map(f).reduce(pick)
    };
    let t = Tornado {
        site: site.to_owned(),
        verdicts: (0..entries.len()).collect(),
        first: first.time,
        last: last.time,
        peak: peak.tier,
        peak_score: entries.iter().map(|e| e.score).fold(0.0, f32::max),
        peak_vrot_ms: fold(|e| e.vrot_ms, f32::max),
        min_cc: fold(|e| e.min_cc, f32::min),
        width: crate::tornado_log::width::widest(entries.iter().filter_map(|e| e.width)),
        path_km: entries
            .windows(2)
            .map(|w| crate::geo::great_circle([w[0].lon, w[0].lat], [w[1].lon, w[1].lat]).0)
            .sum(),
    };
    Some((entries, t))
}

/// A file name for it, without the extension: its radar and the minute it began.
pub fn file_stem(t: &Tornado) -> String {
    format!("tornado-{}-{}", t.site, t.first.format("%Y%m%d-%H%MZ"))
}

fn tier_key(t: Tier) -> &'static str {
    match t {
        Tier::Possible => "possible",
        Tier::Likely => "likely",
        Tier::Debris => "debris",
        Tier::Confirmed => "confirmed",
    }
}

/// The track and its verdicts as a GeoJSON FeatureCollection: the line first, then a point each.
pub fn geojson(t: &Tornado, pts: &[&Entry]) -> String {
    let mut features = Vec::with_capacity(pts.len() + 1);
    if pts.len() >= 2 {
        features.push(GisFeature {
            id: None,
            geometry: Geometry::LineString(pts.iter().map(|e| [e.lon, e.lat]).collect()),
            properties: serde_json::json!({
                "hookecho": "tornado-track",
                "site": t.site,
                "first_utc": t.first.to_rfc3339(),
                "last_utc": t.last.to_rfc3339(),
                "peak": tier_key(t.peak),
                "peak_score": t.peak_score,
                "peak_vrot_ms": t.peak_vrot_ms,
                "min_cc": t.min_cc,
                "path_km": (t.path_km * 100.0).round() / 100.0,
                "width_est_low_m": t.width.map(|w| w.low_m.round()),
                "width_est_high_m": t.width.map(|w| w.high_m.round()),
                "width_est_basis": t.width.map(|w| w.basis.label()),
                "verdicts": pts.len(),
                "note": crate::marker_words::NOT,
            })
            .as_object()
            .cloned()
            .unwrap_or_default(),
        });
    }
    for e in pts {
        features.push(GisFeature {
            id: None,
            geometry: Geometry::Point([e.lon, e.lat]),
            properties: serde_json::json!({
                "hookecho": "tornado-verdict",
                "site": e.site,
                "volume": e.volume,
                "time_utc": e.time.to_rfc3339(),
                "tier": tier_key(e.tier),
                "score": e.score,
                "vrot_ms": e.vrot_ms,
                "min_cc": e.min_cc,
                "live": e.live(),
                "width_est_low_m": e.width.map(|w| w.low_m.round()),
                "width_est_high_m": e.width.map(|w| w.high_m.round()),
                "note": crate::marker_words::NOT,
            })
            .as_object()
            .cloned()
            .unwrap_or_default(),
        });
    }
    wxdata::gis::to_geojson(&features)
}

/// A few lines about it for a message: what, where, when, how strong, and a map link to its last
/// verdict.
pub fn summary(t: &Tornado, pts: &[&Entry], tz: Option<wxdata::tz::Tz>) -> String {
    let mut out = format!(
        "{} on {} radar, {} \u{2013} {}\n",
        crate::marker_words::title(t.peak),
        t.site,
        crate::timefmt::fmt_date_clock(t.first, tz),
        crate::timefmt::fmt_clock(t.last, tz, false)
    );
    let mut facts = vec![format!(
        "{} verdict{}",
        pts.len(),
        if pts.len() == 1 { "" } else { "s" }
    )];
    if t.path_km >= 0.5 {
        facts.push(format!("{:.1} km path", t.path_km));
    }
    if let Some(v) = t.peak_vrot_ms {
        facts.push(format!("peak rotation {:.0} kt", v * 1.943_844));
    }
    if let Some(cc) = t.min_cc {
        facts.push(format!("lowest CC {cc:.2}"));
    }
    if let Some(w) = t.width {
        facts.push(format!("width {} (radar estimate)", w.text(false)));
    }
    out.push_str(&facts.join(", "));
    if let Some(e) = pts.last() {
        out.push_str(&format!(
            "\nLast at {:.3}, {:.3}: https://www.openstreetmap.org/?mlat={:.4}&mlon={:.4}#map=11/{:.4}/{:.4}",
            e.lat, e.lon, e.lat, e.lon, e.lat, e.lon
        ));
    }
    out.push_str("\nFrom HookEcho's Tornado ID, an experimental radar marker: not a warning and not a confirmed tornado.");
    out
}

/// KML colours are aabbggrr: the tiers' map inks, opaque.
fn kml_colour(t: Tier) -> &'static str {
    match t {
        Tier::Possible => "ff00d7ff",
        Tier::Likely => "ff0080ff",
        Tier::Debris => "ffff00ff",
        Tier::Confirmed => "ff0000ff",
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The track and its verdicts as KML: a styled line, and a placemark per verdict in its tier's
/// colour, each stamped with its time so Google Earth's time slider can play it back.
pub fn kml(t: &Tornado, pts: &[&Entry]) -> String {
    let title = format!(
        "{} {} \u{2013} {}",
        t.site,
        t.first.format("%Y-%m-%d %H:%MZ"),
        t.last.format("%H:%MZ")
    );
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <kml xmlns=\"http://www.opengis.net/kml/2.2\">\n<Document>\n",
    );
    out.push_str(&format!(
        "<name>{}</name>\n<description>{}</description>\n",
        escape(&title),
        crate::marker_words::NOT
    ));
    for tier in [Tier::Possible, Tier::Likely, Tier::Debris, Tier::Confirmed] {
        out.push_str(&format!(
            "<Style id=\"{k}\"><IconStyle><color>{c}</color><scale>0.8</scale>\
             <Icon><href>http://maps.google.com/mapfiles/kml/shapes/shaded_dot.png</href></Icon>\
             </IconStyle><LineStyle><color>{c}</color><width>4</width></LineStyle></Style>\n",
            k = tier_key(tier),
            c = kml_colour(tier)
        ));
    }
    if pts.len() >= 2 {
        let coords: Vec<String> = pts
            .iter()
            .map(|e| format!("{:.5},{:.5},0", e.lon, e.lat))
            .collect();
        let mut about = format!(
            "{}, {:.1} km along its verdicts",
            crate::marker_words::title(t.peak),
            t.path_km
        );
        if let Some(v) = t.peak_vrot_ms {
            about.push_str(&format!(", peak rotation {:.0} kt", v * 1.943_844));
        }
        if let Some(cc) = t.min_cc {
            about.push_str(&format!(", lowest CC {cc:.2}"));
        }
        if let Some(w) = t.width {
            about.push_str(&format!(", width {} (radar estimate)", w.text(false)));
        }
        out.push_str(&format!(
            "<Placemark><name>{}</name><description>{}</description>\
             <styleUrl>#{}</styleUrl><LineString><tessellate>1</tessellate>\
             <coordinates>{}</coordinates></LineString></Placemark>\n",
            escape(&title),
            escape(&about),
            tier_key(t.peak),
            coords.join(" ")
        ));
    }
    for e in pts {
        let mut about = format!("score {:.2}", e.score);
        if let Some(v) = e.vrot_ms {
            about.push_str(&format!(", rotation {:.0} kt", v * 1.943_844));
        }
        if let Some(cc) = e.min_cc {
            about.push_str(&format!(", lowest CC {cc:.2}"));
        }
        about.push_str(&format!(", volume {}", e.volume));
        out.push_str(&format!(
            "<Placemark><name>{} {}</name><description>{}</description>\
             <TimeStamp><when>{}</when></TimeStamp><styleUrl>#{}</styleUrl>\
             <Point><coordinates>{:.5},{:.5},0</coordinates></Point></Placemark>\n",
            e.time.format("%H:%MZ"),
            escape(crate::marker_words::title(e.tier)),
            escape(&about),
            e.time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            tier_key(e.tier),
            e.lon,
            e.lat
        ));
    }
    out.push_str("</Document>\n</kml>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;

    fn entry(mins: i64, lon: f64, tier: Tier) -> Entry {
        let time = DateTime::from_timestamp(1_369_080_000 + mins * 60, 0).unwrap();
        Entry {
            site: "KTLX".into(),
            volume: format!("KTLX20130520_{mins:02}"),
            time,
            tier,
            score: 0.6,
            lon,
            lat: 35.33,
            vrot_ms: Some(40.0),
            min_cc: Some(0.4),
            logged_at: time,
            width: None,
        }
    }

    fn sample() -> (Vec<Entry>, Tornado) {
        let es = vec![
            entry(0, -97.60, Tier::Possible),
            entry(5, -97.55, Tier::Likely),
            entry(10, -97.48, Tier::Debris),
        ];
        let refs: Vec<&Entry> = es.iter().collect();
        let t = super::super::tornadoes(&refs).remove(0);
        (es, t)
    }

    #[test]
    fn a_track_reads_back_as_a_line_and_its_verdicts() {
        let (es, t) = sample();
        let pts: Vec<&Entry> = t.verdicts.iter().map(|&i| &es[i]).collect();
        let back = wxdata::gis::parse_geojson(&geojson(&t, &pts)).unwrap();
        assert_eq!(back.len(), 4);
        match &back[0].geometry {
            Geometry::LineString(l) => assert_eq!(l.len(), 3),
            g => panic!("{g:?}"),
        }
        assert_eq!(back[0].properties["peak"], "debris");
        for f in &back {
            assert_eq!(f.properties["note"], crate::marker_words::NOT);
        }
        assert_eq!(back[3].properties["tier"], "debris");
        assert!(file_stem(&t).starts_with("tornado-KTLX-20130520-"));

        let kml = kml(&t, &pts);
        let read = wxdata::kml::parse(&kml).unwrap();
        assert_eq!(read.len(), 4, "{kml}");
        assert!(matches!(read[0].geometry, Geometry::LineString(ref l) if l.len() == 3));
        assert!(kml.contains("<when>2013-05-20T"), "{kml}");
    }

    #[test]
    fn one_verdict_is_a_point_without_a_line() {
        let es = [entry(0, -97.6, Tier::Likely)];
        let refs: Vec<&Entry> = es.iter().collect();
        let t = super::super::tornadoes(&refs).remove(0);
        let back = wxdata::gis::parse_geojson(&geojson(&t, &refs)).unwrap();
        assert_eq!(back.len(), 1);
        assert!(matches!(back[0].geometry, Geometry::Point(_)));
        assert_eq!(wxdata::kml::parse(&kml(&t, &refs)).unwrap().len(), 1);
    }

    #[test]
    fn the_summary_says_what_where_and_how_strong() {
        let (es, t) = sample();
        let pts: Vec<&Entry> = t.verdicts.iter().map(|&i| &es[i]).collect();
        let s = summary(&t, &pts, None);
        assert!(
            s.starts_with("Possible debris signature on KTLX radar"),
            "{s}"
        );
        assert!(s.contains("3 verdicts"), "{s}");
        assert!(s.contains("peak rotation 78 kt"), "{s}");
        assert!(s.contains("lowest CC 0.40"), "{s}");
        assert!(s.contains("mlat=35.3300&mlon=-97.4800"), "{s}");
    }

    #[test]
    fn a_history_track_exports_its_verdict_scans() {
        use crate::tornado_history::tests::point;
        let track = crate::tornado_history::Track {
            id: 1,
            sense: wxdata::rotation::Sense::Cyclonic,
            points: vec![
                point(1_369_080_000, -97.6, None, 0.2),
                point(1_369_080_300, -97.55, Some(Tier::Likely), 0.6),
                point(1_369_080_600, -97.5, Some(Tier::Debris), 0.8),
            ],
        };
        let (es, t) = from_history("KTLX", &track).unwrap();
        assert_eq!(es.len(), 2);
        assert_eq!(t.peak, Tier::Debris);
        assert_eq!(t.min_cc, Some(0.7));
        assert!((t.path_km - 4.6).abs() < 0.2, "{}", t.path_km);
        let none = crate::tornado_history::Track {
            points: vec![point(1_369_080_000, -97.6, None, 0.2)],
            ..track
        };
        assert!(from_history("KTLX", &none).is_none());
    }
}
