//! Point forecast window: tap the map, get the plain forecast for that spot.
//!
//! The hourly strip is hand-painted rather than pulled in as a plotting dependency — it's one
//! polyline and a row of bars, and the app already draws its own hodographs and cross-sections.

use crate::settings::TempUnit;
use chrono::{DateTime, Utc};
use egui::{Align2, Color32, FontId, RichText, Sense, Stroke, Vec2};
use wxdata::forecast::PointForecast;

/// What the app is currently holding for the tapped point.
pub enum State {
    Loading,
    Ready(Box<PointForecast>),
    Failed(String),
}

/// How far the ensemble plume reaches.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Period {
    Day1,
    Day3,
    Day5,
}

impl Period {
    fn label(self) -> &'static str {
        match self {
            Period::Day1 => "24h",
            Period::Day3 => "3 day",
            Period::Day5 => "5 day",
        }
    }
}

/// One point's worth of one model's one field, across a period — `None` per hour where
/// that particular request failed (not yet posted, past the model's own range), so a gap breaks
/// the line rather than the whole series erroring over one missing hour.
pub enum SeriesState {
    Idle,
    Loading,
    Ready(Vec<(DateTime<Utc>, Option<f32>)>),
    Failed(String),
}

/// The ensemble-plume picker: which field, how far out. The plume is GEFS's mean and spread at the
/// tapped point (ROADMAP_NEW F7's "point plume"): where the models above each give one answer,
/// this shows how much the 31 members disagree about it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlumeUi {
    pub field: wxdata::ensemble::EnsembleField,
    pub period: Period,
}

impl Default for PlumeUi {
    fn default() -> Self {
        Self {
            field: wxdata::ensemble::EnsembleField::Temp2m,
            period: Period::Day3,
        }
    }
}

impl Period {
    /// Plume leads: six-hourly, since each lead is two reads and a plume is about the envelope,
    /// not the diurnal wiggle.
    pub fn plume_hours(self) -> Vec<u16> {
        let max = match self {
            Period::Day1 => 24,
            Period::Day3 => 72,
            Period::Day5 => 120,
        };
        (0..=max).step_by(6).collect()
    }
}

/// The plume for the tapped point. Gaps (`None`) break the band rather than the whole plume.
pub enum PlumeState {
    Idle,
    Loading,
    Ready(Vec<wxdata::ensemble::PlumePoint>),
    Failed(String),
}

/// What [`show`] found this frame: whether the window is still open, and whether the plume's
/// picker changed — the caller owns fetching (this module has no network access of its own), so
/// it needs to know when to kick one off.
pub struct ForecastResult {
    pub open: bool,
    /// The page was drawn: it is open, and no other page or window is in front of it.
    pub shown: bool,
    pub plume_changed: bool,
    pub refresh: bool,
}

/// The nearest station's report, as far as it is known.
pub enum Report<'a> {
    Waiting,
    /// No station answered.
    None,
    At(&'a str, &'a wxdata::obs::Observation),
}

/// What the window is about, beside the forecast itself.
pub struct Point<'a> {
    /// Longitude, latitude.
    pub at: (f64, f64),
    pub now: DateTime<Utc>,
    pub tz: Option<wxdata::tz::Tz>,
    /// Local time was asked for, but this build does not carry the place's zone.
    pub zone_missing: bool,
    pub unit: TempUnit,
    /// Per-minute radar advection over the point (dBZ per minute from now); `None` in archive or
    /// without a volume, which hides that section.
    pub minute: Option<&'a [Option<f32>]>,
    pub report: Report<'a>,
    /// A request for the forecast is out: what is shown may be a part of it, or the one before.
    pub busy: bool,
    /// When what is shown came in, and why the last try to renew it did not.
    pub checked: Option<DateTime<Utc>>,
    pub error: Option<&'a str>,
}

/// A report older than this says how old it is before anything else, and is not told as the
/// present weather. `wxdata::obs` walks past a station that has been quiet this long.
const REPORT_FRESH: chrono::Duration = chrono::Duration::hours(2);

fn age(d: chrono::Duration) -> String {
    match d.num_minutes() {
        m if m < 60 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h", m / 60),
        m => format!("{} days", m / (24 * 60)),
    }
}

/// The report as one or two lines: the values, and when they were measured.
fn report_lines(
    station: &str,
    o: &wxdata::obs::Observation,
    p: &Point,
) -> (Option<String>, String, String) {
    let values = conditions_line(o, station, p.unit);
    let Some(t) = o.time else {
        return (Some("Report without a time".into()), values, String::new());
    };
    let old = p.now - t;
    let warn = if old > REPORT_FRESH {
        Some(format!(
            "Out of date: {station} last reported {} ago",
            age(old)
        ))
    } else if old < -chrono::Duration::minutes(15) {
        Some("Report time is ahead of this device's clock".into())
    } else {
        None
    };
    let when = crate::timefmt::fmt_date_clock(t, p.tz);
    (warn, values, format!("Observed {when}"))
}

/// Show the window. `models` draws the models-at-this-point section (`app/point_models.rs`).
pub fn show(
    ctx: &egui::Context,
    state: &State,
    point: &Point,
    drawer: &mut crate::ui::drawer::Drawer,
    models: &mut dyn FnMut(&mut egui::Ui),
    plume_ui: &mut PlumeUi,
    plume_state: &PlumeState,
) -> ForecastResult {
    let mut open = true;
    let mut shown = false;
    let mut plume_changed = false;
    let mut refresh = false;
    let Point { at, now, tz, .. } = *point;
    if let Some(window) = drawer.page_sized(
        ctx,
        "Forecast",
        &mut open,
        false,
        460.0,
        egui::Window::new("Forecast").default_size([460.0, 520.0]),
    ) {
        shown = true;
        window.show(ctx, |ui| {
            // The window is a fixed default size but the content is not — the daily list, and
            // now the model-forecast section below it, both vary with what came back. An outer
            // scroll area means a tall render never clips instead of the window having to grow
            // to fit whatever the longest possible content is.
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{:.3}, {:.3}", at.1, at.0));
                    ui.weak(match tz {
                        Some(z) => z.to_string(),
                        None if point.zone_missing => {
                            "UTC (this place's local time is not in this app)".to_owned()
                        }
                        None => "UTC".to_owned(),
                    });
                    if let State::Ready(f) = state {
                        if !f.office.is_empty() {
                            ui.weak(format!("· {}", f.office));
                        }
                        refresh = refresh_button(ui, point.busy);
                    }
                });
                if let State::Ready(f) = state {
                    if let Some(why) = &f.instead_of_nws {
                        ui.colored_label(
                            WARN,
                            format!("National Weather Service unavailable ({why}); this is {}'s forecast", f.office),
                        );
                    }
                }
                if let (State::Ready(_), Some(e)) = (state, point.error) {
                    let since = point.checked.map_or_else(String::new, |t| {
                        format!(" This one came in {} ago.", age(now - t))
                    });
                    ui.colored_label(WARN, format!("Could not update. {e}{since}"));
                }
                match &point.report {
                    Report::Waiting => {
                        ui.weak("Reading the nearest station…");
                    }
                    Report::None => {
                        ui.weak("No station report near here");
                    }
                    Report::At(station, o) => {
                        let (warn, values, when) = report_lines(station, o, point);
                        if let Some(w) = &warn {
                            ui.colored_label(WARN, w);
                        }
                        if warn.is_some() {
                            ui.weak(values);
                        } else {
                            ui.label(values);
                        }
                        if !when.is_empty() {
                            ui.weak(when);
                        }
                    }
                }
                ui.weak(almanac_line(at, tz, now));
                ui.separator();
                if let Some(m) = point.minute {
                    minute_strip(ui, m);
                    ui.add_space(6.0);
                }
                match state {
                    State::Loading => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Fetching forecast…");
                        });
                    }
                    State::Failed(e) => {
                        ui.colored_label(BAD, format!("No forecast. {e}"));
                        refresh = button(ui, "Retry");
                    }
                    State::Ready(f) => body(ui, f, point),
                }
                ui.separator();
                ui.strong("Numerical model guidance");
                models(ui);
                ui.separator();
                plume_changed = if matches!(plume_state, PlumeState::Idle) {
                    button(ui, "Load GEFS ensemble guidance")
                } else {
                    plume_section(ui, plume_ui, plume_state, point.unit, tz)
                };
            });
        });
    }
    ForecastResult {
        open,
        shown,
        plume_changed,
        refresh,
    }
}

