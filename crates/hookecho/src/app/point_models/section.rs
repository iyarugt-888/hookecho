//! The comparison in the forecast drawer: what to read and what it takes, the graph and its
//! cursor, the same values as a table, and each model's own state.
use super::*;
use crate::ui::forecast_window::{self as page, button, card_time, touch_rows};
use egui::RichText;

pub(super) const WARN: egui::Color32 = egui::Color32::from_rgb(245, 190, 90);
const BAD: egui::Color32 = egui::Color32::from_rgb(230, 120, 120);
/// How far from the cursor a model's nearest hour may be and still be read out, with its time.
const NEAR_H: i64 = 3;

/// Kilobytes for one hour of a common product with its file's index, for models not read on this
/// device yet: read from the public files on 2026-12-26 (`tests::sizes_live`). Models that answered
/// nothing that day are not here, and their size is said to be unknown.
#[rustfmt::skip]
const MEASURED_KB: &[(&str, &[(&str, u32)])] = &[
    ("hrrr", &[("t2m", 1294), ("td2m", 1344), ("rh2m", 1722), ("wind10m", 4773), ("gust", 1404), ("mslp", 650), ("precip", 944), ("cape", 268), ("refc", 663), ("tcdc", 741), ("vis", 1541), ("pwat", 854), ("t850", 610), ("z500", 760), ("snod", 410)]),
    ("rap", &[("t2m", 97), ("td2m", 100), ("rh2m", 73), ("wind10m", 173), ("gust", 101), ("mslp", 58), ("precip", 53), ("cape", 39), ("refc", 97), ("tcdc", 74), ("vis", 116), ("pwat", 69), ("t850", 58), ("z500", 71), ("snod", 65)]),
    ("rrfs", &[("t2m", 1763), ("td2m", 1848), ("rh2m", 1636), ("wind10m", 3828), ("gust", 1273), ("precip", 283), ("cape", 510), ("refc", 1009), ("tcdc", 614), ("vis", 2992), ("pwat", 875), ("snod", 676)]),
    ("nbm", &[("t2m", 1996), ("td2m", 1894), ("rh2m", 1633), ("cape", 1141), ("vis", 849), ("pwat", 942), ("snod", 1192)]),
    ("hrrr-prs", &[("t2m", 1323), ("td2m", 1372), ("rh2m", 1751), ("wind10m", 4802), ("gust", 1432), ("mslp", 678), ("precip", 973), ("cape", 296), ("refc", 691), ("tcdc", 770), ("vis", 1569), ("pwat", 882), ("t850", 638), ("z500", 789), ("snod", 439)]),
    ("gfs", &[("t2m", 907), ("td2m", 953), ("rh2m", 822), ("wind10m", 1940), ("gust", 659), ("mslp", 1040), ("precip", 458), ("cape", 524), ("refc", 867), ("tcdc", 865), ("vis", 784), ("pwat", 1223), ("t850", 883), ("z500", 860), ("snod", 621)]),
    ("ecmwf", &[("t2m", 358), ("td2m", 377), ("wind10m", 1513), ("mslp", 553), ("precip", 425), ("pwat", 394), ("t850", 307), ("z500", 448)]),
    ("gefs-mean", &[("t2m", 231), ("rh2m", 203), ("wind10m", 497), ("pwat", 149), ("t850", 127), ("z500", 223), ("snod", 86)]),
];

/// The most an hour took as the grid points around a place (the same day, all three models): a wind
/// is two fields, a total comes with the other totals of its hour.
fn measured_small(p: &Product) -> u32 {
    match p {
        Product::Quick(Quick::Precip) => 640,
        Product::Quick(Quick::Wind10m | Quick::Cloud) | Product::Field { vector: true, .. } => 390,
        _ => 200,
    }
}

pub(super) fn measured(m: PointModel, p: &Product, small: bool) -> Option<u32> {
    if small {
        return Some(measured_small(p));
    }
    let Product::Quick(q) = p else { return None };
    let (_, row) = MEASURED_KB.iter().find(|(id, _)| *id == m.id())?;
    let (_, kb) = row.iter().find(|(slug, _)| *slug == q.slug())?;
    Some(kb * 1000)
}

