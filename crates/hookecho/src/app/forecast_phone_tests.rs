//! The point forecast on a phone: three shapes of screen, late and missing answers, and what
//! opening it asks of the network. See `phone_rig_tests` for how to run these.
use super::*;
use chrono::TimeZone;

const A: (f64, f64) = (-97.3, 35.3);
const B: (f64, f64) = (-97.9, 35.9);

/// The hosts model files come from.
const MODELS: [&str; 9] = [
    "noaa-hrrr",
    "noaa-rap",
    "noaa-nam",
    "noaa-nbm",
    "noaa-gfs",
    "noaa-gefs",
    "nomads.",
    "ecmwf",
    "dd.weather",
];

fn models(log: &[String]) -> usize {
    log.iter()
        .filter(|p| MODELS.iter().any(|m| p.contains(m)))
        .count()
}

/// The forecast page's own requests, in order, without the hosts.
fn point(log: &[String]) -> Vec<String> {
    log.iter()
        .filter(|p| {
            p.contains("/points/")
                || p.contains("/gridpoints/")
                || p.contains("/stations")
                || p.contains("open-meteo")
        })
        .map(|p| p.split('?').next().unwrap().to_string())
        .collect()
}

/// A place the NWS answers for: its grid named `grid`, `temp` °F at noon, everything from `t0`.
struct Nws<'a> {
    at: (f64, f64),
    grid: &'a str,
    zone: &'a str,
    temp: i32,
    t0: DateTime<Utc>,
}

impl Nws<'_> {
    fn points(&self) -> String {
        let g = self.grid;
        serde_json::json!({"properties": {
            "cwa": g, "timeZone": self.zone,
            "forecast": format!("https://api.weather.gov/gridpoints/{g}/forecast"),
            "forecastHourly": format!("https://api.weather.gov/gridpoints/{g}/hourly"),
            "observationStations": format!("https://api.weather.gov/gridpoints/{g}/stations"),
        }})
        .to_string()
    }

    fn hourly(&self) -> String {
        let rows: Vec<_> = (0..60)
            .map(|h| {
                let t = self.t0 + chrono::Duration::hours(h);
                let swing = ((h as f64 / 24.0) * std::f64::consts::TAU).sin() * 9.0;
                serde_json::json!({
                    "startTime": t.to_rfc3339(), "temperature": self.temp + swing as i32,
                    "probabilityOfPrecipitation": {"value": if (5..11).contains(&(h % 24)) {60} else {10}},
                    "windSpeed": format!("{} mph", 8 + h % 12), "windDirection": "SSW",
                    "shortForecast": if h % 3 == 0 {"Showers And Thunderstorms Likely"} else {"Partly Sunny"},
                    "isDaytime": true,
                })
            })
            .collect();
        serde_json::json!({"properties": {"updateTime": self.t0.to_rfc3339(), "periods": rows}})
            .to_string()
    }

    fn daily(&self) -> String {
        let names = [
            "This Afternoon",
            "Tonight",
            "Thursday",
            "Thursday Night",
            "Washington's Birthday",
            "Washington's Birthday Night",
            "Saturday",
            "Saturday Night",
        ];
        let rows: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                serde_json::json!({
                    "startTime": (self.t0 + chrono::Duration::hours(12 * i as i64)).to_rfc3339(),
                    "name": name, "temperature": self.temp - (i as i32 % 2) * 15,
                    "probabilityOfPrecipitation": {"value": i * 10}, "windSpeed": "10 to 20 mph",
                    "windDirection": "SSW", "isDaytime": i % 2 == 0,
                    "shortForecast": if i % 2 == 0 {
                        "Chance Showers And Thunderstorms then Showers And Thunderstorms Likely"
                    } else { "Mostly Cloudy" },
                })
            })
            .collect();
        serde_json::json!({"properties": {"updateTime": self.t0.to_rfc3339(), "periods": rows}})
            .to_string()
    }

    fn stations(&self) -> String {
        serde_json::json!({"features": [{
            "geometry": {"coordinates": [self.at.0, self.at.1]},
            "properties": {"stationIdentifier": format!("K{}", self.grid), "name": "Airport"},
        }]})
        .to_string()
    }

    fn observed(&self, at: DateTime<Utc>) -> String {
        serde_json::json!({"features": [{"properties": {
            "timestamp": at.to_rfc3339(), "temperature": {"value": 21.0},
            "dewpoint": {"value": 14.0}, "relativeHumidity": {"value": 64.0},
            "windSpeed": {"value": 22.0}, "windDirection": {"value": 200.0},
            "windGust": {"value": 40.0}, "seaLevelPressure": {"value": 101300.0},
        }}]})
        .to_string()
    }

    fn put(&self, f: &Feeds) {
        let g = self.grid;
        f.on(
            &format!("/points/{:.4},{:.4}", self.at.1, self.at.0),
            200,
            self.points(),
        );
        f.on(&format!("/gridpoints/{g}/forecast"), 200, self.daily());
        f.on(&format!("/gridpoints/{g}/hourly"), 200, self.hourly());
        f.on(&format!("/gridpoints/{g}/stations"), 200, self.stations());
        f.on(
            &format!("/stations/K{g}/observations"),
            200,
            self.observed(self.t0),
        );
    }
}

/// The page's own clock, and everything the fixtures say, `at`.
fn clock(at: &str) -> DateTime<Utc> {
    let t = at.parse().unwrap();
    crate::app::point_forecast::TEST_CLOCK.with(|c| c.set(Some(t)));
    t
}

/// Two hours into a fixture that begins at noon in Oklahoma, a December day.
fn afternoon() -> DateTime<Utc> {
    clock("2035-12-12T20:10:00Z") - chrono::Duration::minutes(130)
}

const OPEN: &str = "Point forecast at map center";

fn center(p: &mut Phone, at: (f64, f64)) {
    let c = crate::render::mercator::lonlat_to_world(at.0, at.1);
    let view = &mut p.rig.app.views[0];
    view.camera.center = (c.0, c.1);
}

/// Open the forecast at `at` as a finger does.
fn open(p: &mut Phone, at: (f64, f64)) {
    center(p, at);
    p.tap(OPEN);
    assert!(p.rig.app.forecast_open);
}

fn whole(p: &Phone) -> bool {
    matches!(
        p.rig.app.forecast_state,
        crate::ui::forecast_window::State::Ready(_)
    ) && p.rig.app.forecast_rx.is_none()
        && p.rig.app.forecast_obs_rx.is_none()
}

/// The middle of the page, for a finger to scroll it by.
fn middle(p: &Phone) -> egui::Pos2 {
    let page = p
        .items
        .iter()
        .find(|i| i.role == Role::Window && i.name == "Forecast");
    page.expect("the page").rect.center() + egui::vec2(0.0, 30.0)
}

