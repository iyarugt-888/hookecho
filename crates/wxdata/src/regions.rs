//! What HookEcho can show, and where: which part of the world a view is over, whether anything
//! there would tell it about a warning, and the matrix of layers by region the app and
//! `docs/DATA.md` both print.
//!
//! The outlines are coarse on purpose. They decide wording and which feed to ask, never whether
//! a warning that did arrive is drawn.

use crate::overlay::GeoFeature;

/// `(west, south, east, north)` in degrees. A view may run past the antimeridian, so west can be
/// below -180 and east above 180.
pub type Bounds = (f64, f64, f64, f64);

/// The longitudes from `x0` to `x1` as one or two spans inside -180..=180.
pub fn lon_spans(x0: f64, x1: f64) -> Vec<(f64, f64)> {
    if !(x0.is_finite() && x1.is_finite()) || (x1 - x0).abs() >= 360.0 {
        return vec![(-180.0, 180.0)];
    }
    let (x0, x1) = (x0.min(x1), x0.max(x1));
    if x0 >= -180.0 && x1 <= 180.0 {
        return vec![(x0, x1)];
    }
    let west = wrap(x0);
    let east = west + (x1 - x0);
    if east <= 180.0 {
        vec![(west, east)]
    } else {
        vec![(west, 180.0), (-180.0, east - 360.0)]
    }
}

/// A longitude in -180..180.
fn wrap(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

/// Whether two boxes overlap, either of which may cross the antimeridian.
pub fn overlap(a: Bounds, b: Bounds) -> bool {
    a.1 <= b.3
        && a.3 >= b.1
        && lon_spans(a.0, a.2).iter().any(|p| {
            lon_spans(b.0, b.2)
                .iter()
                .any(|q| p.0 <= q.1 && p.1 >= q.0)
        })
}

/// A feature's box. A polygon over the Aleutians goes from 179 to -179, which read plainly is a
/// box round the whole world; nothing published here is really wider than half of it.
pub fn feature_bounds(f: &GeoFeature) -> Option<Bounds> {
    let (x0, y0, x1, y1) = f.bbox()?;
    if x1 - x0 <= 180.0 {
        return Some((x0, y0, x1, y1));
    }
    let lons = f.rings.iter().flatten().map(|p| p[0]);
    let west = lons.clone().filter(|x| *x >= 0.0).fold(180.0, f64::min);
    let east = lons.filter(|x| *x < 0.0).fold(-180.0, f64::max);
    Some((west, y0, east + 360.0, y1))
}

/// The columns of the matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    UnitedStates,
    Canada,
    Europe,
    /// Everywhere else, the open ocean included.
    Elsewhere,
}

impl Region {
    pub const ALL: [Self; 4] = [
        Self::UnitedStates,
        Self::Canada,
        Self::Europe,
        Self::Elsewhere,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::UnitedStates => "United States",
            Self::Canada => "Canada",
            Self::Europe => "Europe",
            Self::Elsewhere => "Elsewhere",
        }
    }
}

/// The 48 states and their coastal waters, clockwise from the Pacific end of the Canadian border.
const LOWER_48: &[[f64; 2]] = &[
    [-126.5, 48.5],
    [-123.2, 48.3],
    [-123.0, 49.0],
    [-95.2, 49.0],
    [-94.6, 48.7],
    [-89.6, 48.0],
    [-88.4, 48.3],
    [-84.8, 46.7],
    [-83.5, 45.9],
    [-82.5, 45.3],
    [-82.4, 43.0],
    [-83.1, 42.2],
    [-82.6, 41.7],
    [-79.0, 42.8],
    [-79.1, 43.4],
    [-76.6, 43.8],
    [-74.7, 45.0],
    [-71.4, 45.1],
    [-70.3, 46.2],
    [-69.2, 47.4],
    [-67.8, 47.1],
    [-67.2, 44.8],
    [-66.5, 43.8],
    [-69.0, 39.8],
    [-74.0, 34.5],
    [-79.0, 30.0],
    [-79.4, 24.8],
    [-82.5, 23.8],
    [-85.0, 27.0],
    [-96.2, 25.9],
    [-97.4, 25.9],
    [-99.1, 26.4],
    [-99.5, 27.6],
    [-101.4, 29.8],
    [-102.6, 29.7],
    [-103.2, 29.0],
    [-104.6, 29.7],
    [-106.5, 31.75],
    [-108.2, 31.8],
    [-108.2, 31.3],
    [-111.1, 31.3],
    [-114.8, 32.5],
    [-117.1, 32.5],
    [-120.5, 32.3],
    [-126.5, 40.0],
];