pub(super) fn size_text(bytes: u64) -> String {
    match bytes {
        0 => "nothing".into(),
        1..1_000 => "under 1 kB".into(),
        1_000..100_000 => format!("{:.0} kB", bytes as f64 / 1e3),
        100_000..10_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.0} MB", bytes as f64 / 1e6),
    }
}

impl Estimate {
    // Count outstanding model/lead pairs, not HTTP requests. Models may
    // publish fewer hours than the requested sampling interval allows.
    fn transfer(&self) -> String {
        match self.leads {
            0 => self.text(),
            1 => format!("1 sample · {}", self.text()),
            n => format!("{n} samples · {}", self.text()),
        }
    }

    fn choice(&self, span: Span) -> String {
        let interval = match span.step() {
            1 => "hourly".to_owned(),
            n => format!("every {n} h"),
        };
        format!("{} · {interval}\n{}", span.label(), self.transfer())
    }

    /// In a few words: a size, a lower bound with what is not in it, or that it is not known.
    pub(super) fn text(&self) -> String {
        match (self.leads, self.bytes, self.unknown.len()) {
            (0, ..) if self.held > 0 => "already on this device".into(),
            (0, ..) => "nothing to download".into(),
            (_, 1..1_000, 0) => "under 1 kB".into(),
            (_, b, 0) => format!("about {}", size_text(b)),
            (_, 0, _) => "size not known yet".into(),
            (_, b, 1) => format!("{} + {} (size not known)", size_text(b), self.unknown[0]),
            (_, b, n) => format!("{} + {n} models of unknown size", size_text(b)),
        }
    }
}

/// What a model says at the cursor.
#[derive(Debug, PartialEq)]
pub(super) enum At {
    Value(f32),
    /// At its nearest hour, where it has none at this one.
    Near(DateTime<Utc>, f32),
    /// The hour was asked for and the run does not have it.
    Gap,
    None,
}

pub(super) fn at(points: &Series, t: DateTime<Utc>) -> At {
    match points.iter().find(|(x, _)| *x == t) {
        Some((_, Some(v))) => return At::Value(*v),
        Some((_, None)) => return At::Gap,
        None => {}
    }
    points
        .iter()
        .filter_map(|(x, v)| v.map(|v| (*x, v)))
        .filter(|(x, _)| (*x - t).num_minutes().abs() <= NEAR_H * 60)
        .min_by_key(|(x, _)| (*x - t).num_seconds().abs())
        .map_or(At::None, |(x, v)| At::Near(x, v))
}

/// How many models have a value at `t` itself, with the lowest and the highest. One that is read
/// out at another hour is not among them: the hours would be the difference, not the models.
fn spread(lines: &[(PointModel, Series)], t: DateTime<Utc>) -> Option<(usize, f32, f32)> {
    let here: Vec<f32> = lines
        .iter()
        .filter_map(|(_, points)| match at(points, t) {
            At::Value(v) => Some(v),
            _ => None,
        })
        .collect();
    let low = here.iter().copied().reduce(f32::min)?;
    let high = here.iter().copied().reduce(f32::max)?;
    (here.len() > 1).then_some((here.len(), low, high))
}

pub(super) fn ago(d: chrono::Duration) -> String {
    match d.num_minutes() {
        ..1 => "just now".into(),
        m if m < 90 => format!("{m} min ago"),
        m => format!("{} h ago", (m + 30) / 60),
    }
}

