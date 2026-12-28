//! What the archive event browser knows and remembers: an interval of the archive with one or two
//! radars, how a day and a clock time read where the radar stands, and how well a scan matches a
//! requested time. No drawing and no I/O; `app::archive_replay` puts it to work.

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone as _, Utc};
use serde::{Deserialize, Serialize};
use wxdata::archive_inventory::StoredVolume;
use wxdata::tz::Tz;

/// Events kept under "Recent".
const RECENT: usize = 8;
/// The longest interval one replay may span. A day of scans is about two gigabytes.
pub const LONGEST: Duration = Duration::hours(12);
pub const SHORTEST: Duration = Duration::minutes(10);

/// Minutes a second radar's scan may be off the requested time, as offered.
pub const TOLERANCES: [u16; 6] = [1, 2, 3, 5, 10, 15];

/// A stretch of the archive to replay. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub name: String,
    pub site: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner: Option<String>,
    pub from: i64,
    pub to: i64,
    /// The time asked for, or the scan it was left at.
    pub at: i64,
    #[serde(default = "tolerance")]
    pub tolerance_min: u16,
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
    /// The saved case it is played from, never the network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline: Option<String>,
}

fn tolerance() -> u16 {
    5
}

fn utc(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap_or_default()
}

impl Event {
    pub fn from(&self) -> DateTime<Utc> {
        utc(self.from)
    }
    pub fn to(&self) -> DateTime<Utc> {
        utc(self.to)
    }
    pub fn at(&self) -> DateTime<Utc> {
        utc(self.at)
    }
    pub fn reach(&self) -> Duration {
        Duration::minutes(i64::from(self.tolerance_min))
    }

    /// The interval in order, no longer than allowed, with the requested time in it, and only
    /// what the archive can have. A saved file can say anything.
    pub fn tidy(mut self, now: DateTime<Utc>) -> Self {
        let first = wxdata::level2::ARCHIVE_START
            .and_time(NaiveTime::MIN)
            .and_utc()
            .timestamp();
        let now = now.timestamp();
        let (a, b) = (self.from.min(self.to), self.from.max(self.to));
        self.from = a.clamp(first, now - SHORTEST.num_seconds());
        self.to = b.clamp(
            self.from + SHORTEST.num_seconds(),
            self.from + LONGEST.num_seconds(),
        );
        self.to = self.to.min(now.max(self.from + SHORTEST.num_seconds()));
        self.at = self.at.clamp(self.from, self.to);
        self.tolerance_min = self.tolerance_min.clamp(1, 60);
        self.site = self.site.to_ascii_uppercase();
        self.partner = self
            .partner
            .map(|p| p.to_ascii_uppercase())
            .filter(|p| *p != self.site)
            .filter(|p| wxdata::sites::is_nexrad(p) || wxdata::sites::is_local(p));
        self
    }

    /// The same stretch of the same radars, whatever it is called and wherever it was left.
    fn same_place(&self, o: &Self) -> bool {
        (&self.site, &self.partner, self.from, self.to, &self.offline)
            == (&o.site, &o.partner, o.from, o.to, &o.offline)
    }
}

/// The screen as it was before a replay, to go back to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Before {
    pub workspace: crate::workspace::Workspace,
    pub strict: bool,
}

/// What the browser remembers, on this device only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchivePrefs {
    /// Read and enter times in UTC rather than the radar's own clock.
    pub utc: bool,
    pub tolerance_min: u16,
    pub looped: bool,
    pub speed: f32,
    /// Newest first. The first is the one to resume, at its `at`.
    pub recent: Vec<Event>,
    /// The most the saved cases may take, in gigabytes.
    pub offline_gb: u16,
    /// The map to keep with the next saved case.
    pub map: crate::map_pack::MapChoice,
    /// The areas saved for themselves.
    pub areas: crate::map_pack::AreaChoice,
    /// Set while a replay is up. Still here at start, the app was closed during one.
    pub before: Option<Box<Before>>,
}

impl Default for ArchivePrefs {
    fn default() -> Self {
        Self {
            utc: false,
            tolerance_min: tolerance(),
            looped: true,
            speed: 4.0,
            recent: Vec::new(),
            offline_gb: if cfg!(target_os = "android") { 2 } else { 5 },
            map: Default::default(),
            areas: Default::default(),
            before: None,
        }
    }
}

impl ArchivePrefs {
    /// Put `e` at the top of the recent ones.
    pub fn opened(&mut self, e: Event) {
        self.recent.retain(|r| !r.same_place(&e));
        self.recent.insert(0, e);
        self.recent.truncate(RECENT);
    }
}