/// A finger's size on a phone.
const TOUCH: f32 = 44.0;

pub(crate) fn button(ui: &mut egui::Ui, text: &str) -> bool {
    let b = egui::Button::new(text);
    let b = if crate::platform::phone_layout() {
        b.min_size(Vec2::splat(TOUCH))
    } else {
        b
    };
    ui.add(b).clicked()
}

/// Rows of controls a finger's size high, on a phone.
pub(crate) fn touch_rows(ui: &mut egui::Ui) {
    if crate::platform::phone_layout() {
        ui.spacing_mut().interact_size.y = TOUCH;
        ui.spacing_mut().button_padding = egui::vec2(10.0, 12.0);
    }
}

/// Ask for the forecast again; while that is under way, that it is.
fn refresh_button(ui: &mut egui::Ui, busy: bool) -> bool {
    use crate::ui::a11y::Named as _;
    if busy {
        ui.spinner();
        ui.weak("Updating…");
        return false;
    }
    if crate::platform::phone_layout() {
        let icon = RichText::new(egui_phosphor::regular::ARROWS_CLOCKWISE).size(18.0);
        ui.add(egui::Button::new(icon).min_size(Vec2::splat(TOUCH)))
            .named("Refresh forecast")
            .clicked()
    } else {
        ui.button("Refresh forecast").clicked()
    }
}

const WARN: Color32 = Color32::from_rgb(245, 190, 90);
const BAD: Color32 = Color32::from_rgb(230, 120, 120);

/// A painted chart's words for a screen reader, which otherwise finds an unlabelled shape.
fn describe(resp: &egui::Response, text: impl Fn() -> String) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text()));
}

fn temperature(f: f32, unit: TempUnit) -> f32 {
    if unit == TempUnit::Celsius {
        (f - 32.0) / 1.8
    } else {
        f
    }
}

fn temp_label(f: f32, unit: TempUnit) -> String {
    if f.is_finite() {
        format!("{:.0}{}", temperature(f, unit), unit.label())
    } else {
        "—".into()
    }
}

pub(crate) fn card_time(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> String {
    tz.map_or_else(
        || clock(t, None),
        |z| t.with_timezone(&z).format("%-I:%M %p %Z").to_string(),
    )
}

fn precip_summary(
    hours: &[wxdata::forecast::Period],
    now: DateTime<Utc>,
    tz: Option<wxdata::tz::Tz>,
) -> String {
    let mut incomplete = hours.first().is_none_or(|p| p.start > now);
    let mut end = None;
    for p in hours {
        incomplete |= end.is_some_and(|t| p.start != t);
        end = Some(p.start + chrono::Duration::hours(1));
        let Some(chance) = p.precip_pct else {
            incomplete = true;
            continue;
        };
        if chance >= 30 {
            let when = if p.start <= now {
                "This hour".to_owned()
            } else {
                format!(
                    "{} {}",
                    p.start
                        .with_timezone(&tz.unwrap_or(wxdata::tz::Tz::UTC))
                        .format("%a"),
                    card_time(p.start, tz)
                )
            };
            let caveat = if incomplete {
                " · earlier coverage incomplete"
            } else {
                ""
            };
            return format!("{when} · {chance}% precipitation chance{caveat}");
        }
    }
    if incomplete {
        "Precipitation chances incomplete".to_owned()
    } else {
        "Precipitation chance below 30% in available hours".to_owned()
    }
}

/// The next hour the weather is told in other words than it is now: "Cloudy until Tue 6 PM, then
/// Light Rain". Nothing where an hour before it is missing.
fn next_change(
    hours: &[wxdata::forecast::Period],
    now: DateTime<Utc>,
    tz: Option<wxdata::tz::Tz>,
) -> Option<String> {
    let first = hours
        .first()
        .filter(|p| p.start <= now && !p.short.is_empty())?;
    let i = hours.iter().position(|p| p.short != first.short)?;
    let whole = hours[..=i]
        .windows(2)
        .all(|p| p[1].start - p[0].start == chrono::Duration::hours(1));
    let next = &hours[i];
    (whole && !next.short.is_empty()).then(|| {
        let at = next.start.with_timezone(&tz.unwrap_or(wxdata::tz::Tz::UTC));
        format!(
            "{} until {} {}, then {}",
            first.short,
            at.format("%a"),
            card_time(next.start, tz),
            next.short
        )
    })
}

fn body(ui: &mut egui::Ui, f: &PointForecast, point: &Point) {
    let Point { now, tz, unit, .. } = *point;
    let start = f
        .hourly
        .partition_point(|p| p.start + chrono::Duration::hours(1) <= now);
    let hours = &f.hourly[start..];
    let n = hours
        .partition_point(|p| p.start < now + chrono::Duration::hours(48))
        .min(48);
    let hours = &hours[..n];
    if let Some(issued) = f.hourly_issued {
        ui.weak(format!(
            "Hourly forecast issued {}",
            crate::timefmt::fmt_date_clock(issued, tz)
        ));
    }
    if hours.is_empty() {
        ui.weak(if point.busy {
            "Hourly forecast still loading…"
        } else {
            "Hourly forecast unavailable"
        });
    } else {
        ui.strong(precip_summary(hours, now, tz));
        if let Some(change) = next_change(hours, now, tz) {
            ui.label(change);
        }
        let first = &hours[..hours.len().min(24)];
        let values = first.iter().map(|p| p.temp_f).filter(|v| v.is_finite());
        if let (Some(low), Some(high)) = (
            values.clone().min_by(f32::total_cmp),
            values.max_by(f32::total_cmp),
        ) {
            ui.label(format!(
                "{} available hours · low {} · high {}",
                first.len(),
                temp_label(low, unit),
                temp_label(high, unit)
            ));
        }
        for (i, day) in hours.chunks(24).enumerate() {
            let title = format!(
                "{} – {}",
                crate::timefmt::fmt_date_clock(day[0].start, tz),
                crate::timefmt::fmt_date_clock(day[day.len() - 1].start, tz)
            );
            let row = ui.spacing().interact_size.y;
            if crate::platform::phone_layout() {
                ui.spacing_mut().interact_size.y = TOUCH;
            }
            egui::CollapsingHeader::new(title)
                .id_salt(("forecast_day", i))
                .default_open(i == 0)
                .show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = row;
                    if day
                        .windows(2)
                        .all(|p| p[1].start - p[0].start == chrono::Duration::hours(1))
                    {
                        if day.iter().all(|p| p.temp_f.is_finite()) {
                            hourly_strip(ui, day, tz, unit);
                        }
                        wind_strip(ui, day, tz);
                    } else {
                        ui.weak("Incomplete hourly coverage · see times below");
                    }
                    let cards =
                        egui::ScrollArea::horizontal()
                            .id_salt("hour_cards")
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    let mut last = None;
                                    for p in day {
                                        let local = p
                                            .start
                                            .with_timezone(&tz.unwrap_or(wxdata::tz::Tz::UTC))
                                            .date_naive();
                                        // The first card, and the first past midnight, name the day.
                                        let new_day = last.replace(local) != Some(local);
                                        hour_card(ui, p, new_day.then_some(local), tz, unit);
                                    }
                                });
                            });
                    // Its own height is what room was left, which on a short screen can be none.
                    let size = Vec2::new(cards.inner_rect.width(), cards.content_size.y);
                    pass_on_vertical(ui, egui::Rect::from_min_size(cards.inner_rect.min, size));
                });
            ui.spacing_mut().interact_size.y = row;
        }
    }
    ui.strong("This week");
    if let Some(issued) = f.daily_issued {
        ui.weak(format!(
            "Issued {}",
            crate::timefmt::fmt_date_clock(issued, tz)
        ));
    }
    let daily = days_left(&f.daily, now);
    if daily.is_empty() {
        ui.weak(if point.busy {
            "Daily forecast still loading…"
        } else {
            "Daily forecast unavailable"
        });
    }
    ui.add_space(2.0);
    if crate::platform::phone_layout() {
        // The whole page scrolls under a finger; a second scroll inside it would catch the drag.
        for p in daily {
            day_row(ui, p, unit);
        }
        return;
    }
    // Capped, not left to fill whatever room the window has: an uncapped scroll area here ate
    // the entire rest of the window, leaving nothing for the model-forecast section below it.
    egui::ScrollArea::vertical()
        .max_height(150.0)
        .show(ui, |ui| {
            for p in daily {
                day_row(ui, p, unit);
            }
        });
}