/// Where else the NWS issues warnings: Alaska on both sides of the antimeridian, Hawaii, Puerto
/// Rico and the U.S. Virgin Islands, Guam and the Northern Marianas, American Samoa.
const US_BOXES: &[Bounds] = &[
    (171.0, 50.5, 180.0, 56.0),
    (-180.0, 50.5, -141.0, 72.5),
    (-141.0, 54.7, -134.0, 60.2),
    (-134.0, 54.7, -130.0, 57.0),
    (-161.5, 18.0, -154.0, 23.0),
    (-68.2, 17.3, -64.4, 19.2),
    (143.5, 12.8, 147.0, 19.5),
    (-171.5, -15.0, -168.0, -13.5),
];

/// The region a point is in. Within some tens of kilometres of a border it may name the wrong side.
pub fn region_at(lon: f64, lat: f64) -> Region {
    let lon = wrap(lon);
    let within = |b: &Bounds| (b.0..=b.2).contains(&lon) && (b.1..=b.3).contains(&lat);
    if crate::overlay::point_in_ring(LOWER_48, lon, lat) || US_BOXES.iter().any(within) {
        return Region::UnitedStates;
    }
    let greenland = lat > 59.0 && lon > -60.0 || lat > 75.5 && lon > -73.0;
    if within(&(-141.0, 41.7, -52.0, 84.0)) && !greenland && (lat > 43.0 || lon < -78.0) {
        return Region::Canada;
    }
    let north_africa = lat < 37.4 && (-2.0..=11.5).contains(&lon) || lat < 35.9 && lon < 20.0;
    if within(&(-25.0, 34.5, 40.0, 72.0)) && !north_africa {
        return Region::Europe;
    }
    Region::Elsewhere
}

/// Each region a view reaches, with the share of the view (0 to 1) it fills, from a grid of
/// points over it.
pub fn regions_in(view: Bounds) -> Vec<(Region, f32)> {
    const N: usize = 9;
    let at = |a: f64, b: f64, i: usize| a + (b - a) * (i as f64 + 0.5) / N as f64;
    let mut count = [0usize; 4];
    for i in 0..N * N {
        let r = region_at(at(view.0, view.2, i % N), at(view.1, view.3, i / N));
        count[r as usize] += 1;
    }
    Region::ALL
        .into_iter()
        .zip(count)
        .filter(|(_, n)| *n > 0)
        .map(|(r, n)| (r, n as f32 / (N * N) as f32))
        .collect()
}

/// A warning feed other than the NWS's that was asked for a view and did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WarningGap {
    Canada,
    /// The MeteoAlarm services that did not answer.
    Europe(Vec<String>),
}

impl WarningGap {
    pub fn words(&self) -> String {
        match self {
            Self::Canada => "Canada's alerts did not load".into(),
            Self::Europe(who) => format!("MeteoAlarm did not load ({})", who.join(", ")),
        }
    }