/// How a radar's nearest scan stands to a requested time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    /// It began at that very second.
    Exact,
    /// It began this much later (or earlier, negative), within the tolerance.
    Nearest(Duration),
    /// Nothing within the tolerance. With how far off the nearest one is, if there is any.
    Unavailable(Option<Duration>),
}

impl Match {
    pub fn of(scan: Option<DateTime<Utc>>, at: DateTime<Utc>, reach: Duration) -> Self {
        match scan.map(|t| t - at) {
            None => Match::Unavailable(None),
            Some(d) if d.num_seconds() == 0 => Match::Exact,
            Some(d) if d.abs() <= reach => Match::Nearest(d),
            Some(d) => Match::Unavailable(Some(d)),
        }
    }

    pub fn word(self) -> String {
        match self {
            Match::Exact => "exact".into(),
            Match::Nearest(d) => format!("nearest, {}", offset(d)),
            Match::Unavailable(None) => "unavailable".into(),
            Match::Unavailable(Some(d)) => format!("unavailable, nearest is {}", offset(d)),
        }
    }
}

/// `"42 s later"`, `"3 min 20 s earlier"`, `"14 min later"`.
pub fn offset(d: Duration) -> String {
    let s = d.num_seconds();
    let way = if s < 0 { "earlier" } else { "later" };
    match s.abs() {
        s @ 0..=119 => format!("{s} s {way}"),
        s @ 120..=599 if s % 60 != 0 => format!("{} min {} s {way}", s / 60, s % 60),
        s @ 120..=7199 => format!("{} min {way}", (s + 30) / 60),
        s => format!("{:.1} h {way}", s as f64 / 3600.0),
    }
}

/// `"May 20, 2013, 3:12 PM CDT"`, or `"2013-05-20 20:12Z"`: with the year, which is what tells an
/// archive from today.
pub fn stamp(t: DateTime<Utc>, tz: Option<Tz>) -> String {
    match tz {
        Some(tz) => t
            .with_timezone(&tz)
            .format("%b %-d, %Y, %-I:%M %p %Z")
            .to_string(),
        None => crate::timefmt::fmt_date_clock(t, None),
    }
}

/// The scan nearest `at`.
pub fn nearest(volumes: &[StoredVolume], at: DateTime<Utc>) -> Option<usize> {
    (0..volumes.len()).min_by_key(|&i| (volumes[i].time - at).abs())
}

/// Scans per bin of `[from, to)`.
pub fn density(
    volumes: &[StoredVolume],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    bins: usize,
) -> Vec<u16> {
    let mut out = vec![0; bins];
    let span = (to - from).num_seconds().max(1);
    for v in volumes {
        let s = (v.time - from).num_seconds();
        if s >= 0 && s < span {
            out[(s * bins as i64 / span) as usize] += 1;
        }
    }
    out
}

/// A clock reading somewhere, as the instants it can mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    One(DateTime<Utc>),
    /// The clocks went back over it: it came twice.
    Twice(DateTime<Utc>, DateTime<Utc>),
    /// The clocks went forward over it: it never was. With the first instant after.
    Never(DateTime<Utc>),
}

impl Reading {
    /// The first (or only) instant it means.
    pub fn first(self) -> DateTime<Utc> {
        match self {
            Reading::One(t) | Reading::Twice(t, _) | Reading::Never(t) => t,
        }
    }
}

/// What `clock` on `day` means where the radar stands (`None`: in UTC).
pub fn reading(day: NaiveDate, clock: NaiveTime, tz: Option<Tz>) -> Reading {
    let naive = day.and_time(clock);
    let Some(tz) = tz else {
        return Reading::One(naive.and_utc());
    };
    match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(t) => Reading::One(t.to_utc()),
        chrono::LocalResult::Ambiguous(a, b) => Reading::Twice(a.to_utc(), b.to_utc()),
        chrono::LocalResult::None => {
            let after = (1..=180).find_map(|m| {
                tz.from_local_datetime(&(naive + Duration::minutes(m)))
                    .earliest()
            });
            Reading::Never(after.map_or(naive.and_utc(), |t| t.to_utc()))
        }
    }
}

/// The instants `day` runs from and to where the radar stands: 23 or 25 hours when the clocks
/// change.
pub fn day_span(day: NaiveDate, tz: Option<Tz>) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = |d| reading(d, NaiveTime::MIN, tz).first();
    (start(day), start(day.succ_opt().unwrap_or(day)))
}