/// A row that scrolls sideways takes every drag that begins on it. One that goes up or down was
/// meant for the page.
pub(crate) fn pass_on_vertical(ui: &egui::Ui, row: egui::Rect) {
    // Where the drag began decides, not where the row has moved to since.
    let id = ui.id().with("drag_began_here");
    if let Some(at) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.press_origin())) {
        let here = at.is_some_and(|at| row.intersect(ui.clip_rect()).contains(at));
        ui.data_mut(|d| d.insert_temp(id, here));
    }
    if !ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) {
        return;
    }
    let dy = ui.input(|i| {
        let p = &i.pointer;
        let went = p.latest_pos()? - p.press_origin()?;
        (p.is_decidedly_dragging() && went.y.abs() > went.x.abs()).then(|| p.delta().y)
    });
    if let Some(dy) = dy.filter(|dy| *dy != 0.0) {
        // At once: an eased scroll starts over every frame and stays behind the finger.
        ui.scroll_with_delta_animation(Vec2::new(0.0, dy), egui::style::ScrollAnimation::none());
    }
}

/// The daily periods not over yet. A period ends where the next begins; the last is given a day.
fn days_left(
    daily: &[wxdata::forecast::Period],
    now: DateTime<Utc>,
) -> &[wxdata::forecast::Period] {
    let over = |i: usize| match daily.get(i + 1) {
        Some(next) => next.start <= now,
        None => daily[i].start + chrono::Duration::hours(24) <= now,
    };
    let first = (0..daily.len()).find(|i| !over(*i)).unwrap_or(daily.len());
    &daily[first..]
}

/// One hour as a card, and as one thing to a screen reader rather than four.
fn hour_card(
    ui: &mut egui::Ui,
    p: &wxdata::forecast::Period,
    day: Option<chrono::NaiveDate>,
    tz: Option<wxdata::tz::Tz>,
    unit: TempUnit,
) {
    let mut job = egui::text::LayoutJob::default();
    let strong = egui::TextFormat::simple(
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().strong_text_color(),
    );
    let plain = egui::TextFormat::simple(
        egui::TextStyle::Body.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    let small = egui::TextFormat::simple(
        egui::TextStyle::Small.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    if let Some(d) = day {
        job.append(&format!("{}\n", d.format("%A, %b %-d")), 0.0, small.clone());
    } else {
        job.append(" \n", 0.0, small.clone());
    }
    job.append(&card_time(p.start, tz), 0.0, strong);
    let pop = p
        .precip_pct
        .map_or_else(|| "—".to_owned(), |x| format!("{x}%"));
    let temp = temp_label(p.temp_f, unit);
    job.append(&format!("\n{temp} · {pop} precip"), 0.0, plain);
    for extra in [
        (!p.wind.is_empty()).then(|| format!("Wind {}", p.wind)),
        (!p.short.is_empty()).then(|| p.short.clone()),
    ]
    .into_iter()
    .flatten()
    {
        job.append(&format!("\n{extra}"), 0.0, small.clone());
    }
    ui.group(|ui| {
        ui.vertical(|ui| {
            ui.set_width(124.0);
            ui.add(egui::Label::new(job).wrap());
        });
    });
}

/// One daily period: on one line where there is room, or the words under the numbers on a phone.
/// Nothing runs off the side at any width or text size.
fn day_row(ui: &mut egui::Ui, p: &wxdata::forecast::Period, unit: TempUnit) {
    let narrow = crate::platform::phone_layout() || ui.available_width() < 400.0;
    let mut words = p.short.clone();
    if narrow && !p.wind.is_empty() {
        // What a pointer gets by hovering, a finger has to be shown.
        words.push_str(&format!(" · Wind {}", p.wind));
    }
    let numbers = |ui: &mut egui::Ui| {
        let name = egui::Label::new(RichText::new(&p.name).strong()).selectable(false);
        if narrow {
            ui.add(name);
        } else {
            ui.add_sized([104.0, 18.0], name.truncate());
        }
        let temp = RichText::new(temp_label(p.temp_f, unit))
            .strong()
            .color(if p.is_day {
                Color32::from_rgb(245, 190, 90)
            } else {
                Color32::from_rgb(150, 180, 240)
            });
        let pop = RichText::new(p.precip_pct.map_or_else(String::new, |x| format!("{x}%")))
            .color(Color32::from_rgb(110, 180, 240));
        let (temp, pop) = (
            egui::Label::new(temp).selectable(false),
            egui::Label::new(pop).selectable(false),
        );
        if narrow {
            ui.add(temp);
            ui.add(pop);
        } else {
            ui.add_sized([44.0, 18.0], temp);
            ui.add_sized([42.0, 18.0], pop);
        }
    };
    if narrow {
        ui.horizontal_wrapped(numbers);
        ui.add(egui::Label::new(words).wrap());
        ui.add_space(4.0);
        return;
    }
    ui.horizontal(|ui| {
        numbers(ui);
        ui.add(egui::Label::new(words).wrap());
    })
    .response
    .on_hover_text(if p.wind.is_empty() {
        p.short.clone()
    } else {
        format!("{}\nWind {}", p.short, p.wind)
    });
}

/// Field/period pickers, the plume, and one honest sentence about what the shading means. Returns
/// whether a picker changed.
fn plume_section(
    ui: &mut egui::Ui,
    plume_ui: &mut PlumeUi,
    state: &PlumeState,
    unit: TempUnit,
    tz: Option<wxdata::tz::Tz>,
) -> bool {
    let mut changed = false;
    ui.label(RichText::new("Ensemble plume (GEFS)").strong());
    ui.horizontal_wrapped(|ui| {
        touch_rows(ui);
        for f in wxdata::ensemble::EnsembleField::ALL {
            changed |= ui
                .selectable_value(&mut plume_ui.field, f, f.label())
                .changed();
        }
    });
    ui.horizontal_wrapped(|ui| {
        touch_rows(ui);
        for p in [Period::Day1, Period::Day3, Period::Day5] {
            changed |= ui
                .selectable_value(&mut plume_ui.period, p, p.label())
                .changed();
        }
    });
    ui.add_space(4.0);
    if changed {
        return true;
    }
    match state {
        PlumeState::Idle => {}
        PlumeState::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Fetching the GEFS mean and spread…");
            });
        }
        PlumeState::Failed(e) => {
            changed |= button(ui, "Retry GEFS");
            ui.colored_label(Color32::from_rgb(230, 120, 120), e);
        }
        PlumeState::Ready(points) => {
            plume_chart(ui, points, plume_ui.field, unit, tz);
            ui.weak(
                "Line: ensemble mean. Shading: one standard deviation either side — a range of \
                 plausible outcomes across the 31 members, not a limit on what can happen.",
            );
        }
    }
    changed
}