impl PointModels {
    /// The section in the forecast window: product and models, how far to read and what that
    /// takes, the graph or table, and each model's line in words.
    pub(crate) fn section(
        &mut self,
        ui: &mut egui::Ui,
        point: (f64, f64),
        tz: Option<wxdata::tz::Tz>,
        temp: crate::settings::TempUnit,
    ) {
        let now = crate::app::point_forecast::clock();
        self.pickers(ui, point);
        self.data_mode(ui);
        self.reach(ui, point, now);
        self.run_picker(ui, now, tz);
        let unit = self.product.unit();
        let to_f = unit == "°C" && temp == crate::settings::TempUnit::Fahrenheit;
        let shown_unit = if to_f { "°F" } else { unit };
        let convert = |v: f32| if to_f { temp.from_c(v) } else { v };
        let decimals = decimals(shown_unit);
        let lines: Vec<(PointModel, Series)> = self
            .models
            .iter()
            .map(|m| {
                let points = self.series(*m, now);
                (
                    *m,
                    points
                        .into_iter()
                        .map(|(t, v)| (t, v.map(convert)))
                        .collect(),
                )
            })
            .collect();
        let hours: BTreeSet<DateTime<Utc>> = lines
            .iter()
            .flat_map(|(_, p)| p.iter().map(|(t, _)| *t))
            .collect();
        if hours.is_empty() {
            for (m, _) in &lines {
                self.row(ui, *m, None, now, tz);
            }
            self.history(ui, point, tz, now, (shown_unit, decimals, &convert));
            self.verification(ui, point, tz, now, (shown_unit, decimals, &convert));
            return;
        }
        let near = |t: DateTime<Utc>| {
            hours
                .iter()
                .copied()
                .min_by_key(|h| (*h - t).num_seconds().abs())
                .unwrap_or(t)
        };
        let mut at = near(self.cursor.unwrap_or(now));
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            for (table, name) in [(false, "Graph"), (true, "Table")] {
                if ui.selectable_label(self.table == table, name).clicked() && self.table != table {
                    self.table = table;
                    self.changed = true;
                }
            }
        });
        if self.table {
            if let Some(t) = table(ui, &lines, &hours, at, shown_unit, decimals, tz) {
                self.cursor = Some(t);
            }
        } else {
            let chart: Vec<page::ChartLine> = lines
                .iter()
                .map(|(m, points)| page::ChartLine {
                    label: m.label(),
                    color: model_color(*m),
                    points,
                })
                .collect();
            let (over, set) = page::paint_lines(ui, &chart, shown_unit, decimals, tz, now, at);
            if let Some(t) = set {
                self.cursor = Some(near(t));
            }
            at = over.map_or(at, near);
        }
        // The cursor by its hour, for a thumb, a keyboard and a screen reader.
        ui.horizontal_wrapped(|ui| {
            use crate::ui::a11y::Named as _;
            use egui_phosphor::regular as icon;
            touch_rows(ui);
            let step = |ui: &mut egui::Ui, glyph: &str, name: &str, to: Option<&DateTime<Utc>>| {
                let b =
                    egui::Button::new(glyph).min_size(ui.spacing().interact_size.y * egui::Vec2::X);
                let pressed = ui.add_enabled(to.is_some(), b).named(name).clicked();
                to.copied().filter(|_| pressed)
            };
            let back = step(
                ui,
                icon::CARET_LEFT,
                "Earlier hour",
                hours.range(..at).next_back(),
            );
            let next = hours
                .range((std::ops::Bound::Excluded(at), std::ops::Bound::Unbounded))
                .next();
            let on = step(ui, icon::CARET_RIGHT, "Later hour", next);
            if let Some(t) = back.or(on) {
                self.cursor = Some(t);
            }
            ui.strong(hour(at, tz));
            if self.cursor.is_some_and(|c| near(c) != near(now)) && button(ui, "Now") {
                self.cursor = None;
            }
        });
        for (m, points) in &lines {
            let text = match self::at(points, at) {
                At::Value(v) => Some(format!("{v:.decimals$} {shown_unit}")),
                At::Near(t, v) => Some(format!(
                    "{v:.decimals$} {shown_unit} at {}",
                    card_time(t, tz)
                )),
                At::Gap => Some("missing at this hour".into()),
                At::None if points.is_empty() => None,
                At::None => Some("no value near this hour".into()),
            };
            self.row(ui, *m, text, now, tz);
        }
        // Totals since each run's own start are not of the same hours, so they are not set
        // against each other.
        if self.product.instant() {
            if let Some((n, low, high)) = spread(&lines, at) {
                // Of the numbers as they are read, so that the sum on the screen is right.
                let tens = 10f32.powi(decimals as i32);
                let apart = ((high * tens).round() - (low * tens).round()) / tens;
                ui.label(format!(
                    "{n} models at this hour: {low:.decimals$} to {high:.decimals$} {shown_unit}, \
                     {apart:.decimals$} apart",
                ));
            }
        }
        ui.weak(
            "Each line is one model run read at this point, on its own hours, and drawn straight \
             from one to the next: a break is an hour the run does not have. Model guidance is not \
             the official forecast.",
        );
        self.history(ui, point, tz, now, (shown_unit, decimals, &convert));
        self.verification(ui, point, tz, now, (shown_unit, decimals, &convert));
    }

    /// Which product and which models.
    fn pickers(&mut self, ui: &mut egui::Ui, at: (f64, f64)) {
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            let mut product = self.product.clone();
            egui::ComboBox::from_id_salt("point_models_product")
                .selected_text(product.label())
                .width(ui.available_width().min(220.0))
                .show_ui(ui, |ui| {
                    touch_rows(ui);
                    for q in Quick::ALL {
                        ui.selectable_value(&mut product, Product::Quick(q), q.label());
                    }
                });
            if product != self.product {
                self.product = product;
                self.changed = true;
            }
            if ui
                .selectable_label(self.picker.open, "Any field\u{2026}")
                .on_hover_text("Pick any field from one model's own file inventory")
                .clicked()
            {
                self.picker.open = !self.picker.open;
                if self.picker.model.is_none() {
                    self.picker.model = self.models.iter().copied().find(|m| m.has_inventory());
                }
            }
        });
        if self.picker.open {
            self.field_picker(ui);
        }
        let names: Vec<_> = self.models.iter().map(|m| m.label()).collect();
        let row = ui.spacing().interact_size.y;
        touch_rows(ui);
        let title = match names.len() {
            0 => "Choose models".to_owned(),
            _ => format!("Models: {}", names.join(", ")),
        };
        egui::CollapsingHeader::new(title)
            .id_salt("point_models_which")
            .default_open(!crate::platform::phone_layout())
            .show(ui, |ui| self.model_chips(ui, at));
        ui.spacing_mut().interact_size.y = row;
    }

    fn model_chips(&mut self, ui: &mut egui::Ui, at: (f64, f64)) {
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            ui.spacing_mut().item_spacing.x = 4.0;
            for m in ALL {
                let on = self.models.contains(&m);
                let covers = m.covers(at.0, at.1);
                let text = RichText::new(m.label()).color(if on {
                    model_color(m)
                } else {
                    ui.visuals().weak_text_color()
                });
                let mut resp = ui.selectable_label(on, text);
                if !covers {
                    resp = resp.on_hover_text("This point is outside its grid");
                } else if let Some(why) = m.unreadable_here() {
                    resp = resp.on_hover_text(format!("Not here: {why}"));
                }
                if !resp.clicked() {
                    continue;
                }
                if on {
                    self.models.retain(|x| *x != m);
                    self.waiting.remove(m.id());
                } else if self.models.len() < MAX_MODELS {
                    self.models.push(m);
                    self.models.sort_by_key(|x| ALL.iter().position(|y| y == x));
                    if self.metered && self.wanted.is_some() {
                        self.waiting.insert(m.id());
                    }
                }
                self.changed = true;
            }
        });
        if self.models.len() >= MAX_MODELS {
            ui.weak(format!("Up to {MAX_MODELS} models at once"));
        }
    }

    /// The nearest grid point alone, or the national fields.
    fn data_mode(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_arch = "wasm32") {
            return; // The browser cannot reach the service that cuts them.
        }
        let low = self.low();
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            for (on, name) in [(true, "Low data"), (false, "Whole fields")] {
                if ui.selectable_label(low == on, name).clicked() && low != on {
                    self.set_low(on);
                }
            }
        });
        ui.weak(if low {
            "Reads only the grid point nearest this place, from the HRRR, RAP and GFS."
        } else {
            "Reads each model's whole national or global field. A value here is weighed between the \
             grid points around this place."
        });
    }

    /// How far to read, what that takes, and stopping it.
    fn reach(&mut self, ui: &mut egui::Ui, at: (f64, f64), now: DateTime<Utc>) {
        if self.models.is_empty() {
            return;
        }
        let loading = self.lines.values().any(|l| l.status == LineStatus::Loading);
        let done = self.wanted.filter(|_| !loading);
        let over = if self.metered { " on mobile data" } else { "" };
        let mut load = None;
        if loading {
            let (got, of) = self.lines.values().fold((0, 0), |(g, n), l| {
                let all = l.status != LineStatus::Loading;
                (g + if all { l.expected } else { l.got }, n + l.expected)
            });
            ui.horizontal_wrapped(|ui| {
                touch_rows(ui);
                ui.spinner();
                let so_far = size_text(self.cost().1);
                ui.label(match of {
                    0 => "Finding the newest runs\u{2026}".to_owned(),
                    _ => format!("{got} of {of} samples \u{b7} {so_far}"),
                });
                if button(ui, "Cancel") {
                    self.halt();
                }
            });
        } else if done.is_none() {
            let e = self.estimate(at, Span::H6, now);
            let update = if self.read_at(now).is_some() {
                "Update next 6 hours"
            } else {
                "Show next 6 hours"
            };
            ui.horizontal_wrapped(|ui| {
                if button(ui, update) {
                    load = Some(Span::H6);
                }
                ui.weak(format!("{}{over}", e.transfer()));
            });
        }
        // What is read already is a matter of how much of it to show.
        let far = self.wanted.unwrap_or(Span::H6);
        if done.is_some_and(|d| d > Span::H6) {
            ui.horizontal_wrapped(|ui| {
                touch_rows(ui);
                ui.label("Show");
                for s in Span::ALL.into_iter().filter(|s| *s <= far) {
                    ui.selectable_value(&mut self.span, s, s.label());
                }
            });
        }
        if !loading && far < Span::D10 {
            ui.horizontal_wrapped(|ui| {
                ui.label(if done.is_some() {
                    "Extend to"
                } else {
                    "Or as far as"
                });
                for s in Span::ALL.into_iter().filter(|s| *s > far) {
                    // To begin with, the next step and the whole; the ones between come after.
                    if done.is_none() && matches!(s, Span::H48 | Span::D5) {
                        continue;
                    }
                    let estimate = self.estimate(at, s, now);
                    if button(ui, &estimate.choice(s)) {
                        load = Some(s);
                    }
                }
            });
        }
        if let Some(span) = load {
            self.load(span);
            ui.ctx().request_repaint();
        }
        let (requests, bytes) = self.cost();
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            if requests > 0 && !loading {
                let stopped = if self.wanted.is_none() {
                    "Stopped after"
                } else {
                    "Downloaded"
                };
                ui.weak(format!(
                    "{stopped} {} in {requests} requests",
                    size_text(bytes)
                ));
            } else if self.wanted.is_none() && self.read_at(now).is_none() {
                ui.weak("No model is downloaded until you ask.");
            }
            let Some(read) = self.read_at(now).filter(|_| !loading) else {
                return;
            };
            let old = now - read;
            if self.wanted.is_none() || old.num_seconds() >= CACHE_SECS as i64 {
                ui.weak(format!("Kept on this device, read {}", ago(old)));
            }
            if self.wanted.is_some()
                && old.num_seconds() >= CACHE_SECS as i64
                && button(ui, "Read the newest runs")
            {
                self.load(far);
            }
        });
    }

    /// When the oldest of what is on show was read.
    fn read_at(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.models
            .iter()
            .filter(|m| self.series(**m, now).iter().any(|(_, v)| v.is_some()))
            .filter_map(|m| self.cache.get(&self.shown_key(*m)?).map(|s| s.read))
            .min()
    }

    /// One model: its colour, what it says at the cursor, its run and age, and what is wrong.
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        m: PointModel,
        value: Option<String>,
        now: DateTime<Utc>,
        tz: Option<wxdata::tz::Tz>,
    ) {
        let (mut again, mut stop) = (false, false);
        let series = self.series(m, now);
        let gaps = series.iter().filter(|(_, v)| v.is_none()).count();
        let key = self.shown_key(m).filter(|_| series.len() > gaps);
        let read = key.as_ref().and_then(|k| self.cache.get(k)).map(|s| s.read);
        let line = self.lines.get(&m);
        let status = line.map(|l| &l.status);
        let way = self.way(m);
        let asks = way == Way::Ask && m.unreadable_here().is_none();
        if value.is_none() && status.is_none() && !self.waiting.contains(m.id()) && !asks {
            return;
        }
        // What this model's whole fields would take, said on the button that reads them.
        let whole = || {
            let one = PointModels {
                models: vec![m],
                low: Some(false),
                product: self.product.clone(),
                sizes: self.sizes.clone(),
                ..Default::default()
            };
            let at = self.at.unwrap_or_default();
            one.estimate(at, self.wanted.unwrap_or(Span::H6), now)
                .text()
        };
        let mut fields = false;
        let touch = |ui: &mut egui::Ui| {
            if gaps > 0 || !matches!(status, None | Some(LineStatus::Done)) {
                touch_rows(ui);
            }
        };
        ui.horizontal_wrapped(|ui| {
            touch(ui);
            ui.label(RichText::new("\u{25cf}").color(model_color(m)));
            ui.label(RichText::new(m.label()).strong());
            if let Some(v) = &value {
                ui.label(RichText::new(v).strong());
            }
            if let Some(k) = &key {
                let old = now - k.run;
                ui.weak(format!(
                    "{} run, {} ago",
                    k.run.format("%a %HZ"),
                    match old.num_hours() {
                        h if h < 48 => format!("{h} h"),
                        h => format!("{} days", h / 24),
                    }
                ));
                let ends = k.run + chrono::Duration::hours(i64::from(m.max_lead(k.run)));
                if ends < now + chrono::Duration::hours(self.span.hours()) {
                    ui.weak(format!("\u{b7} ends {}", hour(ends, tz)));
                }
            }
            match status {
                Some(LineStatus::Loading) => {
                    ui.spinner();
                    let (got, of) = line.map_or((0, 0), |l| (l.got, l.expected));
                    if of > 0 {
                        ui.weak(format!("{got} of {of} hours"));
                    }
                    stop = button(ui, &format!("Stop {}", m.label()));
                }
                Some(LineStatus::NotOffered(why)) => {
                    ui.weak(format!("not available: {why}"));
                }
                Some(LineStatus::Failed(e)) => {
                    let kept = read.map_or_else(String::new, |t| {
                        format!(" Showing what was read {}.", ago(now - t))
                    });
                    ui.colored_label(BAD, format!("failed: {e}.{kept}").replace("..", "."));
                    again = button(ui, &format!("Retry {}", m.label()));
                    if matches!(way, Way::Small(_)) {
                        let text = format!("Read whole {} fields\n{}", m.label(), whole());
                        fields = button(ui, &text);
                    }
                }
                Some(LineStatus::Done) if key.is_none() => {
                    let why = line
                        .and_then(|l| l.why.as_deref())
                        .map(|w| format!(": {w}"));
                    let why = why.unwrap_or_default();
                    ui.weak(format!("no values for these hours{why}"));
                    again = gaps > 0 && button(ui, &format!("Retry {}", m.label()));
                }
                Some(LineStatus::Done) if gaps > 0 => {
                    let s = if gaps == 1 { "hour" } else { "hours" };
                    let why = line
                        .and_then(|l| l.why.as_deref())
                        .map(|w| format!(": {w}"));
                    let why = why.unwrap_or_default();
                    ui.colored_label(WARN, format!("{gaps} {s} missing{why}"));
                    again = button(ui, &format!("Retry {}", m.label()));
                }
                None if self.waiting.contains(m.id()) => {
                    ui.weak("not loaded");
                    again = button(ui, &format!("Load {} on mobile data", m.label()));
                }
                None if asks => {
                    ui.weak("only comes as whole fields");
                    fields = button(ui, &format!("Read {}\n{}", m.label(), whole()));
                }
                _ => {}
            }
        });
        if fields {
            self.read_whole(m);
            ui.ctx().request_repaint();
        }
        if again {
            self.retry(m);
            ui.ctx().request_repaint();
        }
        if stop {
            self.absorb();
            // Its row keeps what came; the others go on.
            self.lines
                .insert(m, Line::settled(LineStatus::Failed("stopped".into())));
        }
    }

    /// One model's whole inventory, searchable; a click graphs that field for every ticked model.
    fn field_picker(&mut self, ui: &mut egui::Ui) {
        use crate::app::model_field::InventoryState;
        let p = &mut self.picker;
        ui.group(|ui| {
            crate::ui::forecast_window::touch_rows(ui);
            ui.horizontal_wrapped(|ui| {
                ui.label("From");
                let current = p.model.map_or("a model", |m| m.label());
                egui::ComboBox::from_id_salt("point_models_picker_model")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for m in ALL.into_iter().filter(|m| m.has_inventory()) {
                            ui.selectable_value(&mut p.model, Some(m), m.label());
                        }
                    });
            });
            ui.add(
                egui::TextEdit::singleline(&mut p.search)
                    .hint_text("Search: temperature, 700, helicity\u{2026}"),
            );
            let fields = match (&p.state, p.model) {
                (Some((m, InventoryState::Ready { fields, run, .. })), Some(want))
                    if *m == want =>
                {
                    ui.weak(format!(
                        "{} {} run: {} fields with vetted units",
                        m.label(),
                        run.format("%d %HZ"),
                        fields.iter().filter(|f| f.supported()).count()
                    ));
                    fields
                }
                (Some((_, InventoryState::Failed(e))), _) => {
                    ui.colored_label(egui::Color32::from_rgb(230, 120, 80), e);
                    return;
                }
                _ => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Reading the inventory\u{2026}");
                    });
                    return;
                }
            };
            let needle = p.search.trim().to_lowercase();
            let mut chosen = None;
            egui::ScrollArea::vertical()
                .id_salt("point_models_picker")
                .max_height(200.0)
                .show(ui, |ui| {
                    let winds = wxdata::model_inventory::vector_pairs(fields);
                    for (u, _) in winds {
                        let Some(kind) = u.entry.timing.kind() else {
                            continue;
                        };
                        let product = Product::Field {
                            var: u.entry.var.clone(),
                            level: u.entry.level_text.clone(),
                            kind,
                            vector: true,
                        };
                        let label = product.label();
                        if (needle.is_empty() || label.to_lowercase().contains(&needle))
                            && ui
                                .selectable_label(self.product == product, &label)
                                .clicked()
                        {
                            chosen = Some(product);
                        }
                    }
                    for f in fields.iter().filter(|f| f.supported()) {
                        let Some(kind) = f.entry.timing.kind() else {
                            continue;
                        };
                        if f.quantity.and_then(|q| q.component).is_some() {
                            continue;
                        }
                        let label = f.label();
                        if !needle.is_empty() && !label.to_lowercase().contains(&needle) {
                            continue;
                        }
                        let product = Product::Field {
                            var: f.entry.var.clone(),
                            level: f.entry.level_text.clone(),
                            kind,
                            vector: false,
                        };
                        if ui
                            .selectable_label(self.product == product, label)
                            .clicked()
                        {
                            chosen = Some(product);
                        }
                    }
                });
            if let Some(product) = chosen {
                self.product = product;
                self.changed = true;
            }
        });
    }
}