/// The calendar day `t` falls on where the radar stands.
pub fn day_of(t: DateTime<Utc>, tz: Option<Tz>) -> NaiveDate {
    tz.map_or(t.date_naive(), |tz| t.with_timezone(&tz).date_naive())
}

/// `20:12`, `2012`, `8:12 pm`, `8:12:30p`, `8 pm`.
pub fn parse_clock(text: &str) -> Option<NaiveTime> {
    let t = text.trim().to_ascii_lowercase();
    let (t, half) = match t.trim_end_matches('m').trim_end().strip_suffix(['a', 'p']) {
        Some(rest) => (rest.trim_end(), t.contains('p').then_some(12).or(Some(0))),
        None => (t.trim_end_matches('z'), None),
    };
    let parts: Vec<&str> = if t.contains(':') {
        t.split(':').collect()
    } else if t.len() == 4 && t.is_ascii() {
        vec![&t[..2], &t[2..]]
    } else {
        vec![t]
    };
    if parts.len() > 3 || (parts.len() == 1 && half.is_none()) {
        return None;
    }
    let mut n = [0u32; 3];
    for (n, p) in n.iter_mut().zip(&parts) {
        if p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n = p.parse().ok()?;
    }
    if let Some(add) = half {
        if !(1..=12).contains(&n[0]) {
            return None;
        }
        n[0] = n[0] % 12 + add;
    }
    NaiveTime::from_hms_opt(n[0], n[1], n[2])
}

/// `(id, city, km)` of the archive's radars nearest a place, nearest first.
pub fn radars_near(lon: f64, lat: f64, n: usize) -> Vec<(&'static str, String, f64)> {
    let mut all: Vec<_> = wxdata::sites::all()
        .filter(|s| wxdata::sites::is_nexrad(s.id))
        .map(|s| {
            let km = km(lon, lat, f64::from(s.longitude), f64::from(s.latitude));
            (s.id, format!("{}, {}", s.city, s.state), km)
        })
        .collect();
    all.sort_by(|a, b| a.2.total_cmp(&b.2));
    all.truncate(n);
    all
}

fn km(lon: f64, lat: f64, lon2: f64, lat2: f64) -> f64 {
    let (a, b) = (lat.to_radians(), lat2.to_radians());
    let h = ((b - a) / 2.0).sin().powi(2)
        + a.cos() * b.cos() * ((lon2 - lon).to_radians() / 2.0).sin().powi(2);
    2.0 * 6371.0 * h.sqrt().min(1.0).asin()
}