/// A native value in the units this window shows (the temperature preference, like the deterministic
/// meteogram; the field's usual unit otherwise).
fn plume_value(unit: TempUnit, field: wxdata::ensemble::EnsembleField, native: f32) -> f32 {
    use wxdata::ensemble::EnsembleField as EF;
    match field {
        EF::Temp2m => unit.from_c(native - 273.15),
        _ => field.to_display(native),
    }
}

/// A spread is a difference: convert its size, not its zero point.
fn plume_spread(unit: TempUnit, field: wxdata::ensemble::EnsembleField, native: f32) -> f32 {
    use wxdata::ensemble::EnsembleField as EF;
    match field {
        EF::Temp2m => {
            if unit == TempUnit::Celsius {
                native
            } else {
                native * 1.8
            }
        }
        _ => field.spread_to_display(native),
    }
}

fn plume_unit(unit: TempUnit, field: wxdata::ensemble::EnsembleField) -> &'static str {
    match field {
        wxdata::ensemble::EnsembleField::Temp2m => unit.label(),
        _ => field.display().0,
    }
}

/// The mean as a line with a translucent band of one standard deviation around it, hand-painted
/// like [`paint_series`]. A lead with no data breaks both, rather than drawing across it.
fn plume_chart(
    ui: &mut egui::Ui,
    points: &[wxdata::ensemble::PlumePoint],
    field: wxdata::ensemble::EnsembleField,
    unit: TempUnit,
    tz: Option<wxdata::tz::Tz>,
) {
    if points.len() < 2 {
        ui.weak("Not enough leads to draw a plume.");
        return;
    }
    // (mean, spread) per lead in display units.
    let vals: Vec<Option<(f32, f32)>> = points
        .iter()
        .map(|p| {
            Some((
                plume_value(unit, field, p.mean?),
                plume_spread(unit, field, p.spread?),
            ))
        })
        .collect();
    let extent: Vec<f32> = vals
        .iter()
        .flatten()
        .flat_map(|(m, s)| [m - s, m + s])
        .collect();
    if extent.is_empty() {
        ui.weak("No data for this period.");
        return;
    }
    let w = ui.available_width().max(220.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
    describe(&resp, || {
        let ends: Vec<String> = points
            .iter()
            .zip(&vals)
            .filter_map(|(p, v)| {
                let (m, s) = (*v)?;
                let u = plume_unit(unit, field);
                let when = card_time(p.valid, tz);
                Some(format!("{m:.0}{u} plus or minus {s:.1}{u} at {when}"))
            })
            .collect();
        format!(
            "{} ensemble mean and spread: from {} to {}",
            field.label(),
            ends[0],
            ends[ends.len() - 1]
        )
    });
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_black_alpha(90));
    let plot = rect.shrink2(Vec2::new(6.0, 4.0));
    let axis_h = 12.0;
    let body = egui::Rect::from_min_max(
        plot.left_top(),
        egui::pos2(plot.right(), plot.bottom() - axis_h),
    );
    let (lo, hi) = extent
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let (lo, hi) = if (hi - lo).abs() < 1.0 {
        (lo - 1.0, hi + 1.0)
    } else {
        (lo, hi)
    };
    let x_of = |i: usize| body.left() + (i as f32 + 0.5) / points.len() as f32 * body.width();
    let y_of = |v: f32| body.bottom() - ((v - lo) / (hi - lo).max(f32::EPSILON)) * body.height();

    // The band: one convex quad between each pair of neighbouring leads that both have data.
    let band = Color32::from_rgba_unmultiplied(120, 190, 230, 60);
    for i in 0..vals.len() - 1 {
        if let (Some((m0, s0)), Some((m1, s1))) = (vals[i], vals[i + 1]) {
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(x_of(i), y_of(m0 + s0)),
                    egui::pos2(x_of(i + 1), y_of(m1 + s1)),
                    egui::pos2(x_of(i + 1), y_of(m1 - s1)),
                    egui::pos2(x_of(i), y_of(m0 - s0)),
                ],
                band,
                Stroke::NONE,
            ));
        }
    }
    // The mean, broken at gaps.
    let color = Color32::from_rgb(120, 190, 230);
    let mut run: Vec<egui::Pos2> = Vec::new();
    for (i, v) in vals.iter().enumerate() {
        match v {
            Some((m, _)) => run.push(egui::pos2(x_of(i), y_of(*m))),
            None => {
                if run.len() > 1 {
                    p.add(egui::Shape::line(run.clone(), Stroke::new(1.8, color)));
                }
                run.clear();
            }
        }
    }
    if run.len() > 1 {
        p.add(egui::Shape::line(run, Stroke::new(1.8, color)));
    }
    // Label the range at both ends of the vertical axis, and the time along the bottom.
    let font = FontId::proportional(9.0);
    let unit = plume_unit(unit, field);
    p.text(
        body.left_top() + Vec2::new(2.0, 0.0),
        Align2::LEFT_TOP,
        format!("{hi:.0}{unit}"),
        font.clone(),
        Color32::from_gray(190),
    );
    p.text(
        body.left_bottom() - Vec2::new(-2.0, 1.0),
        Align2::LEFT_BOTTOM,
        format!("{lo:.0}{unit}"),
        font.clone(),
        Color32::from_gray(190),
    );
    let step = (points.len() / 4).max(1);
    for (i, pt) in points.iter().enumerate() {
        if i % step != 0 {
            continue;
        }
        p.text(
            egui::pos2(x_of(i), plot.bottom() - axis_h + 1.0),
            Align2::CENTER_TOP,
            short_hour(pt.valid, tz),
            font.clone(),
            Color32::from_gray(170),
        );
    }
    // The last lead's spread, in words: how uncertain the far end is is the point of a plume.
    if let Some((m, s)) = vals.iter().rev().flatten().next() {
        ui.weak(format!("Latest lead: {m:.0}{unit} ± {s:.1}{unit}"));
    }
}