/// Scroll the page to its end, and return every text on the way. Nothing may be cut off at the
/// side but the cards of the hours, which scroll sideways themselves.
fn read_through(p: &mut Phone, shot: &str) -> Vec<String> {
    let mut seen = p.texts.clone();
    for step in 0..40 {
        let page = p
            .items
            .iter()
            .find(|i| i.role == Role::Window && i.name == "Forecast");
        let page = page.expect("the page").rect;
        for (text, _, rect) in &p.cut {
            let in_cards = text.contains("precip\n") || text.contains("% precip");
            assert!(
                in_cards || !page.intersects(*rect),
                "{shot}: cut off at the side: {text:?} {rect:?}"
            );
        }
        if step < 2 {
            p.shot(&format!("{shot}-{step}"));
        }
        let before = p.texts.clone();
        p.scroll(page.center(), -page.height() * 0.45);
        if p.texts == before {
            break;
        }
        seen.extend(p.texts.iter().cloned());
    }
    seen
}

/// The control whose name begins so: some end in a size.
fn named(p: &Phone, start: &str) -> String {
    let item = p
        .items
        .iter()
        .find(|i| i.clickable() && i.name.starts_with(start));
    item.unwrap_or_else(|| panic!("no {start:?} among {:#?}", p.names()))
        .name
        .clone()
}

fn has(texts: &[String], what: &str) -> bool {
    texts.iter().any(|t| t.contains(what))
}

/// Portrait, a narrow split screen and landscape, with a phone's system bars: everything can be
/// read, in the units asked for, and opening it asked for the forecast and nothing else.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_fits_three_screens() {
    let feeds = Feeds::start();
    let a = Nws {
        at: A,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0: afternoon(),
    };
    a.put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rest(5);
    feeds.take();
    open(&mut p, A);
    p.until("the forecast", whole);
    p.rest(30);
    let log = feeds.take();
    println!("an ordinary open: {:#?}", point(&log));
    assert_eq!(models(&log), 0, "{log:?}");
    assert_eq!(point(&log).len(), 5, "{log:?}");
    assert!(p.find("Center on my location").is_some());
    p.shot("portrait-half");
    for (name, size, insets) in [
        ("portrait", (390.0, 844.0), [0.0, 47.0, 0.0, 34.0]),
        ("split", (320.0, 480.0), [0.0, 0.0, 0.0, 24.0]),
        ("landscape", (844.0, 390.0), [47.0, 0.0, 47.0, 21.0]),
    ] {
        for unit in [
            crate::settings::TempUnit::Fahrenheit,
            crate::settings::TempUnit::Celsius,
        ] {
            p.rig.app.settings.temp_unit = unit;
            p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
            p.insets = insets;
            p.turn(size.0, size.1);
            for _ in 0..40 {
                let at = middle(&p);
                p.scroll(at, 90.0);
                if p.says("35.300, -97.300") && p.says("Observed Dec 12") {
                    break;
                }
            }
            if name == "split" {
                assert!(p.find("Center on my location").is_none());
                assert!(p.find("Show the map tools").is_none());
            }
            let f = unit == crate::settings::TempUnit::Fahrenheit;
            let seen = read_through(&mut p, &format!("{name}-{}", if f { "f" } else { "c" }));
            for want in [
                "Observed Dec 12, 12:00 PM CST",
                "Hourly forecast issued Dec 12, 12:00 PM CST",
                "Showers And Thunderstorms Likely · Wind SSW 10 to 20 mph",
                "Washington's Birthday Night",
                if f {
                    "70°F · dew 57°F"
                } else {
                    "21°C · dew 14°C"
                },
                "No model is downloaded until you ask.",
                "Load GEFS ensemble guidance",
            ] {
                assert!(has(&seen, want), "{name}: no {want:?} in {seen:#?}");
            }
            // The other unit is nowhere on the page.
            let other = if f { "°C" } else { "°F" };
            assert!(!has(&seen, other), "{name}: {other} in {seen:#?}");
        }
    }
    assert_eq!(models(&feeds.take()), 0);
    // A finger that starts on the row of hours moves the page up and down, and the row sideways.
    p.insets = [0.0, 0.0, 0.0, 24.0];
    p.turn(320.0, 480.0);
    let card = |p: &Phone| {
        let card = p.items.iter().find(|i| i.name.contains("2:00 PM CST\n"));
        card.unwrap().rect
    };
    for _ in 0..40 {
        let (at, off) = (middle(&p), card(&p).center().y - middle(&p).y);
        if off.abs() < 20.0 {
            break;
        }
        p.scroll(at, (-off).clamp(-80.0, 80.0));
    }
    // The row was read to its end above, so the first card is far to the left of the screen.
    let was = card(&p);
    let at = egui::pos2(160.0, was.center().y);
    p.drag(at, at + egui::vec2(0.0, 60.0), 8);
    let now = card(&p);
    assert!(
        (now.top() - was.top() - 60.0).abs() < 10.0,
        "{was:?} {now:?}"
    );
    let at = egui::pos2(160.0, now.center().y);
    p.drag(at, at + egui::vec2(60.0, 0.0), 8);
    let side = card(&p);
    assert!((side.top() - now.top()).abs() < 1.0, "{side:?}");
    assert!((side.left() - now.left()).abs() > 30.0, "{side:?}");
}