/// With its date: ten days hold two of most weekdays.
pub(super) fn hour(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> String {
    let day = t
        .with_timezone(&tz.unwrap_or(wxdata::tz::Tz::UTC))
        .format("%a %b %-d,");
    format!("{day} {}", card_time(t, tz))
}

/// The same values in rows of hours. A tap on an hour moves the cursor there.
fn table(
    ui: &mut egui::Ui,
    lines: &[(PointModel, Series)],
    hours: &BTreeSet<DateTime<Utc>>,
    cursor: DateTime<Utc>,
    unit: &str,
    decimals: usize,
    tz: Option<wxdata::tz::Tz>,
) -> Option<DateTime<Utc>> {
    let mut picked = None;
    let scrolled = egui::ScrollArea::horizontal()
        .id_salt("point_models_table")
        .show(ui, |ui| {
            egui::Grid::new("point_models_grid")
                .striped(true)
                .num_columns(lines.len() + 1)
                .show(ui, |ui| {
                    ui.weak(unit);
                    for (m, _) in lines {
                        ui.label(RichText::new(m.label()).color(model_color(*m)));
                    }
                    ui.end_row();
                    for t in hours {
                        touch_rows(ui);
                        if ui.selectable_label(*t == cursor, hour(*t, tz)).clicked() {
                            picked = Some(*t);
                        }
                        for (_, points) in lines {
                            match self::at(points, *t) {
                                At::Value(v) => {
                                    ui.label(format!("{v:.decimals$}"));
                                }
                                At::Gap => {
                                    ui.colored_label(WARN, "missing");
                                }
                                At::Near(..) | At::None => {
                                    ui.weak("\u{2014}");
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    page::pass_on_vertical(
        ui,
        egui::Rect::from_min_size(
            scrolled.inner_rect.min,
            egui::vec2(scrolled.inner_rect.width(), scrolled.content_size.y),
        ),
    );
    ui.weak("\u{2014} the model has no such hour, or it was not read");
    picked
}

#[cfg(test)]
mod tests;