/// A line of one value per hour, already in display units, over a time axis: gaps break the
/// line, and the ends and extremes are labelled with `decimals` places. Shared with the browsed
/// model field's point graph (`app/field_series.rs`).
pub(crate) fn paint_series(
    ui: &mut egui::Ui,
    points: &[(DateTime<Utc>, Option<f32>)],
    decimals: usize,
    tz: Option<wxdata::tz::Tz>,
) {
    if points.len() < 2 {
        ui.weak("Not enough hours to draw a line.");
        return;
    }
    let values: Vec<Option<f32>> = points.iter().map(|(_, v)| *v).collect();
    let finite: Vec<f32> = values.iter().filter_map(|v| *v).collect();
    if finite.is_empty() {
        ui.weak("No data for this period.");
        return;
    }

    let w = ui.available_width().max(220.0);
    let h = 110.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_black_alpha(90));

    let plot = rect.shrink2(Vec2::new(6.0, 4.0));
    let axis_h = 12.0;
    let body = egui::Rect::from_min_max(
        plot.left_top(),
        egui::pos2(plot.right(), plot.bottom() - axis_h),
    );

    let (lo, hi) = finite
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    // Always give the line some vertical room, even on a flat run.
    let (lo, hi) = if (hi - lo).abs() < 1.0 {
        (lo - 1.0, hi + 1.0)
    } else {
        (lo, hi)
    };
    let x_of = |i: usize| body.left() + (i as f32 + 0.5) / points.len() as f32 * body.width();
    let y_of =
        |v: f32| body.bottom() - ((v - lo) / (hi - lo).max(f32::EPSILON)) * body.height() * 0.82;

    // Contiguous runs of `Some` become separate polylines, so a gap breaks the line instead of
    // drawing a straight connector across an hour that failed to fetch.
    let color = Color32::from_rgb(120, 190, 230);
    let mut run: Vec<egui::Pos2> = Vec::new();
    for (i, v) in values.iter().enumerate() {
        match v {
            Some(v) => run.push(egui::pos2(x_of(i), y_of(*v))),
            None => {
                if run.len() > 1 {
                    p.add(egui::Shape::line(run.clone(), Stroke::new(1.6, color)));
                }
                run.clear();
            }
        }
    }
    if run.len() > 1 {
        p.add(egui::Shape::line(run, Stroke::new(1.6, color)));
    }

    // Label the ends and the extremes only — one value per fetched hour is noise past that.
    let font = FontId::proportional(9.0);
    let hi_i = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let lo_i = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let first_i = values.iter().position(|v| v.is_some());
    let last_i = values.iter().rposition(|v| v.is_some());
    for i in [first_i, hi_i, lo_i, last_i].into_iter().flatten() {
        let Some(v) = values[i] else { continue };
        p.text(
            egui::pos2(x_of(i), y_of(v)) - Vec2::new(0.0, 4.0),
            Align2::CENTER_BOTTOM,
            format!("{v:.decimals$}"),
            font.clone(),
            Color32::from_gray(235),
        );
    }
    // Time axis at roughly quarter-width steps.
    let step = (points.len() / 4).max(1);
    for (i, (t, _)) in points.iter().enumerate() {
        if i % step != 0 {
            continue;
        }
        p.text(
            egui::pos2(x_of(i), plot.bottom() - axis_h + 1.0),
            Align2::CENTER_TOP,
            short_hour(*t, tz),
            font.clone(),
            Color32::from_gray(170),
        );
    }
}

/// One line for [`paint_lines`], its values already in display units.
pub(crate) struct ChartLine<'a> {
    pub label: &'static str,
    pub color: Color32,
    pub points: &'a [(DateTime<Utc>, Option<f32>)],
}

/// Several lines on one time axis (the models at a point): a gap breaks a line rather than being
/// bridged and ticked at the foot, "now" is marked, and `cursor` is the hour the caller reads out.
/// Returns the time a pointer is over, and the time a tap or a sideways drag set.
pub(crate) fn paint_lines(
    ui: &mut egui::Ui,
    lines: &[ChartLine],
    unit: &str,
    decimals: usize,
    tz: Option<wxdata::tz::Tz>,
    now: DateTime<Utc>,
    cursor: DateTime<Utc>,
) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let w = ui.available_width().max(220.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 160.0), Sense::click_and_drag());
    // A drag up or down is the page's.
    pass_on_vertical(ui, rect);
    resp.widget_info(|| {
        let mut words = "Model graph".to_owned();
        for l in lines {
            let seen: Vec<_> = l
                .points
                .iter()
                .filter_map(|(t, v)| v.map(|v| (*t, v)))
                .collect();
            if let (Some(a), Some(b)) = (seen.first(), seen.last()) {
                words.push_str(&format!(
                    ". {}: {:.decimals$} {unit} at {}, {:.decimals$} {unit} at {}",
                    l.label,
                    a.1,
                    card_time(a.0, tz),
                    b.1,
                    card_time(b.0, tz)
                ));
            }
        }
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, words)
    });
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_black_alpha(90));
    let font = FontId::proportional(9.0);
    let gray = Color32::from_gray(170);
    let present = || {
        lines
            .iter()
            .flat_map(|l| l.points.iter().filter_map(|(t, v)| v.map(|v| (*t, v))))
    };
    let times = || lines.iter().flat_map(|l| l.points.iter().map(|(t, _)| *t));
    let (Some(t0), Some(t1), true) = (times().min(), times().max(), present().next().is_some())
    else {
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No values from these models",
            FontId::proportional(11.0),
            gray,
        );
        return (None, None);
    };
    let span_s = (t1 - t0).num_seconds().max(3600) as f32;
    let (lo, hi) = present().fold((f32::MAX, f32::MIN), |(a, b), (_, v)| (a.min(v), b.max(v)));
    let pad = ((hi - lo) * 0.08).max(0.5);
    let (lo, hi) = (lo - pad, hi + pad);
    let axis_h = 12.0;
    let plot = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 32.0, rect.top() + 6.0),
        egui::pos2(rect.right() - 6.0, rect.bottom() - axis_h - 2.0),
    );
    let x_of =
        |t: DateTime<Utc>| plot.left() + (t - t0).num_seconds() as f32 / span_s * plot.width();
    let y_of = |v: f32| plot.bottom() - (v - lo) / (hi - lo) * plot.height();
    let grid = Stroke::new(0.5, Color32::from_white_alpha(18));
    for k in 0..=2 {
        let v = lo + (hi - lo) * k as f32 / 2.0;
        let y = y_of(v);
        p.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            grid,
        );
        p.text(
            egui::pos2(plot.left() - 3.0, y),
            Align2::RIGHT_CENTER,
            format!("{v:.decimals$}"),
            font.clone(),
            gray,
        );
    }
    p.text(
        egui::pos2(rect.left() + 3.0, rect.bottom() - 2.0),
        Align2::LEFT_BOTTOM,
        unit,
        font.clone(),
        gray,
    );
    // Time ticks: every 6 h up to three days, local midnights beyond.
    let daily = span_s > 3.0 * 86_400.0;
    let local_hour = |t: DateTime<Utc>| {
        use chrono::Timelike;
        match tz {
            Some(tz) => t.with_timezone(&tz).hour(),
            None => t.hour(),
        }
    };
    let mut t = t0
        + chrono::Duration::seconds(i64::from(
            (3600 - t0.timestamp().rem_euclid(3600) as i32) % 3600,
        ));
    while t <= t1 {
        let h = local_hour(t);
        if (daily && h == 0) || (!daily && h.is_multiple_of(6)) {
            let x = x_of(t);
            p.line_segment(
                [egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())],
                grid,
            );
            let label = if daily {
                match tz {
                    Some(tz) => t.with_timezone(&tz).format("%a").to_string(),
                    None => t.format("%a").to_string(),
                }
            } else {
                short_hour(t, tz)
            };
            p.text(
                egui::pos2(x, plot.bottom() + 2.0),
                Align2::CENTER_TOP,
                label,
                font.clone(),
                gray,
            );
        }
        t += chrono::Duration::hours(1);
    }
    if now >= t0 && now <= t1 {
        let x = x_of(now);
        p.line_segment(
            [egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())],
            Stroke::new(1.0, Color32::from_white_alpha(70)),
        );
        p.text(
            egui::pos2(x + 2.0, plot.top()),
            Align2::LEFT_TOP,
            "now",
            font.clone(),
            gray,
        );
    }
    for (i, l) in lines.iter().enumerate() {
        let stroke = Stroke::new(1.6, l.color);
        let mut run: Vec<egui::Pos2> = Vec::new();
        let flush = |run: &mut Vec<egui::Pos2>| {
            match run.len() {
                0 => {}
                1 => {
                    p.circle_filled(run[0], 1.8, l.color);
                }
                _ => {
                    p.add(egui::Shape::line(std::mem::take(run), stroke));
                }
            }
            run.clear();
        };
        for (t, v) in l.points {
            match v {
                Some(v) => run.push(egui::pos2(x_of(*t), y_of(*v))),
                None => {
                    flush(&mut run);
                    let y = plot.bottom() - 3.0 * i as f32;
                    let x = x_of(*t);
                    p.line_segment(
                        [egui::pos2(x - 2.5, y - 2.0), egui::pos2(x + 2.5, y - 2.0)],
                        Stroke::new(2.0, l.color),
                    );
                }
            }
        }
        flush(&mut run);
    }
    let time_at = |pos: egui::Pos2| {
        let x = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        t0 + chrono::Duration::seconds((x * span_s) as i64)
    };
    let sideways = ui.input(|i| {
        let went = i.pointer.press_origin().zip(i.pointer.latest_pos());
        went.is_some_and(|(a, b)| (b - a).x.abs() > (b - a).y.abs())
    });
    let set = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked() || (resp.dragged() && sideways))
        .map(time_at);
    let over = resp
        .hover_pos()
        .filter(|_| !crate::platform::phone_layout())
        .map(time_at);
    let at = set.or(over).unwrap_or(cursor).clamp(t0, t1);
    // On the hour that is read out.
    let at = times()
        .min_by_key(|t| (*t - at).num_seconds().abs())
        .unwrap_or(at);
    let x = x_of(at);
    p.line_segment(
        [egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())],
        Stroke::new(1.0, Color32::from_white_alpha(140)),
    );
    for l in lines {
        if let Some((_, Some(v))) = l.points.iter().find(|(t, _)| *t == at) {
            p.circle_filled(egui::pos2(x, y_of(*v)), 3.0, l.color);
        }
    }
    (over, set)
}