/// A, B before it answers, and A again from the cache: B's late answer changes nothing.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_late_answers_stay_out() {
    let feeds = Feeds::start();
    let t0 = afternoon();
    let a = Nws {
        at: A,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0,
    };
    let b = Nws {
        at: B,
        grid: "ICT",
        zone: "America/Denver",
        temp: 20,
        t0,
    };
    a.put(&feeds);
    b.put(&feeds);
    let held = [
        "/gridpoints/ICT/hourly",
        "/gridpoints/ICT/forecast",
        "/stations/KICT",
    ];
    for h in held {
        let body = match h {
            "/gridpoints/ICT/hourly" => b.hourly(),
            "/gridpoints/ICT/forecast" => b.daily(),
            _ => b.observed(t0),
        };
        feeds.rule(h, 200, body, Duration::ZERO, true);
    }
    let mut p = Phone::new(390.0, 844.0);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    open(&mut p, A);
    p.until("A", whole);
    // B is asked for, and is slow.
    feeds.take();
    let map = p.rig.app.dock.sheet;
    open(&mut p, B);
    p.until("B's requests", |_| {
        feeds
            .0
            .lock()
            .unwrap()
            .log
            .iter()
            .filter(|l| l.contains("ICT"))
            .count()
            >= 3
    });
    assert!(
        p.says("35.900, -97.900") && !p.says("NWS OUN"),
        "{:#?}",
        p.texts
    );
    assert!(p.says("Fetching forecast"));
    // Back on A, which is cached: at once, and without a request.
    feeds.take();
    open(&mut p, A);
    assert!(
        p.says("NWS OUN") && p.says("35.300, -97.300"),
        "{:#?}",
        p.texts
    );
    let before = p.texts.clone();
    for h in held {
        feeds.release(h);
    }
    for _ in 0..60 {
        p.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!p.says("ICT") && p.says("NWS OUN"), "{:#?}", p.texts);
    let steady = |t: &Vec<String>| {
        t.iter()
            .filter(|t| t.contains("°F"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(steady(&p.texts), steady(&before));
    assert_eq!(point(&feeds.take()), Vec::<String>::new());
    // B itself, now that it answers.
    open(&mut p, B);
    p.until("B", whole);
    assert!(p.says("NWS ICT") && p.says("MST"), "{:#?}", p.texts);
    assert_eq!(p.rig.app.dock.sheet, map);
}

/// The daily forecast shows while the hourly grid is still on its way; a refresh leaves up what
/// is there, and a failed one says so; with nothing at all there is a reason and a way to ask
/// again; and the other provider is named as such.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_survives_its_providers() {
    let feeds = Feeds::start();
    let t0 = afternoon();
    let a = Nws {
        at: A,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0,
    };
    a.put(&feeds);
    feeds.rule(
        "/gridpoints/OUN/hourly",
        200,
        a.hourly(),
        Duration::ZERO,
        true,
    );
    let mut p = Phone::new(390.0, 844.0);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    open(&mut p, A);
    p.until("the daily part", |p| p.hears("This Afternoon"));
    assert!(p.says("Hourly forecast still loading"), "{:#?}", p.texts);
    p.shot("slow-hourly");
    feeds.release("/gridpoints/OUN/hourly");
    p.until("the whole", whole);
    assert!(p.says("precipitation chance") && !p.says("still loading"));

    // Everything down: the forecast stays, and says how old it is.
    for host in ["api.weather.gov", "open-meteo"] {
        feeds.on(host, 503, "");
    }
    clock("2035-12-12T20:50:00Z");
    p.tap("Refresh forecast");
    p.until("the failed refresh", |p| p.says("Could not update"));
    assert!(p.says("National Weather Service: HTTP 503. Open-Meteo: HTTP 503."));
    assert!(
        p.says("This one came in 40 min ago") && p.hears("This Afternoon"),
        "{:#?}",
        p.texts
    );
    p.shot("refresh-failed");
    // Only the hourly grid is out: the new daily forecast, and the hours from before.
    a.put(&feeds);
    feeds.on("/gridpoints/OUN/hourly", 500, "");
    p.tap("Refresh forecast");
    p.until("half a refresh", |p| {
        p.says("hourly forecast did not come this time")
    });
    assert!(p.says("precipitation chance") && p.says("Hourly forecast issued"));

    // A new place while all is down: a reason in words, no address, and Retry.
    for host in ["api.weather.gov", "open-meteo"] {
        feeds.on(host, 503, "");
    }
    open(&mut p, B);
    p.until("the failure", |p| p.says("No forecast."));
    assert!(
        !has(&p.texts, "http") && p.says("No station report near here"),
        "{:#?}",
        p.texts
    );
    p.shot("outage");
    Nws {
        at: B,
        grid: "ICT",
        zone: "America/Chicago",
        temp: 40,
        t0,
    }
    .put(&feeds);
    p.activate("Retry");
    p.until("B", whole);
    assert!(p.says("NWS ICT"));

    // The NWS alone is down: the other provider's forecast, under its own name.
    let far = (-100.0, 40.0);
    feeds.on("/points/40", 500, "");
    feeds.on("open-meteo", 200, open_meteo(t0, "America/Chicago", -21600));
    open(&mut p, far);
    p.until("the other provider", |p| p.says("· Open-Meteo"));
    assert!(p.says("National Weather Service unavailable (HTTP 500); this is Open-Meteo's"));
    // Outside the NWS's area there is nothing to excuse.
    feeds.on("/points/41", 404, "");
    open(&mut p, (-100.0, 41.0));
    p.until("abroad", |p| p.says("· Open-Meteo"));
    assert!(!p.says("unavailable ("), "{:#?}", p.texts);
}

fn open_meteo(t0: DateTime<Utc>, zone: &str, offset: i64) -> String {
    let hours: Vec<i64> = (0..72).map(|h| t0.timestamp() + h * 3600).collect();
    let midnight = (t0.timestamp() + offset).div_euclid(86_400) * 86_400 - offset;
    let days: Vec<i64> = (0..7).map(|d| midnight + d * 86_400).collect();
    let all = |v: f64, n: usize| vec![v; n];
    serde_json::json!({
        "timezone": zone, "utc_offset_seconds": offset,
        "hourly": {"time": hours, "temperature_2m": all(61.0, 72),
            "precipitation_probability": all(40.0, 72), "weather_code": all(61.0, 72),
            "wind_speed_10m": all(12.0, 72), "wind_direction_10m": all(90.0, 72)},
        "daily": {"time": days, "temperature_2m_max": all(66.0, 7),
            "precipitation_probability_max": all(50.0, 7), "weather_code": all(61.0, 7),
            "wind_speed_10m_max": all(15.0, 7), "wind_direction_10m_dominant": all(90.0, 7)},
    })
    .to_string()
}

/// A report hours old is not the present weather; midnight and both clock changes read right; a
/// place whose zone the app does not carry is told in UTC, and says so.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_tells_the_time() {
    let feeds = Feeds::start();
    let now = clock("2035-12-12T20:10:00Z");
    let hour = chrono::Duration::hours(1);
    let a = Nws {
        at: A,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0: now - chrono::Duration::minutes(10) - hour * 5,
    };
    a.put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    open(&mut p, A);
    p.until("the forecast", whole);
    assert!(
        p.says("Out of date: KOUN last reported 5 h ago"),
        "{:#?}",
        p.texts
    );
    p.shot("old-report");
    // Just before midnight, and just after: the hours and the days that are over go.
    clock("2035-12-13T05:59:00Z");
    p.rest(2);
    assert!(p.says("11:00 PM CST"), "{:#?}", p.texts);
    assert!(
        p.hears("Tonight") && !p.hears("This Afternoon"),
        "{:#?}",
        p.texts
    );
    clock("2035-12-13T06:00:00Z");
    p.rest(2);
    let first = p
        .texts
        .iter()
        .find(|t| t.contains("% precip\n"))
        .unwrap()
        .clone();
    assert!(
        first.contains("Thursday, Dec 13") && first.contains("12:00 AM CST"),
        "{first}"
    );
    p.shot("midnight");

    // The nights the clocks change, from the evening before: (now, hours in order).
    for (i, (when, want)) in [
        (
            "2035-03-11T06:30:00Z",
            ["12:00 AM CST", "1:00 AM CST", "3:00 AM CDT"],
        ),
        (
            "2035-11-04T05:30:00Z",
            ["12:00 AM CDT", "1:00 AM CDT", "1:00 AM CST"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let now = clock(when);
        let at = (-96.0 + i as f64, 36.0);
        let grid = ["TSA", "SHV"][i];
        let t0 = now - chrono::Duration::minutes(30);
        Nws {
            at,
            grid,
            zone: "America/Chicago",
            temp: 50,
            t0,
        }
        .put(&feeds);
        open(&mut p, at);
        p.until("the forecast", whole);
        let cards: Vec<&String> = p
            .texts
            .iter()
            .filter(|t| t.contains("% precip\n"))
            .collect();
        for (card, want) in cards.iter().zip(want) {
            assert!(card.contains(want), "{when}: {want} in {cards:#?}");
        }
        assert!(!p.says("Incomplete hourly coverage"));
        p.shot(["spring-forward", "fall-back"][i]);
    }

    // Tokyo in the morning of the 13th, still the 12th in UTC.
    let now = clock("2035-12-12T21:10:00Z");
    let tokyo = (139.7, 35.7);
    feeds.on("/points/35.7", 404, "");
    let t0 = now - chrono::Duration::minutes(10);
    feeds.on("open-meteo", 200, open_meteo(t0, "Asia/Tokyo", 32400));
    open(&mut p, tokyo);
    p.until("Tokyo", |p| p.says("Open-Meteo"));
    assert!(
        p.says("UTC (this place's local time is not in this app)"),
        "{:#?}",
        p.texts
    );
    assert!(p.hears("Thursday"), "its days are its own: {:#?}", p.texts);
    // Its sun today: up at 06:41 and down at 16:28 there.
    assert!(p.says("Sunrise 21:41Z · Sunset 07:28Z"), "{:#?}", p.texts);
    // Asked for UTC, nothing is missing.
    p.rig.app.settings.time_display = crate::settings::TimeDisplay::Utc;
    p.rest(2);
    assert!(!p.says("is not in this app"));
}

/// Without sight or touch: every control has a name and works by its node, the charts say what
/// they show, an hour is one thing to hear; Back closes the page and stops all it had out.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_by_ear_and_back() {
    let feeds = Feeds::start();
    let a = Nws {
        at: A,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0: afternoon(),
    };
    a.put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    center(&mut p, A);
    p.activate(OPEN);
    p.until("the forecast", whole);
    let page = p
        .items
        .iter()
        .position(|i| i.role == Role::Window && i.name == "Forecast");
    let heard = |p: &Phone| p.items[page.unwrap()..].to_vec();
    let mut all = Vec::new();
    for _ in 0..6 {
        for i in heard(&p) {
            if p.screen().intersects(i.rect) && i.clickable() && i.role == Role::Button {
                assert!(!i.name.is_empty(), "a control without a name: {i:?}");
                assert!(i.rect.height() >= 43.9, "too small for a finger: {i:?}");
            }
            all.push(i.name);
        }
        let at = middle(&p);
        p.scroll(at, -260.0);
    }
    for want in [
        "Temperature chart: high 79°F at 6:00 PM CST, low 61°F",
        "Wind over these hours: strongest 19 mph at",
    ] {
        assert!(has(&all, want), "{want:?} in {all:#?}");
    }
    let hour = all.iter().find(|n| n.contains("2:00 PM CST\n")).unwrap();
    assert!(
        hour.contains("precip") && hour.contains("Wind SSW"),
        "{hour}"
    );

    // The models, through the node of the button; then Back while they are being read.
    for m in MODELS {
        feeds.rule(m, 503, "", Duration::from_millis(40), false);
    }
    feeds.take();
    let load = named(&p, "Show next 6 hours");
    p.activate(&load);
    p.until("model requests", |_| {
        models(&feeds.0.lock().unwrap().log) >= 4
    });
    p.back();
    assert!(!p.rig.app.forecast_open);
    p.rest(2);
    let before = models(&feeds.take());
    for _ in 0..80 {
        p.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    let after = models(&feeds.take());
    println!("model requests: {before} before Back, {after} after");
    assert_eq!(after, 0);
    // Opened again it is the ordinary page, from the cache: nothing is asked for.
    p.activate(OPEN);
    p.until("the forecast again", whole);
    assert_eq!(point(&feeds.take()), Vec::<String>::new());
    assert!(!p.rig.app.point_models.reading());
    assert_eq!(models(&feeds.take()), 0);
    // A model that fails says why, and is asked again on request.
    p.activate(&load);
    let at = middle(&p);
    for _ in 0..8 {
        p.scroll(at, -300.0);
    }
    p.until("the failures", |p| p.says("failed: "));
    assert!(!p.says("Waiting for the first values"), "{:#?}", p.texts);
    p.shot("models-failed");
    let was = models(&feeds.take());
    let page = p
        .items
        .iter()
        .find(|i| i.role == Role::Window && i.name == "Forecast")
        .unwrap();
    let (page, retry) = (page.rect, p.find("Retry HRRR").map(|i| i.rect));
    println!("models failed after {was} requests; page {page:?}, retry {retry:?}");
    p.activate("Retry HRRR");
    p.until("asked again", |_| models(&feeds.0.lock().unwrap().log) > 0);
}

/// What each step asks of the network, with the real files behind it. The point forecast itself
/// is the fixture; the model files are relayed, counted and drawn.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + network: HOOKECHO_UPSTREAM is the proxy to the real hosts"]
fn gpu_forecast_requests_with_real_models() {
    let feeds = Feeds::start();
    let now = Utc::now();
    let t0 = Utc.timestamp_opt(now.timestamp() / 3600 * 3600, 0).unwrap();
    let a = Nws {
        at: A,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0,
    };
    a.put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    feeds.take();
    open(&mut p, A);
    p.until("the forecast", whole);
    p.rest(60);
    let log = feeds.take();
    println!(
        "ordinary open: {} requests, {} to models",
        point(&log).len(),
        models(&log)
    );
    assert_eq!(models(&log), 0);
    feeds.relay(std::env::var("HOOKECHO_UPSTREAM").unwrap());
    let measure = |p: &mut Phone, what: &str, done: &dyn Fn(&Phone) -> bool| {
        let t = wxdata::clock::Instant::now();
        while !done(p) && t.elapsed().as_secs() < 100 {
            p.frame(Vec::new());
            std::thread::sleep(Duration::from_millis(20));
        }
        let log = feeds.take();
        let mut hosts = std::collections::BTreeMap::<String, usize>::new();
        for l in log.iter().filter(|l| models(std::slice::from_ref(l)) > 0) {
            *hosts
                .entry(l.split('/').next().unwrap().into())
                .or_default() += 1;
        }
        println!(
            "{what}: {} requests, {:.1} MB, finished {}: {hosts:?}",
            models(&log),
            feeds.bytes() as f64 / 1e6,
            done(p)
        );
    };
    p.activate("Load GEFS ensemble guidance");
    measure(&mut p, "ensemble guidance", &|p| {
        p.rig.app.plume_rx.is_none()
    });
    for (what, name) in [
        ("quick view", "Show next 6 hours"),
        ("extended to a day", "24 hours \u{b7}"),
        ("extended to two days", "48 hours \u{b7}"),
        ("full range", "Full range \u{b7}"),
    ] {
        let name = named(&p, name);
        println!("{name}");
        p.activate(&name);
        measure(&mut p, what, &|p| p.rig.app.point_models.settled());
        println!("  counted by the app: {:?}", p.rig.app.point_models.spent());
        for t in p
            .texts
            .iter()
            .filter(|t| t.contains("ago") || t.contains("missing"))
        {
            println!("  {t}");
        }
    }
    let at = middle(&p);
    for _ in 0..12 {
        p.scroll(at, -300.0);
        if p.says("Ensemble plume (GEFS)") {
            break;
        }
    }
    p.shot("models-real");
    println!("cut: {:?}", p.cut);
}

/// Scroll the page until `what` is about the middle of it.
fn bring(p: &mut Phone, what: &str) {
    for _ in 0..40 {
        let found = p.items.iter().find(|i| i.name.starts_with(what));
        let (at, mid) = (found.map(|i| i.rect.center().y), middle(p));
        match at {
            Some(y) if (y - mid.y).abs() > 90.0 => {
                let was = p.names();
                p.scroll(mid, (mid.y - y).clamp(-250.0, 250.0));
                if p.names() == was {
                    return;
                }
            }
            Some(_) => return,
            None => p.scroll(mid, -250.0),
        }
    }
}

/// A model file made here: `lead` of the run at `run`, 60 °F warming a degree an hour.
fn put_model(f: &Feeds, name: &str, run: DateTime<Utc>, lead: u32) {
    let body = super::runs::grib(run, lead * 60, |_, _| 288.0 + f64::from(lead) * 0.5);
    let d = run.format("%Y%m%d%H");
    f.on(name, 200, body.clone());
    f.on(
        &format!("{name}.idx"),
        200,
        format!(
            "1:0:d={d}:TMP:2 m above ground:{lead} hour fcst:\n\
             2:{}:d={d}:GUST:surface:{lead} hour fcst:\n",
            body.len()
        ),
    );
}

/// The comparison from end to end on files made here: nothing until asked for, a quick view, more
/// of the same run without reading any of it twice, one model asked again, stopping, another
/// place, Back, and what is left of it without a signal.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_compares_models_on_request() {
    let feeds = Feeds::start();
    // The model readers go by the real clock.
    let now = Utc::now();
    let run = Utc
        .timestamp_opt(now.timestamp().div_euclid(3600) * 3600 - 3600, 0)
        .unwrap();
    let (day, z) = (run.format("%Y%m%d"), run.format("%H"));
    let rap = |l: u32| format!("rap.{day}/rap.t{z}z.awp130pgrbf{l:02}.grib2");
    for lead in 0..=28 {
        put_model(
            &feeds,
            &format!("hrrr.{day}/conus/hrrr.t{z}z.wrfsfcf{lead:02}.grib2"),
            run,
            lead,
        );
        if lead != 4 {
            put_model(&feeds, &rap(lead), run, lead);
        }
    }
    listed(&feeds, "hrrr", run, 0..=28);
    listed(&feeds, "rap", run, (0..=28).filter(|l| *l != 4));
    let t0 = Utc
        .timestamp_opt(now.timestamp().div_euclid(3600) * 3600, 0)
        .unwrap();
    let place = |at, grid| Nws {
        at,
        grid,
        zone: "America/Chicago",
        temp: 70,
        t0,
    };
    place(A, "OUN").put(&feeds);
    place(B, "ICT").put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    p.rig
        .app
        .point_models
        .restore(&["hrrr".into(), "rap".into(), "gfs".into()], "t2m");
    p.rig.app.point_models.set_low(false);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    open(&mut p, A);
    p.until("the forecast", whole);
    p.rest(30);
    assert_eq!(models(&feeds.take()), 0, "nothing until asked for");
    bring(&mut p, "Show next 6 hours");
    p.shot("compare-ask");
    assert!(
        p.hears("No model is downloaded until you ask."),
        "{:#?}",
        p.names()
    );

    // The quick view.
    let quick = named(&p, "Show next 6 hours");
    p.activate(&quick);
    p.until("the quick view", |p| p.rig.app.point_models.settled());
    p.rest(5);
    bring(&mut p, "RAP");
    let log = feeds.take();
    let six = p.rig.app.point_models.spent();
    println!("quick view: {six:?}, {} requests seen", models(&log));
    assert_eq!(six.0, models(&log) as u64, "every request is counted");
    assert!(
        p.hears("1 hour missing") && p.hears("failed: "),
        "{:#?}",
        p.texts
    );
    // The two hours from the run to now and the six ahead: no file beyond them but the inventory.
    let beyond = |log: &[String], lead: u32| {
        log.iter()
            .filter(|l| l.contains(&format!("f{lead:02}.grib2")) && !l.ends_with(".idx"))
            .count()
    };
    assert!((9..=18).all(|l| beyond(&log, l) == 0), "{log:?}");
    p.shot("compare-quick");
    let clock = |p: &Phone| p.items.iter().filter(|t| t.name.contains(" run, ")).count();
    assert!(clock(&p) >= 2, "each run says when it is from");
    // The cursor by a button, and what the hour says.
    let first = p.names();
    p.activate("Later hour");
    assert_ne!(first, p.names());
    p.activate("Now");

    // A day: the same run, and only the hours not held.
    let more = named(&p, "24 hours \u{b7}");
    println!("{more}");
    assert!(more.contains("GFS") || more.contains("MB"), "{more}");
    p.activate(&more);
    p.until("a day", |p| p.rig.app.point_models.settled());
    let log = feeds.take();
    println!(
        "extension: {:?}, {} requests",
        p.rig.app.point_models.spent(),
        models(&log)
    );
    for l in [2, 3, 5, 6] {
        assert_eq!(beyond(&log, l), 0, "F+{l} was held: {log:?}");
    }
    assert!((9..=18).all(|l| beyond(&log, l) == 2), "{log:?}");
    assert!(
        p.hears("ends "),
        "the run is over before the day is: {:#?}",
        p.texts
    );

    // One model again, once its missing file is there.
    put_model(&feeds, &rap(4), run, 4);
    listed(&feeds, "rap", run, 0..=28);
    p.activate("Retry RAP");
    p.until("the gap", |p| p.rig.app.point_models.settled());
    p.rest(5);
    let log = feeds.take();
    println!("retry: {} requests", models(&log));
    assert!(
        models(&log) == 3 && log.iter().all(|l| !l.contains("hrrr")),
        "{log:?}"
    );
    assert!(!p.hears("hour missing"), "{:#?}", p.names());

    // As a table, and it stays one.
    bring(&mut p, "Table");
    p.activate("Table");
    p.rest(5);
    assert!(p.rig.app.settings.point_table);
    p.shot("compare-table");
    p.activate("Graph");

    // On a metered link another model waits for its own tap.
    p.rig.app.point_models.metered = true;
    bring(&mut p, "Models: ");
    let which = named(&p, "Models: ");
    p.activate(&which);
    p.activate("NAM 3 km nest");
    p.rest(20);
    assert_eq!(models(&feeds.take()), 0);
    bring(&mut p, "Load NAM");
    let _ = named(&p, "Load NAM 3 km nest on mobile data");
    bring(&mut p, "Models: ");
    p.activate("NAM 3 km nest");
    p.activate(&which);
    p.rig.app.point_models.metered = false;

    // Stopping: what came stays, and nothing more is asked for.
    feeds.rule("rap.", 503, "", Duration::from_millis(60), false);
    feeds.rule("hrrr.", 503, "", Duration::from_millis(60), false);
    feeds.rule("gfs", 503, "", Duration::from_millis(60), false);
    let more = named(&p, "48 hours \u{b7}");
    p.activate(&more);
    p.activate("Cancel");
    p.rest(5);
    feeds.take();
    std::thread::sleep(Duration::from_millis(400));
    p.rest(5);
    println!(
        "after Cancel: {} requests, {:?} spent",
        models(&feeds.take()),
        p.rig.app.point_models.spent()
    );
    assert!(
        !p.rig.app.point_models.reading() && p.hears("Stopped after"),
        "{:#?}",
        p.texts
    );
    assert!(p.hears(" run, "), "what was read stays: {:#?}", p.names());

    // Another place has none of it; the first one, after Back and a restart without a signal, all.
    open(&mut p, B);
    p.until("B", whole);
    assert!(!p.hears(" run, ") && models(&feeds.take()) == 0);
    p.back();
    p.rig.app.point_models.reopen_from_disk();
    open(&mut p, A);
    p.until("A", whole);
    p.rest(5);
    assert!(
        p.hears("Kept on this device, read ") && p.hears(" run, "),
        "{:#?}",
        p.texts
    );
    assert_eq!(models(&feeds.take()), 0);
    let update = named(&p, "Update next 6 hours");
    p.activate(&update);
    p.until("the failures", |p| p.rig.app.point_models.settled());
    p.rest(5);
    bring(&mut p, "Later hour");
    p.shot("compare-offline");
    // The runs were found minutes ago, so what is held of them is the whole quick view.
    assert!(p.hears(" run, "), "{:#?}", p.names());
    println!("cut: {:?}", p.cut);
}

/// The point service's real answer near Norman, made another run's, hour's and temperature's.
fn cut_out(run: DateTime<Utc>, lead: u32, kelvin: f32) -> Vec<u8> {
    use chrono::{Datelike, Timelike};
    let mut b = include_bytes!("../../../wxdata/testdata/point_cut/hr-t2m").to_vec();
    let mut q = 16;
    while q + 5 < b.len() {
        let n = u32::from_be_bytes(b[q..q + 4].try_into().unwrap()) as usize;
        match b[q + 4] {
            1 => {
                let year = (run.year() as u16).to_be_bytes();
                b[q + 12..q + 14].copy_from_slice(&year);
                b[q + 14..q + 17].copy_from_slice(&[
                    run.month() as u8,
                    run.day() as u8,
                    run.hour() as u8,
                ]);
            }
            4 => b[q + 18..q + 22].copy_from_slice(&lead.to_be_bytes()),
            5 => {
                // The packed steps are above a reference of tens of degrees Kelvin, scaled by ten
                // to the power the file says.
                let ten = i32::from(i16::from_be_bytes(b[q + 17..q + 19].try_into().unwrap()));
                let first = kelvin * 10f32.powi(ten);
                b[q + 11..q + 15].copy_from_slice(&first.to_be_bytes());
            }
            7 => return b,
            _ => {}
        }
        q += n;
    }
    panic!("no values");
}

/// A few points, or a list of what is out.
fn cheap(l: &str) -> bool {
    l.contains("filter_") || l.contains("list-type=2")
}

/// What the public bucket lists of a run: these hours, each file with its index.
fn listed(feeds: &Feeds, model: &str, run: DateTime<Utc>, hours: impl Iterator<Item = u16>) {
    let (day, z) = (run.format("%Y%m%d"), run.format("%H"));
    let stem = match model {
        "hrrr" => format!("hrrr.{day}/conus/hrrr.t{z}z.wrfsfcf"),
        "rap" => format!("rap.{day}/rap.t{z}z.awp130pgrbf"),
        _ => format!("gfs.{day}/{z}/atmos/gfs.t{z}z.pgrb2.0p25.f"),
    };
    let rows: String = hours
        .map(|h| match model {
            "gfs" => format!(
                "<Contents><Key>{stem}{h:03}</Key></Contents>\
                 <Contents><Key>{stem}{h:03}.idx</Key></Contents>"
            ),
            _ => format!("<CommonPrefixes><Prefix>{stem}{h:02}.grib2</Prefix></CommonPrefixes>"),
        })
        .collect();
    let xml =
        format!("<ListBucketResult><IsTruncated>false</IsTruncated>{rows}</ListBucketResult>");
    feeds.on(&format!("list-type=2&prefix={stem}"), 200, xml);
}

/// Low data from end to end: a few points instead of whole fields, a gap with its reason, further
/// without reading twice, the run before on request, and no whole field without being asked for by
/// name, whatever fails.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_low_data_and_history() {
    const HERE: (f64, f64) = (-97.44, 35.18);
    let feeds = Feeds::start();
    let now = Utc::now();
    let hour = now.timestamp().div_euclid(3600) * 3600;
    let at = |s: i64| Utc.timestamp_opt(s, 0).unwrap();
    // The newest hour the app may ask for first, not out yet; the one before it is.
    let first = at((now.timestamp() - 3600).div_euclid(3600) * 3600);
    let run = first - chrono::Duration::hours(1);
    let file = |m: &str, run: DateTime<Utc>, lead: u32| {
        let (day, z) = (run.format("%Y%m%d"), run.format("%H"));
        match m {
            "hrrr" => format!("hrrr.{day}%2Fconus&file=hrrr.t{z}z.wrfsfcf{lead:02}.grib2"),
            _ => format!("rap.{day}&file=rap.t{z}z.awp130pgrbf{lead:02}.grib2"),
        }
    };
    feeds.on("filter_", 500, "no such file");
    feeds.on("list-type=2", 200, "<ListBucketResult></ListBucketResult>");
    for m in ["hrrr", "rap"] {
        for back in 0..2 {
            let run = run - chrono::Duration::hours(back);
            listed(
                &feeds,
                m,
                run,
                (0..=20).filter(|l| m != "rap" || *l != 5 + back as u16),
            );
        }
    }
    for (run, warm) in [(run, 280.0), (run - chrono::Duration::hours(1), 283.0)] {
        for m in ["hrrr", "rap"] {
            for lead in 0..=20 {
                // The same hour, in both runs.
                let gap = m == "rap" && lead == if warm == 280.0 { 5 } else { 6 };
                if !gap {
                    feeds.on(&file(m, run, lead), 200, cut_out(run, lead, warm));
                }
            }
        }
    }
    let place = Nws {
        at: HERE,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 70,
        t0: at(hour),
    };
    place.put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    let ids = ["hrrr".into(), "rap".into(), "ecmwf".into()];
    p.rig.app.point_models.restore(&ids, "t2m");
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    p.draws = true;
    open(&mut p, HERE);
    p.until("the forecast", whole);
    p.rest(30);
    assert_eq!(models(&feeds.take()), 0, "nothing until asked for");
    bring(&mut p, "Show next 6 hours");
    assert!(p.hears("Low data") && p.hears(" kB"), "{:#?}", p.texts);
    assert!(p.hears("only comes as whole fields"), "{:#?}", p.texts);
    p.shot("low-1-ask");

    let settled = |p: &Phone| p.rig.app.point_models.settled();
    let only_cuts = |log: &[String]| {
        let whole: Vec<_> = log
            .iter()
            .filter(|l| models(&[l.to_string()]) > 0 && !cheap(l))
            .collect();
        assert!(whole.is_empty(), "{whole:#?}");
    };
    let quick = named(&p, "Show next 6 hours");
    p.activate(&quick);
    p.until_long("the quick view", 25, settled);
    p.rest(5);
    let log = feeds.take();
    let (requests, bytes) = p.rig.app.point_models.spent();
    println!("low data, 6 h: {requests} requests, {bytes} bytes");
    only_cuts(&log);
    assert!(
        bytes < 14_000 && requests as usize == models(&log),
        "{log:#?}"
    );
    assert!(
        p.hears("1 hour missing: F+5h is not published"),
        "{:#?}",
        p.texts
    );
    bring(&mut p, "Later hour");
    p.shot("low-2-quick");
    let more = named(&p, "24 hours \u{b7}");
    p.activate(&more);
    p.until_long("a day", 40, settled);
    let log = feeds.take();
    only_cuts(&log);
    let hrrr = |l: u32| {
        log.iter()
            .filter(|x| x.contains(&file("hrrr", run, l)))
            .count()
    };
    assert_eq!((hrrr(3), hrrr(6), hrrr(15)), (0, 0, 1), "{log:#?}");

    // What the run before said, once asked for.
    bring(&mut p, "How the forecast changed");
    p.activate("How the forecast changed");
    p.rest(5);
    let title = format!(
        "Read 7 hours of the {} run",
        (run - chrono::Duration::hours(1)).format("%HZ")
    );
    bring(&mut p, &title);
    let ask = named(&p, &title);
    assert!(feeds.take().iter().all(|l| !l.contains("filter_")));
    p.activate(&ask);
    p.until_long("the run before", 25, |p| p.hears(", was "));
    p.until_long("all of it", 25, settled);
    p.rest(5);
    let log = feeds.take();
    only_cuts(&log);
    let cuts = log.iter().filter(|l| l.contains("filter_")).count();
    assert_eq!(cuts, 7, "{log:#?}");
    assert!(p.hears("down 5"), "3 K colder is 5 °F: {:#?}", p.texts);
    bring(&mut p, "Remove this history");
    p.shot("low-3-history");

    // Everything held comes back without a signal, with its age.
    p.back();
    p.rig.app.point_models.reopen_from_disk();
    feeds.on("", 503, "");
    place.put(&feeds);
    open(&mut p, HERE);
    p.until("the place again", whole);
    bring(&mut p, "How the forecast changed");
    p.rest(5);
    if !p.hears(", was ") {
        p.activate("How the forecast changed");
        p.rest(5);
    }
    assert!(
        p.hears(", was ") && p.hears("Kept on this device"),
        "{:#?}",
        p.texts
    );

    // A metered link and a service that is down: a reason, and no national grid by itself.
    p.rig.app.point_models.metered = true;
    p.rig.app.point_models.product =
        crate::app::point_models::Product::Quick(crate::app::point_models::Quick::Dewpoint2m);
    p.rest(5);
    feeds.take();
    bring(&mut p, "Show next 6 hours");
    let quick = named(&p, "Show next 6 hours");
    p.activate(&quick);
    p.until_long("the failures", 25, settled);
    p.rest(20);
    let log = feeds.take();
    only_cuts(&log);
    assert!(p.hears("HTTP 503"), "{:#?}", p.texts);
    let whole_hrrr = named(&p, "Read whole HRRR fields");
    assert!(whole_hrrr.contains(" MB"), "{whole_hrrr}");
    bring(&mut p, "Read whole HRRR");
    p.shot("low-4-down");
    p.activate(&whole_hrrr);
    p.until_long("the whole field", 25, settled);
    let log = feeds.take();
    assert!(log.iter().any(|l| l.contains("noaa-hrrr")), "{log:#?}");
    assert!(log
        .iter()
        .all(|l| !l.contains("noaa-rap") && !l.contains("ecmwf")));

    // Forgotten when told to.
    p.rig.app.point_models.product = Default::default();
    p.rest(5);
    bring(&mut p, "Remove this history");
    p.activate("Remove this history");
    p.rest(2);
    let sure = named(&p, "Remove ");
    p.activate(&sure);
    p.rest(5);
    assert!(
        !p.hears(" run, ") && !p.hears("How the forecast changed"),
        "{:#?}",
        p.texts
    );
    println!("cut: {:?}", p.cut);
}