/// The archive's radars whose id, city or state `query` names.
pub fn radars_named(query: &str, n: usize) -> Vec<(&'static str, String)> {
    let q = query.trim().to_ascii_lowercase();
    if q.len() < 2 {
        return Vec::new();
    }
    let mut hits: Vec<(u8, &'static str, String)> = wxdata::sites::all()
        .filter(|s| wxdata::sites::is_nexrad(s.id) || wxdata::sites::is_local(s.id))
        .filter_map(|s| {
            let (id, city) = (s.id.to_ascii_lowercase(), s.city.to_ascii_lowercase());
            let whole = format!("{city}, {}", s.state.to_ascii_lowercase());
            let rank = match () {
                _ if id == q || id.strip_prefix('k') == Some(&q) => 0,
                _ if id.starts_with(&q) || city.starts_with(&q) => 1,
                _ if whole.contains(&q) => 2,
                _ => return None,
            };
            Some((rank, s.id, format!("{}, {}", s.city, s.state)))
        })
        .collect();
    hits.sort();
    hits.truncate(n);
    hits.into_iter().map(|(_, id, at)| (id, at)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }
    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }
    fn event() -> Event {
        Event {
            name: "Moore".into(),
            site: "KTLX".into(),
            partner: Some("KINX".into()),
            from: at("2013-05-20T19:40:00Z").timestamp(),
            to: at("2013-05-20T20:25:00Z").timestamp(),
            at: at("2013-05-20T20:12:00Z").timestamp(),
            tolerance_min: 5,
            lon: -97.5,
            lat: 35.3,
            zoom: 9.0,
            offline: None,
        }
    }

    /// The day the clocks change is 23 or 25 hours long, and starts and ends where it should.
    #[test]
    fn a_local_day_is_as_long_as_it_was() {
        let tz = wxdata::tz::site_tz("KTLX");
        let hours = |d| {
            let (a, b) = day_span(d, tz);
            (b - a).num_hours()
        };
        assert_eq!(hours(day(2013, 5, 20)), 24);
        assert_eq!(hours(day(2013, 3, 10)), 23);
        assert_eq!(hours(day(2013, 11, 3)), 25);
        assert_eq!(
            day_span(day(2013, 5, 20), tz).0,
            at("2013-05-20T05:00:00Z"),
            "midnight in Oklahoma"
        );
        // The storm's evening is one local day and two UTC ones.
        assert_eq!(
            day_of(at("2013-06-01T01:00:00Z"), tz),
            day(2013, 5, 31),
            "El Reno, after midnight UTC"
        );
    }

    #[test]
    fn a_time_the_clocks_skip_or_repeat_says_so() {
        let tz = wxdata::tz::site_tz("KTLX");
        let half = |h| NaiveTime::from_hms_opt(h, 30, 0).unwrap();
        assert_eq!(
            reading(day(2013, 11, 3), half(1), tz),
            Reading::Twice(at("2013-11-03T06:30:00Z"), at("2013-11-03T07:30:00Z"))
        );
        assert_eq!(
            reading(day(2013, 3, 10), half(2), tz),
            Reading::Never(at("2013-03-10T08:00:00Z")),
            "half past two never was; three o'clock CDT came next"
        );
        assert_eq!(
            reading(day(2013, 11, 3), half(1), None),
            Reading::One(at("2013-11-03T01:30:00Z"))
        );
    }

    #[test]
    fn a_clock_is_read_as_people_type_it() {
        let t = |h, m, s| NaiveTime::from_hms_opt(h, m, s);
        for (text, want) in [
            ("20:12", t(20, 12, 0)),
            ("2012", t(20, 12, 0)),
            ("20:12Z", t(20, 12, 0)),
            ("8:12 pm", t(20, 12, 0)),
            ("8:12:30p", t(20, 12, 30)),
            ("12:05 AM", t(0, 5, 0)),
            ("12 pm", t(12, 0, 0)),
            ("25:00", None),
            ("13 pm", None),
            ("8", None),
            ("", None),
            ("né:12", None),
        ] {
            assert_eq!(parse_clock(text), want, "{text}");
        }
    }

    #[test]
    fn a_match_is_exact_nearest_or_nothing() {
        let t = at("2013-05-20T20:12:00Z");
        let reach = Duration::minutes(5);
        let of = |s: i64| Match::of(Some(t + Duration::seconds(s)), t, reach);
        assert_eq!(of(0), Match::Exact);
        assert_eq!(of(-42).word(), "nearest, 42 s earlier");
        assert_eq!(of(300).word(), "nearest, 5 min later");
        assert_eq!(of(301).word(), "unavailable, nearest is 5 min 1 s later");
        assert_eq!(Match::of(None, t, reach).word(), "unavailable");
    }

    /// Whatever a file says, what is opened is an interval the archive can have.
    #[test]
    fn an_event_from_a_file_is_put_in_order() {
        let now = at("2026-01-01T00:00:00Z");
        let e = event();
        assert_eq!(e.clone().tidy(now), e);
        let back = Event {
            from: e.to,
            to: e.from,
            at: 0,
            ..e.clone()
        };
        let t = back.tidy(now);
        assert_eq!((t.from, t.to, t.at), (e.from, e.to, e.from));
        let wild = Event {
            from: i64::MIN,
            to: i64::MAX,
            partner: Some("ktlx".into()),
            tolerance_min: 0,
            ..e.clone()
        };
        let t = wild.tidy(now);
        assert_eq!(t.to - t.from, LONGEST.num_seconds());
        assert_eq!((t.partner, t.tolerance_min), (None, 1));
        let future = Event {
            from: now.timestamp() + 999,
            to: now.timestamp() + 9999,
            ..e
        };
        let t = future.tidy(now);
        assert!(t.to <= now.timestamp() && t.from < t.to);
    }

    #[test]
    fn a_reopened_event_moves_up_rather_than_twice_in_the_list() {
        let mut p = ArchivePrefs::default();
        let e = event();
        p.opened(e.clone());
        p.opened(Event {
            site: "KINX".into(),
            partner: None,
            ..e.clone()
        });
        let left = Event { at: e.at + 60, ..e };
        p.opened(left.clone());
        assert_eq!(p.recent.len(), 2);
        assert_eq!(p.recent[0], left);
    }

    #[test]
    fn radars_are_found_by_id_city_and_place() {
        assert_eq!(radars_named("tlx", 5)[0].0, "KTLX");
        assert!(radars_named("tulsa", 5).iter().any(|r| r.0 == "KINX"));
        assert!(radars_named("k", 5).is_empty());
        let near = radars_near(-97.48, 35.34, 3);
        assert_eq!(near[0].0, "KTLX");
        assert!(near[0].2 < 30.0 && near[1].2 > near[0].2);
    }
}