/// Minute-by-minute rain over the point for the next hour, advected from the current radar scan.
/// This is a nowcast off one volume, not a forecast product — hence the "~" in the caption.
fn minute_strip(ui: &mut egui::Ui, minute: &[Option<f32>]) {
    use crate::rain_arrival::intensity;
    if minute.len() < 2 {
        return;
    }
    ui.label(RichText::new("Next hour (radar)").strong());
    let w = ui.available_width().max(220.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
    describe(&resp, || {
        "Radar rain bars for the next hour, summed up below".to_owned()
    });
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_black_alpha(90));
    let bw = rect.width() / minute.len() as f32;
    for (i, v) in minute.iter().enumerate() {
        let lvl = v.map(intensity).unwrap_or(0);
        if lvl == 0 {
            continue;
        }
        let (color, frac) = match lvl {
            3 => (Color32::from_rgb(230, 90, 90), 1.0),
            2 => (Color32::from_rgb(80, 170, 230), 0.75),
            _ => (Color32::from_rgb(90, 130, 190), 0.45),
        };
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + i as f32 * bw, rect.bottom() - 22.0 * frac),
            egui::pos2(rect.left() + (i + 1) as f32 * bw, rect.bottom() - 2.0),
        );
        p.rect_filled(bar, 0.0, color);
    }
    let wet: Vec<usize> = minute
        .iter()
        .enumerate()
        .filter(|(_, v)| v.is_some_and(|d| intensity(d) > 0))
        .map(|(i, _)| i)
        .collect();
    ui.small(match (wet.first(), wet.last()) {
        (Some(0), Some(e)) => format!("raining now · ends ~{e} min"),
        (Some(s), Some(e)) => format!("rain starts ~{s} min · ends ~{e} min"),
        _ => "no rain in the next hour".to_string(),
    });
}

/// The temperature and precipitation chart in words.
fn hourly_words(
    hours: &[&wxdata::forecast::Period],
    tz: Option<wxdata::tz::Tz>,
    unit: TempUnit,
) -> String {
    let at = |p: &wxdata::forecast::Period| card_time(p.start, tz);
    let by_temp = |a: &&&wxdata::forecast::Period, b: &&&wxdata::forecast::Period| {
        a.temp_f.total_cmp(&b.temp_f)
    };
    let mut words = "Temperature chart".to_owned();
    if let (Some(lo), Some(hi)) = (hours.iter().min_by(by_temp), hours.iter().max_by(by_temp)) {
        words.push_str(&format!(
            ": high {} at {}, low {} at {}",
            temp_label(hi.temp_f, unit),
            at(hi),
            temp_label(lo.temp_f, unit),
            at(lo)
        ));
    }
    if let Some(wet) = hours
        .iter()
        .filter(|p| p.precip_pct.is_some_and(|x| x > 0))
        .max_by_key(|p| p.precip_pct)
    {
        words.push_str(&format!(
            ". Highest precipitation chance {}% at {}",
            wet.precip_pct.unwrap_or(0),
            at(wet)
        ));
    }
    words
}

/// Temperature curve over precipitation-probability bars, 24 hours wide.
fn hourly_strip(
    ui: &mut egui::Ui,
    hours: &[wxdata::forecast::Period],
    tz: Option<wxdata::tz::Tz>,
    unit: TempUnit,
) {
    let hours: Vec<_> = hours.iter().take(24).collect();
    if hours.len() < 2 {
        return;
    }
    let w = ui.available_width().max(220.0);
    let h = 96.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    describe(&resp, || hourly_words(&hours, tz, unit));
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_black_alpha(90));

    let plot = rect.shrink2(Vec2::new(6.0, 4.0));
    let axis_h = 12.0;
    let body = egui::Rect::from_min_max(
        plot.left_top(),
        egui::pos2(plot.right(), plot.bottom() - axis_h),
    );

    let temps: Vec<f32> = hours.iter().map(|x| temperature(x.temp_f, unit)).collect();
    let (lo, hi) = temps
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &t| (a.min(t), b.max(t)));
    // Always give the curve some vertical room, even on a flat day.
    let (lo, hi) = if (hi - lo).abs() < 5.0 {
        (lo - 3.0, hi + 3.0)
    } else {
        (lo, hi)
    };
    let x_of = |i: usize| body.left() + (i as f32 + 0.5) / hours.len() as f32 * body.width();
    let y_of = |t: f32| body.bottom() - ((t - lo) / (hi - lo).max(1.0)) * body.height() * 0.78;

    // Precip bars first — they're the backdrop the temperature reads against.
    let bw = (body.width() / hours.len() as f32) * 0.7;
    for (i, x) in hours.iter().enumerate() {
        let Some(pc) = x.precip_pct.filter(|v| *v > 0) else {
            continue;
        };
        let frac = pc as f32 / 100.0;
        let bar = egui::Rect::from_min_max(
            egui::pos2(x_of(i) - bw / 2.0, body.bottom() - frac * body.height()),
            egui::pos2(x_of(i) + bw / 2.0, body.bottom()),
        );
        p.rect_filled(bar, 1.0, Color32::from_rgba_unmultiplied(70, 140, 230, 120));
    }

    let pts: Vec<egui::Pos2> = temps
        .iter()
        .enumerate()
        .map(|(i, &t)| egui::pos2(x_of(i), y_of(t)))
        .collect();
    p.add(egui::Shape::line(
        pts.clone(),
        Stroke::new(1.6, Color32::from_rgb(245, 190, 90)),
    ));

    // Label the ends and the extremes only — 24 numbers is noise.
    let font = FontId::proportional(9.0);
    let hottest = temps
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i);
    for i in [Some(0), hottest, Some(hours.len() - 1)]
        .into_iter()
        .flatten()
    {
        p.text(
            pts[i] - Vec2::new(0.0, 4.0),
            Align2::CENTER_BOTTOM,
            format!("{:.0}°", temps[i]),
            font.clone(),
            Color32::from_gray(235),
        );
    }
    // Time axis every 6 hours.
    for (i, x) in hours.iter().enumerate() {
        if i % 6 != 0 {
            continue;
        }
        p.text(
            egui::pos2(x_of(i), plot.bottom() - axis_h + 1.0),
            Align2::CENTER_TOP,
            short_hour(x.start, tz),
            font.clone(),
            Color32::from_gray(170),
        );
    }
}