    /// Whether a feature came from the feed that is missing.
    fn sent(&self, f: &GeoFeature) -> bool {
        let canada = f.alert.as_ref().and_then(|a| a.source.as_deref()) == Some(crate::eccc::NAME);
        match self {
            Self::Canada => canada,
            Self::Europe(_) => {
                !canada
                    && feature_bounds(f).is_some_and(|b| {
                        region_at((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0) == Region::Europe
                    })
            }
        }
    }
}

/// The new answer, with what a feed that failed this time sent last time and has not expired:
/// a failed refresh is not the end of a warning. A feature with no expiry is dropped, since
/// nothing would ever end it.
pub fn keep_unanswered(
    mut new: Vec<GeoFeature>,
    old: &[GeoFeature],
    gaps: &[WarningGap],
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<GeoFeature> {
    let have: std::collections::HashSet<String> = new
        .iter()
        .filter_map(|f| f.alert.as_ref().map(|a| a.id.clone()))
        .collect();
    new.extend(
        old.iter()
            .filter(|f| {
                f.alert.as_ref().is_some_and(|a| {
                    a.expires.is_some_and(|t| t > now) && !have.contains(&a.id)
                }) && gaps.iter().any(|g| g.sent(f))
            })
            .cloned(),
    );
    new
}

/// What a list of warnings over `view` leaves out, in words, or `None` when the feeds behind it
/// answered and reach all of it. `every_country` is a MeteoAlarm key; `archive` is a list of past
/// warnings, which only the U.S. has.
pub fn warning_note(
    view: Bounds,
    gaps: &[WarningGap],
    every_country: bool,
    archive: bool,
) -> Option<String> {
    let here = regions_in(view);
    let share = |r: Region| here.iter().find(|(h, _)| *h == r).map_or(0.0, |(_, s)| *s);
    let mut out: Vec<String> = Vec::new();
    if archive {
        if share(Region::UnitedStates) < 0.75 {
            out.push("Past warnings are only kept for the United States.".into());
        }
    } else {
        for g in gaps {
            out.push(format!(
                "{}: any shown are from the last answer.",
                g.words()
            ));
        }
        if share(Region::Europe) > 0.0 {
            out.push(if every_country {
                "Europe: at most 8 countries and 60 warnings are read at a time.".into()
            } else {
                format!(
                    "Europe: only {} are read.",
                    crate::meteoalarm::open_countries()
                )
            });
        }
        // Coastal views always hold some open sea.
        if share(Region::Elsewhere) > 0.99 {
            out.push(
                "HookEcho has no warning feed here. Check the national weather service.".into(),
            );
        } else if share(Region::Elsewhere) >= 0.25 {
            out.push("Part of this view has no warning feed.".into());
        }
    }
    if out.is_empty() {
        return None;
    }
    out.push("An empty list is not an all clear.".into());
    Some(out.join(" "))
}

/// One layer in the matrix: what it is in each of [`Region::ALL`], `None` where there is nothing.
pub struct Layer {
    pub name: &'static str,
    pub cells: [Option<&'static str>; 4],
    pub units: &'static str,
    /// The time shown with it.
    pub time: &'static str,
    pub credit: &'static str,
}

/// Every weather layer, by region. Say only what a feed was seen to carry.
pub const LAYERS: &[Layer] = &[
    Layer {
        name: "Warnings",
        cells: [
            Some("NWS, all states and territories"),
            Some("ECCC public alerts"),
            Some("Eleven services; MeteoAlarm's other members need a key"),
            None,
        ],
        units: "each service's own levels",
        time: "expiry, in the radar's time zone or UTC",
        credit: "NWS; ECCC; EUMETNET MeteoAlarm",
    },
    Layer {
        name: "Radar sites",
        cells: [
            Some("WSR-88D and TDWR"),
            None,
            Some("Germany and ten OPERA countries"),
            Some("Only a file you open"),
        ],
        units: "dBZ, m/s or kt, dB",
        time: "scan time",
        credit: "NOAA; DWD; EUMETNET OPERA (CC BY 4.0)",
    },
    Layer {
        name: "Radar composite",
        cells: [
            Some("MRMS"),
            Some("ECCC rain and snow; MRMS near the border"),
            Some("Germany (DWD)"),
            Some("IMERG satellite estimate, hours old"),
        ],
        units: "dBZ, mm/h",
        time: "analysis time",
        credit: "NOAA MRMS; ECCC; DWD; NASA GIBS",
    },
    Layer {
        name: "MRMS fields",
        cells: [
            Some("48 states; precipitation type also in AK, HI, PR and Guam"),
            Some("South of about 55\u{b0}N"),
            None,
            None,
        ],
        units: "each field's own, on its scale",
        time: "analysis time",
        credit: "NOAA MRMS",
    },
    Layer {
        name: "Satellite",
        cells: [
            Some("GOES-East and West"),
            Some("GOES, poor in the far north"),
            None,
            Some("GOES in the Americas, Himawari in the western Pacific"),
        ],
        units: "\u{b0}C or reflectance",
        time: "scan start",
        credit: "NOAA GOES; JMA Himawari; NASA GIBS",
    },
    Layer {
        name: "Lightning",
        cells: [
            Some("GLM flashes to about 54\u{b0}N; ground strikes in the 48 states"),
            Some("GLM flashes to about 54\u{b0}N"),
            None,
            Some("GLM flashes in the Americas"),
        ],
        units: "flashes",
        time: "flash time",
        credit: "NOAA GOES GLM; MRMS",
    },
    Layer {
        name: "Winter",
        cells: [
            Some("Severity index and snowfall analysis in the 48 states"),
            None,
            None,
            None,
        ],
        units: "impact level; inches",
        time: "valid period",
        credit: "NWS WPC; NOHRSC",
    },
    Layer {
        name: "Tropical",
        cells: [
            Some("NHC advisories and cones"),
            Some("NHC advisories and cones"),
            None,
            Some("NHC in the Atlantic and eastern Pacific; JTWC tracks elsewhere"),
        ],
        units: "kt, hPa",
        time: "advisory time",
        credit: "NHC; JTWC",
    },
    Layer {
        name: "Surface reports",
        cells: [
            Some("Airports, buoys and personal stations"),
            Some("Airports and some buoys"),
            Some("Airports and some buoys"),
            Some("Airports and some buoys"),
        ],
        units: "\u{b0}F or \u{b0}C, kt, ft",
        time: "report time",
        credit: "aviationweather.gov; NDBC",
    },
    Layer {
        name: "Aviation hazards",
        cells: [
            Some("SIGMETs, G-AIRMETs, flight restrictions and pilot reports"),
            Some("Pilot reports only"),
            Some("Pilot reports only, few"),
            Some("Pilot reports only, few"),
        ],
        units: "flight levels, ft",
        time: "valid time",
        credit: "aviationweather.gov; FAA",
    },
    Layer {
        name: "Rivers",
        cells: [Some("NWPS gauges"), None, None, None],
        units: "ft, kcfs",
        time: "reading time",
        credit: "NOAA NWPS",
    },
    Layer {
        name: "Air quality",
        cells: [
            Some("AirNow monitors, with your key"),
            Some("Those that report to AirNow, with your key"),
            None,
            Some("The few that report to AirNow, with your key"),
        ],
        units: "U.S. AQI",
        time: "hour measured",
        credit: "U.S. EPA AirNow and partners; preliminary",
    },
    Layer {
        name: "Forecast models",
        cells: [
            Some("HRRR, RAP, NAM, NBM and the global models"),
            Some("Global models; HRRR and RAP in the south"),
            Some("Global models"),
            Some("Global models"),
        ],
        units: "each field's own, on its scale",
        time: "run and valid time",
        credit: "NCEP; ECMWF; ECCC; Open-Meteo",
    },
];

/// [`LAYERS`] as the Markdown table `docs/DATA.md` carries.
pub fn markdown() -> String {
    let mut s = String::from("| Layer |");
    for r in Region::ALL {
        s += &format!(" {} |", r.label());
    }
    s += " Units | Time shown | Credit |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n";
    for l in LAYERS {
        s += &format!("| {} |", l.name);
        for c in l.cells {
            s += &format!(" {} |", c.unwrap_or("**none**"));
        }
        s += &format!(" {} | {} | {} |\n", l.units, l.time, l.credit);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::AlertInfo;

    fn around(lon: f64, lat: f64) -> Bounds {
        (lon - 1.0, lat - 0.7, lon + 1.0, lat + 0.7)
    }

    #[test]
    fn places_fall_in_their_own_region() {
        use Region::*;
        for (name, lon, lat, want) in [
            ("Oklahoma City", -97.5, 35.5, UnitedStates),
            ("Brownsville", -97.5, 26.0, UnitedStates),
            ("Seattle", -122.3, 47.6, UnitedStates),
            ("Detroit suburbs", -83.4, 42.4, UnitedStates),
            ("Buffalo", -78.8, 42.85, UnitedStates),
            ("Miami", -80.2, 25.8, UnitedStates),
            ("Caribou", -68.0, 46.9, UnitedStates),
            ("Anchorage", -149.9, 61.2, UnitedStates),
            ("Juneau", -134.4, 58.3, UnitedStates),
            ("Attu, past 180", 172.9, 52.9, UnitedStates),
            ("Honolulu", -157.9, 21.3, UnitedStates),
            ("San Juan", -66.1, 18.4, UnitedStates),
            ("Guam", 144.8, 13.4, UnitedStates),
            ("Pago Pago", -170.7, -14.3, UnitedStates),
            ("Toronto", -79.4, 43.7, Canada),
            ("Windsor", -82.9, 42.25, Canada),
            ("Vancouver", -123.1, 49.3, Canada),
            ("Winnipeg", -97.1, 49.9, Canada),
            ("Montreal", -73.6, 45.5, Canada),
            ("Halifax", -63.6, 44.6, Canada),
            ("St. John's", -52.7, 47.6, Canada),
            ("Whitehorse", -135.1, 60.7, Canada),
            ("Iqaluit", -68.5, 63.7, Canada),
            ("London", -0.1, 51.5, Europe),
            ("Berlin", 13.4, 52.5, Europe),
            ("Athens", 23.7, 38.0, Europe),
            ("Reykjavik", -21.9, 64.1, Europe),
            ("Monterrey", -100.3, 25.7, Elsewhere),
            ("Chihuahua", -106.1, 28.6, Elsewhere),
            ("Tijuana's south", -116.6, 31.9, Elsewhere),
            ("Havana", -82.4, 23.1, Elsewhere),
            ("Nuuk", -51.7, 64.2, Elsewhere),
            ("Algiers", 3.1, 36.7, Elsewhere),
            ("Tokyo", 139.7, 35.7, Elsewhere),
            ("Sydney", 151.2, -33.9, Elsewhere),
            ("Suva", 178.4, -18.1, Elsewhere),
        ] {
            assert_eq!(region_at(lon, lat), want, "{name}");
            assert_eq!(region_at(lon + 360.0, lat), want, "{name}, a turn on");
        }
    }

    #[test]
    fn every_radar_site_is_in_the_region_its_network_covers() {
        for s in crate::sites::all() {
            let r = region_at(s.longitude as f64, s.latitude as f64);
            match crate::sites::network(s.id) {
                crate::sites::Network::Dwd | crate::sites::Network::Opera => {
                    assert_eq!(r, Region::Europe, "{}", s.id)
                }
                _ => assert_eq!(r, Region::UnitedStates, "{} {}", s.id, s.city),
            }
        }
    }

    #[test]
    fn a_view_past_the_antimeridian_is_two_spans() {
        assert_eq!(lon_spans(-98.0, -97.0), [(-98.0, -97.0)]);
        assert_eq!(lon_spans(175.0, 185.0), [(175.0, 180.0), (-180.0, -175.0)]);
        assert_eq!(
            lon_spans(-185.0, -175.0),
            [(175.0, 180.0), (-180.0, -175.0)]
        );
        assert_eq!(lon_spans(190.0, 200.0), [(-170.0, -160.0)]);
        assert_eq!(lon_spans(-300.0, 300.0), [(-180.0, 180.0)]);
        assert_eq!(lon_spans(f64::NAN, 1.0), [(-180.0, 180.0)]);
        // Canada, seen from a globe turned the long way round.
        assert!(overlap(
            (240.0, 50.0, 250.0, 52.0),
            (-141.0, 41.0, -52.0, 84.0)
        ));
    }

    fn feature(ring: Vec<[f64; 2]>, source: &str, id: &str, expires: &str) -> GeoFeature {
        GeoFeature {
            rings: vec![ring],
            fill: [0; 4],
            stroke: [0; 4],
            kind: crate::overlay::FeatureKind::Warning,
            title: String::new(),
            detail: String::new(),
            alert: Some(AlertInfo {
                id: id.into(),
                source: Some(source.into()),
                expires: expires.parse().ok(),
                ..Default::default()
            }),
        }
    }

    #[test]
    fn an_aleutian_polygon_is_not_a_box_round_the_world() {
        let f = feature(
            vec![
                [179.0, 51.0],
                [-179.0, 51.0],
                [-179.0, 52.0],
                [179.0, 52.0],
            ],
            "NWS",
            "a",
            "",
        );
        let b = feature_bounds(&f).unwrap();
        assert_eq!(b, (179.0, 51.0, 181.0, 52.0));
        assert!(!overlap(b, (0.0, 50.0, 2.0, 53.0)), "not over London");
        assert!(overlap(b, (-184.0, 50.0, -178.0, 53.0)));
        assert!(overlap(b, (178.0, 50.0, 184.0, 53.0)));
    }

    #[test]
    fn an_empty_list_says_what_it_cannot_know() {
        let note = |b, gaps: &[WarningGap]| warning_note(b, gaps, false, false);
        assert_eq!(note(around(-97.5, 35.5), &[]), None, "Oklahoma City");
        assert_eq!(note(around(-106.6, 52.1), &[]), None, "Saskatoon");
        let tokyo = note(around(139.7, 35.7), &[]).unwrap();
        assert!(tokyo.contains("no warning feed here"), "{tokyo}");
        assert!(tokyo.contains("not an all clear"), "{tokyo}");
        // Berlin is in Europe, and Germany is not one of the open feeds.
        let berlin = note(around(13.4, 52.5), &[]).unwrap();
        assert!(berlin.contains("Switzerland") && berlin.contains("United Kingdom"));
        assert!(!berlin.contains("Germany"), "{berlin}");
        let down = note(around(-106.6, 52.1), &[WarningGap::Canada]).unwrap();
        assert!(
            down.starts_with("Canada's alerts did not load") && down.contains("all clear"),
            "{down}"
        );
        // A U.S. border town, half in Mexico.
        assert!(note(around(-99.5, 27.4), &[]).unwrap().contains("Part of"));
        // Past warnings are the IEM's, which are the NWS's.
        assert_eq!(
            warning_note(around(-97.5, 35.5), &[], false, true),
            None
        );
        assert!(warning_note(around(-79.4, 43.9), &[], false, true)
            .unwrap()
            .contains("only kept for the United States"));
    }

    #[test]
    fn a_failed_refresh_keeps_what_has_not_expired() {
        let now = "2026-12-31T12:00:00Z".parse().unwrap();
        let sq = |x: f64, y: f64| vec![[x, y], [x + 1.0, y], [x + 1.0, y + 1.0]];
        let (later, earlier) = ("2026-12-31T18:00:00Z", "2026-12-31T06:00:00Z");
        let old = [
            feature(sq(-106.0, 52.0), crate::eccc::NAME, "ca", later),
            feature(sq(-106.0, 52.0), crate::eccc::NAME, "ca-over", earlier),
            feature(sq(-106.0, 52.0), crate::eccc::NAME, "ca-endless", ""),
            feature(sq(8.0, 46.0), "MeteoSwiss", "ch", later),
            feature(sq(-97.0, 35.0), "NWS Norman OK", "us", later),
        ];
        let kept = |gaps: &[WarningGap]| {
            keep_unanswered(Vec::new(), &old, gaps, now)
                .iter()
                .map(|f| f.alert.as_ref().unwrap().id.clone())
                .collect::<Vec<_>>()
        };
        assert!(kept(&[]).is_empty(), "an answer replaces the last one");
        assert_eq!(kept(&[WarningGap::Canada]), ["ca"]);
        assert_eq!(
            kept(&[WarningGap::Europe(vec!["Switzerland".into()])]),
            ["ch"]
        );
        // The part that did answer wins over the copy.
        let new = vec![feature(sq(8.0, 46.0), "MeteoSwiss", "ch", later)];
        let gaps = [WarningGap::Europe(vec!["France".into()])];
        assert_eq!(keep_unanswered(new, &old, &gaps, now).len(), 1);
    }

    /// The documented table is this one. `UPDATE_DOCS=1` rewrites it.
    #[test]
    fn the_documented_matrix_is_this_one() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/DATA.md");
        let doc = std::fs::read_to_string(path).unwrap().replace('\r', "");
        let (start, end) = ("<!-- regions -->\n", "<!-- /regions -->");
        let a = doc.find(start).unwrap() + start.len();
        let b = doc.find(end).unwrap();
        if std::env::var_os("UPDATE_DOCS").is_some() {
            std::fs::write(path, format!("{}{}{}", &doc[..a], markdown(), &doc[b..])).unwrap();
            return;
        }
        assert_eq!(&doc[a..b], markdown(), "run with UPDATE_DOCS=1");
    }
}