/// The run picker and the check against a station, over the night the clocks go back: a run with its
/// hour 12 and not the hours wanted, a run picked by hand, the same hours from the run before, a
/// place kept without a marker, and yesterday's forecast beside what an airport reported.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_forecast_runs_and_a_station() {
    const HERE: (f64, f64) = (-97.44, 35.18);
    let feeds = Feeds::start();
    let now = clock("2026-11-01T04:40:00Z");
    let run = |h: i64| {
        Utc.timestamp_opt(now.timestamp() - 2400 - h * 3600, 0)
            .unwrap()
    };
    let cut = |run: DateTime<Utc>, lead: u16| {
        let (day, z) = (run.format("%Y%m%d"), run.format("%H"));
        format!("hrrr.{day}%2Fconus&file=hrrr.t{z}z.wrfsfcf{lead:02}.grib2")
    };
    feeds.on("filter_", 500, "no such file");
    feeds.on("list-type=2", 200, "<ListBucketResult></ListBucketResult>");
    // 03Z has hour 12 already and the first two hours; 02Z and 01Z are all there.
    let half = |l: u16| l < 2 || l == 12;
    listed(&feeds, "hrrr", run(1), (0..=12).filter(|l| half(*l)));
    for back in 1..4 {
        for lead in (0..=18).filter(|l| back > 1 || half(*l)) {
            let warm = 280.0 + back as f32;
            let body = cut_out(run(back), lead.into(), warm);
            feeds.on(&cut(run(back), lead), 200, body);
        }
        if back > 1 {
            listed(&feeds, "hrrr", run(back), 0..=18);
        }
    }
    let place = Nws {
        at: HERE,
        grid: "OUN",
        zone: "America/Chicago",
        temp: 60,
        t0: run(0),
    };
    place.put(&feeds);
    let mut p = Phone::new(390.0, 844.0);
    p.rig.app.point_models.restore(&["hrrr".into()], "t2m");
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    p.draws = true;
    let settled = |p: &Phone| p.rig.app.point_models.settled();
    open(&mut p, HERE);
    p.until("the forecast", whole);
    feeds.take();
    bring(&mut p, "Show next 6 hours");
    let quick = named(&p, "Show next 6 hours");
    p.activate(&quick);
    p.until_long("the quick view", 25, settled);
    p.rest(5);
    let log = feeds.take();
    assert!(
        p.hears("Sun 02Z run"),
        "the newest with the hours: {:#?}",
        p.texts
    );
    assert!(
        log.iter()
            .all(|l| !l.contains("filter_") || !l.contains("t03z")),
        "{log:#?}"
    );
    let (requests, bytes) = p.rig.app.point_models.spent();
    println!("latest usable: {requests} requests, {bytes} bytes");

    // What is out, run by run.
    bring(&mut p, "Model runs: latest");
    p.activate("Model runs: latest");
    p.rest(5);
    bring(&mut p, "04Z Sun 1 Nov");
    p.until("the listings", |p| p.hears("not out yet"));
    p.rest(30);
    assert!(
        p.hears("out so far to F+12h; F+2h to F+11h missing"),
        "{:#?}",
        p.texts
    );
    bring(&mut p, "02Z Sun 1 Nov");
    p.shot("runs-1-latest");
    feeds.take();
    let partial = named(&p, "03Z Sun 1 Nov");
    p.activate(&partial);
    p.until_long("the partial run", 25, settled);
    p.rest(5);
    assert!(p.hears("Model runs: HRRR 03Z"), "{:#?}", p.texts);
    assert!(p.hears("F+2h to F+7h are not published"), "{:#?}", p.texts);
    let log = feeds.take();
    assert!(
        log.iter()
            .all(|l| !l.contains("filter_") || l.contains("t03z")),
        "{log:#?}"
    );
    assert!(
        p.hears("(04Z) to ") && p.hears("CDT") && p.hears("CST"),
        "{:#?}",
        p.texts
    );
    p.shot("runs-2-picked");
    let before = named(&p, "Same hours from 02Z");
    p.activate(&before);
    p.until_long("the run before", 25, settled);
    p.rest(5);
    assert!(p.hears("7 of 7 hours read"), "{:#?}", p.texts);
    let latest = named(&p, "Latest with the hours shown");
    p.activate(&latest);
    p.until_long("the latest again", 25, settled);

    // Kept, and no marker for it.
    let markers = p.rig.app.settings.markers.len();
    bring(&mut p, "How the forecast changed");
    p.activate("How the forecast changed");
    p.rest(5);
    bring(&mut p, "Keep this place's forecasts longer");
    p.activate("Keep this place's forecasts longer");
    p.rest(5);
    assert_eq!(p.rig.app.settings.markers.len(), markers);
    assert_eq!(p.rig.app.settings.forecast_places.len(), 1);
    assert!(p.find("Stop keeping this place").is_some());

    // Five hours on, without a signal but for the stations.
    p.activate("How the forecast changed");
    clock("2026-11-01T09:40:00Z");
    p.back();
    p.rig.app.point_models.reopen_from_disk();
    feeds.on("", 503, "");
    place.put(&feeds);
    let report = |id: &str, lat: f64, h: i64, temp: Option<f64>| {
        let t = run(0).timestamp() + h * 3600 - 420;
        serde_json::json!({"icaoId": id, "name": id, "lat": lat, "lon": -97.47,
            "obsTime": t, "temp": temp, "wspd": 8})
    };
    let rows: Vec<_> = (0..=5)
        .map(|h| report("KOUN", 35.24, h, (h != 3).then_some(6.85)))
        .chain((0..=5).map(|h| report("KTIK", 35.41, h, Some(5.0))))
        .collect();
    feeds.on(
        "api/data/metar",
        200,
        serde_json::Value::from(rows).to_string(),
    );
    open(&mut p, HERE);
    p.until("the place again", whole);
    p.rest(5);
    bring(&mut p, "Forecasts against a station");
    p.activate("Forecasts against a station");
    p.rest(5);
    let get = named(&p, "Get station reports");
    bring(&mut p, "Get station reports");
    p.activate(&get);
    p.until("the reports", |p| p.hears("from this place"));
    p.rest(5);
    println!("{:#?}", p.texts);
    assert!(
        p.hears("KOUN") && p.hears("7 min before the hour"),
        "{:#?}",
        p.texts
    );
    assert!(p.hears("no report within 15 minutes"), "{:#?}", p.texts);
    assert!(p.hears(" too high") && p.hears("few"), "{:#?}", p.texts);
    bring(&mut p, "Latest hours, HRRR");
    p.activate("Latest hours, HRRR");
    p.rest(5);
    p.shot("runs-3-station");
    println!("cut: {:?}", p.cut);
}