/// Wind speed over the same 24 hours the temperature curve covers, with an arrow every third
/// hour showing where the wind is coming from.
///
/// The window showed wind only as prose on the current-conditions line, which answers "what is
/// it doing now" but not "when does it get windy" — the question that decides whether you tie
/// something down. Gusts are missing on purpose: neither feed publishes an hourly gust, so
/// there is nothing honest to draw.
fn wind_strip(ui: &mut egui::Ui, hours: &[wxdata::forecast::Period], tz: Option<wxdata::tz::Tz>) {
    let hours: Vec<_> = hours.iter().take(24).collect();
    // Nothing to say if the feed gave no numbers — the NWS publishes wind as prose, and a
    // string it cannot parse must not become a flat line at zero.
    if hours.len() < 2 || hours.iter().all(|h| h.wind_mph.is_none()) {
        return;
    }
    let w = ui.available_width().max(220.0);
    let h = 46.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_black_alpha(90));
    let body = rect.shrink2(Vec2::new(6.0, 5.0));

    let peak = hours
        .iter()
        .filter_map(|x| x.wind_mph)
        .fold(0.0f32, f32::max);
    let scale = peak.max(10.0); // a calm day still gets a sensible scale rather than a magnified wobble
    let x_of = |i: usize| body.left() + (i as f32 + 0.5) / hours.len() as f32 * body.width();
    let y_of = |v: f32| body.bottom() - (v / scale) * body.height() * 0.62;

    // Missing observations interrupt the line.
    for (i, pair) in hours.windows(2).enumerate() {
        if let (Some(a), Some(b)) = (pair[0].wind_mph, pair[1].wind_mph) {
            p.line_segment(
                [
                    egui::pos2(x_of(i), y_of(a)),
                    egui::pos2(x_of(i + 1), y_of(b)),
                ],
                Stroke::new(1.6, Color32::from_rgb(120, 210, 190)),
            );
        }
    }

    // Direction arrows: every third hour, pointing the way the wind is going (the compass
    // reading is where it comes *from*, so the arrow is the reverse).
    for (i, x) in hours.iter().enumerate() {
        if i % 3 != 0 {
            continue;
        }
        let (Some(v), Some(from_deg)) = (x.wind_mph, x.wind_deg) else {
            continue;
        };
        let to = (from_deg + 180.0).to_radians();
        // Screen y grows downward, so north is -y.
        let dir = Vec2::new(to.sin(), -to.cos());
        let c = egui::pos2(x_of(i), y_of(v) - 9.0);
        let tip = c + dir * 4.5;
        let tail = c - dir * 4.5;
        let wing = Vec2::new(-dir.y, dir.x) * 2.4;
        let grey = Color32::from_gray(180);
        p.line_segment([tail, tip], Stroke::new(1.0, grey));
        p.line_segment([tip, tip - dir * 3.0 + wing], Stroke::new(1.0, grey));
        p.line_segment([tip, tip - dir * 3.0 - wing], Stroke::new(1.0, grey));
    }

    p.text(
        rect.left_top() + Vec2::new(6.0, 2.0),
        Align2::LEFT_TOP,
        format!("wind · peak {peak:.0} mph"),
        FontId::proportional(9.0),
        Color32::from_gray(170),
    );
    describe(&resp, || {
        let at = hours
            .iter()
            .filter(|h| h.wind_mph == Some(peak))
            .map(|h| card_time(h.start, tz))
            .next()
            .unwrap_or_default();
        format!("Wind over these hours: strongest {peak:.0} mph at {at}")
    });
    resp.on_hover_text("Sustained wind over the next 24 hours; arrows show which way it blows");
}

/// One-line current conditions, skipping whatever the station didn't report:
/// `74°F · dew 62°F · 62% rh · SW 12 kt G18 · 29.92 inHg · KOKC`.
fn conditions_line(o: &wxdata::obs::Observation, station: &str, unit: TempUnit) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(t) = o.temp_c {
        parts.push(format!("{:.0}{}", unit.from_c(t), unit.label()));
    }
    if let Some(d) = o.dewpoint_c {
        parts.push(format!("dew {:.0}{}", unit.from_c(d), unit.label()));
    }
    if let Some(rh) = o.rh {
        parts.push(format!("{rh:.0}% rh"));
    }
    if let Some(kmh) = o.wind_kmh {
        let kt = kmh / 1.852;
        let dir = o
            .wind_dir_deg
            .map(|d| format!("{} ", crate::ui::sensor_window::compass(d)))
            .unwrap_or_default();
        let gust = match o.gust_kmh {
            Some(g) => format!(" G{:.0}", g / 1.852),
            None => String::new(),
        };
        parts.push(if kt < 1.0 {
            "calm".to_string()
        } else {
            format!("{dir}{kt:.0} kt{gust}")
        });
    }
    // Sea-level pressure is what people read off a barometer; fall back to the station value.
    if let Some(pa) = o.slp_pa.or(o.pressure_pa) {
        parts.push(format!("{:.2} inHg", pa / 3386.389));
    }
    if !station.is_empty() {
        parts.push(station.to_string());
    }
    parts.join(" · ")
}

/// `Sunrise 6:14 AM · Sunset 8:42 PM · Waxing gibbous`, or just the moon during polar day/night.
// ponytail: words, not ↑/↓ arrows — those render as tofu boxes in the Android font stack.
fn almanac_line(at: (f64, f64), tz: Option<wxdata::tz::Tz>, now: DateTime<Utc>) -> String {
    let date = match tz {
        Some(tz) => now.with_timezone(&tz).date_naive(),
        // Without the zone, the day it is by the sun there: the UTC day can be yesterday's.
        None => (now + chrono::Duration::seconds((at.0 * 240.0) as i64)).date_naive(),
    };
    let (moon, _) = crate::astro::moon_label(crate::astro::moon_phase(now));
    match crate::astro::sun_times(at.1, at.0, date) {
        Some((rise, set)) => {
            format!(
                "Sunrise {} · Sunset {} · {moon}",
                clock(rise, tz),
                clock(set, tz)
            )
        }
        None => moon.to_string(),
    }
}

fn clock(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> String {
    match tz {
        Some(tz) => t.with_timezone(&tz).format("%-I:%M %p").to_string(),
        None => t.format("%H:%MZ").to_string(),
    }
}

fn short_hour(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> String {
    match tz {
        Some(tz) => t.with_timezone(&tz).format("%-I%p").to_string(),
        None => t.format("%HZ").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::obs::Observation;

    fn at(h: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_544_600_000 / 3600 * 3600 + h * 3600, 0).unwrap()
    }

    #[test]
    fn a_period_goes_when_the_next_begins_and_the_last_after_a_day() {
        let day = |h: i64| wxdata::forecast::Period {
            start: at(h),
            ..Default::default()
        };
        let daily = [day(0), day(12), day(24)];
        let left = |h: i64| days_left(&daily, at(h)).len();
        assert_eq!(
            [left(-6), left(0), left(11), left(12), left(24)],
            [3, 3, 3, 2, 1]
        );
        assert_eq!([left(47), left(48)], [1, 0]);
        assert!(days_left(&[], at(0)).is_empty());
    }

    #[test]
    fn an_old_report_says_so_first() {
        let point = |now| Point {
            at: (-97.3, 35.3),
            now,
            tz: None,
            zone_missing: false,
            unit: TempUnit::Fahrenheit,
            minute: None,
            report: Report::None,
            busy: false,
            checked: None,
            error: None,
        };
        let mut o = blank();
        o.time = Some(at(0));
        let warn = |o: &Observation, now| report_lines("KOUN", o, &point(now)).0;
        assert_eq!(warn(&o, at(1)), None);
        assert_eq!(warn(&o, at(2)), None);
        assert_eq!(
            warn(&o, at(3)).unwrap(),
            "Out of date: KOUN last reported 3 h ago"
        );
        assert!(warn(&o, at(-1))
            .unwrap()
            .contains("ahead of this device's clock"));
        o.time = None;
        assert_eq!(warn(&o, at(1)).unwrap(), "Report without a time");
    }

    #[test]
    fn repeated_local_hours_have_distinct_offsets() {
        let t = DateTime::parse_from_rfc3339("2026-11-01T06:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let tz = wxdata::tz::site_tz("KTLX");
        assert_ne!(
            card_time(t, tz),
            card_time(t + chrono::Duration::hours(1), tz)
        );
    }
    #[test]
    fn precipitation_gaps_are_not_a_dry_interval() {
        let now = Utc::now();
        let mut period = wxdata::forecast::Period {
            start: now,
            name: String::new(),
            temp_f: 50.0,
            precip_pct: Some(30),
            short: String::new(),
            wind: String::new(),
            wind_mph: None,
            wind_deg: None,
            is_day: true,
        };
        assert!(precip_summary(&[period.clone()], now, None).contains("This hour"));
        period.start += chrono::Duration::hours(2);
        assert!(precip_summary(&[period.clone()], now, None).contains("incomplete"));
        period.precip_pct = None;
        assert!(!precip_summary(&[period], now, None).contains("below"));
    }
    #[test]
    fn temperature_units_and_missing_values_are_consistent() {
        use wxdata::ensemble::EnsembleField as EF;
        let c = TempUnit::Celsius;
        assert_eq!(temp_label(32.0, c), "0°C");
        assert_eq!(temp_label(f32::NAN, c), "—");
        assert_eq!(plume_value(c, EF::Temp2m, 273.15), 0.0);
        assert_eq!(plume_spread(c, EF::Temp2m, 5.0), 5.0);
        assert_eq!(plume_unit(c, EF::Temp2m), "°C");
    }

    fn blank() -> Observation {
        Observation {
            time: None,
            temp_c: None,
            dewpoint_c: None,
            rh: None,
            wind_kmh: None,
            gust_kmh: None,
            wind_dir_deg: None,
            pressure_pa: None,
            slp_pa: None,
        }
    }

    #[test]
    fn full_observation_reads_like_a_metar() {
        let o = Observation {
            temp_c: Some(23.3),
            dewpoint_c: Some(16.7),
            rh: Some(66.0),
            wind_kmh: Some(22.2),
            gust_kmh: Some(33.3),
            wind_dir_deg: Some(225.0),
            slp_pa: Some(101_320.0),
            ..blank()
        };
        assert_eq!(
            conditions_line(&o, "KOKC", TempUnit::Fahrenheit),
            "74°F · dew 62°F · 66% rh · SW 12 kt G18 · 29.92 inHg · KOKC"
        );
    }

    #[test]
    fn missing_fields_are_dropped_not_blanked() {
        let o = Observation {
            temp_c: Some(10.0),
            ..blank()
        };
        assert_eq!(
            conditions_line(&o, "KXYZ", TempUnit::Fahrenheit),
            "50°F · KXYZ"
        );
        assert_eq!(conditions_line(&blank(), "", TempUnit::Fahrenheit), "");
    }

    #[test]
    fn wind_without_gust_or_direction() {
        let o = Observation {
            wind_kmh: Some(18.5),
            ..blank()
        };
        assert_eq!(conditions_line(&o, "", TempUnit::Fahrenheit), "10 kt");
        let calm = Observation {
            wind_kmh: Some(0.0),
            wind_dir_deg: Some(0.0),
            ..blank()
        };
        assert_eq!(conditions_line(&calm, "", TempUnit::Fahrenheit), "calm");
    }

    #[test]
    fn station_pressure_backfills_sea_level() {
        let o = Observation {
            pressure_pa: Some(96_000.0),
            ..blank()
        };
        assert_eq!(conditions_line(&o, "", TempUnit::Fahrenheit), "28.35 inHg");
    }

    #[test]
    fn almanac_line_has_both_events_in_the_tropics() {
        // A fixed date, not the wall clock: within a few days of either equinox the sun really
        // does rise and set even at 89 N, so a `Utc::now()` version of this failed every
        // September and March.
        let solstice: DateTime<Utc> = "2026-06-21T12:00:00Z".parse().unwrap();
        let s = almanac_line((-97.5, 35.5), None, solstice);
        assert!(s.contains("Sunrise") && s.contains("Sunset"), "got {s}");
        // Polar latitudes lose the sun (midnight sun here) but keep the moon.
        let polar = almanac_line((15.0, 89.0), None, solstice);
        assert!(!polar.contains("Sunrise"), "got {polar}");
        assert!(!polar.is_empty());
    }
}

#[cfg(test)]
mod plume_tests {
    use super::*;
    use wxdata::ensemble::EnsembleField as EF;

    #[test]
    fn a_plume_reads_in_the_windows_own_units_and_a_spread_ignores_the_zero_point() {
        // 273.15 K is freezing: 32 °F, not the -459 a spread-style conversion would give.
        assert!((plume_value(TempUnit::Fahrenheit, EF::Temp2m, 273.15) - 32.0).abs() < 1e-3);
        // A 5 K spread is 9 °F wide.
        assert!((plume_spread(TempUnit::Fahrenheit, EF::Temp2m, 5.0) - 9.0).abs() < 1e-4);
        assert_eq!(plume_unit(TempUnit::Fahrenheit, EF::Temp2m), "°F");
        // Pressure: Pa to hPa for both a value and a spread.
        assert!((plume_value(TempUnit::Fahrenheit, EF::Mslp, 101_325.0) - 1013.25).abs() < 1e-2);
        assert!((plume_spread(TempUnit::Fahrenheit, EF::Mslp, 500.0) - 5.0).abs() < 1e-4);
        assert_eq!(plume_unit(TempUnit::Fahrenheit, EF::Mslp), "hPa");
        // CAPE is already in its display unit.
        assert_eq!(plume_value(TempUnit::Fahrenheit, EF::Cape, 1500.0), 1500.0);
        assert_eq!(plume_unit(TempUnit::Fahrenheit, EF::Cape), "J/kg");
    }

    #[test]
    fn plume_leads_are_six_hourly_from_the_start_and_fit_the_period() {
        assert_eq!(Period::Day1.plume_hours(), [0, 6, 12, 18, 24]);
        assert_eq!(Period::Day3.plume_hours().last(), Some(&72));
        let five = Period::Day5.plume_hours();
        assert_eq!(five.len(), 21);
        assert!(five.iter().all(|h| h.is_multiple_of(6)));
        // Two reads per lead: even the longest plume stays a small, bounded number of requests.
        assert!(five.len() * 2 <= 42);
    }
}
