//! How a place's forecast changed from one run of a model to the next, over the hours ahead: from
//! the runs held here, or the run before read when it is asked for.
use super::*;
use crate::ui::forecast_window::{self as page, button, card_time, touch_rows};
use egui::RichText;

/// Hours ahead that are compared.
const AHEAD: i64 = 6;
const OLD: egui::Color32 = egui::Color32::from_gray(165);

#[derive(Default)]
pub(super) struct History {
    model: Option<PointModel>,
    /// The older run, where the user picked one.
    older: Option<DateTime<Utc>>,
    /// To be read next.
    pub ask: Option<Ask>,
    key: Option<SetKey>,
    pub reading: Option<Line>,
    /// What the last reading ran into.
    trouble: Option<String>,
    sure: bool,
    /// The user wants this place's forecasts kept, or no longer.
    pub keep: Option<bool>,
}

impl History {
    pub fn stop(&mut self) {
        *self = History::default();
    }
}

/// One run's value at an hour, or why it has none.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Cell {
    Value(f32),
    None(&'static str),
}

impl Cell {
    fn value(&self) -> Option<f32> {
        match self {
            Cell::Value(v) => Some(*v),
            Cell::None(_) => None,
        }
    }
}

/// What a run says at `t`. A total since the run began is only comparable as what fell in the hour
/// before `t`: two runs' totals start at different times.
pub(super) fn cell(
    leads: &BTreeMap<u16, Option<f32>>,
    model: PointModel,
    run: DateTime<Utc>,
    t: DateTime<Utc>,
    total: bool,
) -> Cell {
    let Ok(lead) = u16::try_from((t - run).num_hours()) else {
        return Cell::None("before this run");
    };
    if lead > model.max_lead(run) {
        return Cell::None("after this run ends");
    }
    let at = |lead: u16| match leads.get(&lead) {
        Some(Some(v)) => Cell::Value(*v),
        Some(None) => Cell::None("not published"),
        None => Cell::None("not read"),
    };
    if !total {
        return at(lead);
    }
    match (at(lead), lead) {
        (_, 0) => Cell::None("before this run"),
        (Cell::Value(v), 1) => Cell::Value(v),
        (Cell::Value(v), _) => match at(lead - 1) {
            // Rounding in the file can take a hundredth away.
            Cell::Value(before) if v - before > -0.1 => Cell::Value((v - before).max(0.0)),
            Cell::Value(_) => Cell::None("the total went down"),
            Cell::None(_) => Cell::None("needs the hour before"),
        },
        (none, _) => none,
    }
}

/// The run before `run`.
pub(super) fn before(m: PointModel, run: DateTime<Utc>) -> DateTime<Utc> {
    let hours = match m {
        PointModel::Regional(r) => i64::from(r.cycle_hours()),
        PointModel::Global(GlobalModel::Gdps) => 12,
        PointModel::Global(_) => 6,
    };
    run - chrono::Duration::hours(hours)
}

/// "up 3", "down 0.4" or "the same", at the places the values are shown to.
fn change(old: f32, new: f32, decimals: usize) -> String {
    let d = new - old;
    let size = format!("{:.decimals$}", d.abs());
    if size.trim_matches(['0', '.']).is_empty() {
        return "the same".into();
    }
    format!("{} {size}", if d > 0.0 { "up" } else { "down" })
}

impl PointModels {
    pub(super) fn absorb_history(&mut self) {
        let h = &mut self.history;
        let (Some(line), Some(key)) = (&mut h.reading, &h.key) else {
            return;
        };
        line.drain();
        for (run, i) in line.listed.drain(..) {
            self.runs.put((key.model, run), i);
        }
        let Some(run) = line.run else {
            if let LineStatus::Failed(e) | LineStatus::NotOffered(e) = &line.status {
                h.trouble = Some(e.clone());
                h.reading = None;
            }
            return;
        };
        if !line.points.is_empty() {
            self.cache.seen_older(
                key.clone(),
                line.named.clone(),
                super::super::point_forecast::clock(),
            );
        }
        for (t, v) in std::mem::take(&mut line.points) {
            if let Ok(lead) = u16::try_from((t - run).num_hours()) {
                self.cache.put(key, lead, v);
            }
        }
        match &line.status {
            LineStatus::Loading => return,
            LineStatus::Failed(e) | LineStatus::NotOffered(e) => h.trouble = Some(e.clone()),
            LineStatus::Done => h.trouble = line.why.take(),
        }
        h.reading = None;
        self.cache.save();
    }

    /// Which hours of `key` the comparison wants and does not hold.
    fn wants(&self, key: &SetKey, now: DateTime<Utc>, total: bool) -> usize {
        let from = now - chrono::Duration::hours(if total { 2 } else { 1 });
        let to = now + chrono::Duration::hours(AHEAD);
        let held = self.cache.get(key);
        let leads = key.model.leads(key.run, from, to, 1);
        let held = |l: &u16| held.is_some_and(|s| s.leads.get(l).is_some_and(Option::is_some));
        leads.iter().filter(|l| !held(l)).count()
    }

    /// The section under the comparison.
    pub(super) fn history(
        &mut self,
        ui: &mut egui::Ui,
        at: (f64, f64),
        tz: Option<wxdata::tz::Tz>,
        now: DateTime<Utc>,
        (unit, decimals, convert): (&str, usize, &dyn Fn(f32) -> f32),
    ) {
        let Some((cell_id, _)) = self.key else { return };
        let runs = self.cache.held(cell_id);
        if runs == 0 && self.history.reading.is_none() {
            return;
        }
        touch_rows(ui);
        egui::CollapsingHeader::new("How the forecast changed")
            .id_salt("point_models_history")
            .show(ui, |ui| {
                self.compare(ui, at, tz, now, (unit, decimals, convert));
                ui.add_space(6.0);
                self.upkeep(ui, cell_id, runs);
            });
    }

    fn compare(
        &mut self,
        ui: &mut egui::Ui,
        at: (f64, f64),
        tz: Option<wxdata::tz::Tz>,
        now: DateTime<Utc>,
        (unit, decimals, convert): (&str, usize, &dyn Fn(f32) -> f32),
    ) {
        let shown = self.models.clone();
        let held: Vec<(PointModel, SetKey)> = shown
            .into_iter()
            .filter_map(|m| Some((m, self.shown_key(m)?)))
            .collect();
        let Some(first) = held.first().map(|h| h.0) else {
            ui.weak("Nothing of this product is held here. Show the next 6 hours first.");
            return;
        };
        let m = self
            .history
            .model
            .filter(|m| held.iter().any(|h| h.0 == *m))
            .unwrap_or(first);
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            for (x, _) in &held {
                let text = RichText::new(x.label()).color(model_color(*x));
                if ui.selectable_label(*x == m, text).clicked() && *x != m {
                    self.history = History {
                        model: Some(*x),
                        ..Default::default()
                    };
                }
            }
        });
        let Some(new) = held.into_iter().find(|h| h.0 == m).map(|h| h.1) else {
            return;
        };
        let total = matches!(product_kind(&new.product), TimingKind::SinceRun(_));
        let others: Vec<DateTime<Utc>> = self
            .cache
            .runs(new.cell, m, &new.product, new.small)
            .iter()
            .map(|(r, _)| *r)
            .filter(|r| *r < new.run)
            .collect();
        let prior = before(m, new.run);
        let mut run = self
            .history
            .older
            .filter(|r| others.contains(r) || *r == prior)
            .or(others.first().copied())
            .unwrap_or(prior);
        let name = |r: DateTime<Utc>| r.format("%a %HZ").to_string();
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            ui.label(format!("{} run compared with", name(new.run)));
            let was = run;
            egui::ComboBox::from_id_salt("point_models_older")
                .selected_text(name(run))
                .show_ui(ui, |ui| {
                    touch_rows(ui);
                    if !others.contains(&prior) {
                        let text = format!("{} (not read)", name(prior));
                        ui.selectable_value(&mut run, prior, text);
                    }
                    for r in &others {
                        ui.selectable_value(&mut run, *r, name(*r));
                    }
                });
            if run != was {
                (self.history.older, self.history.trouble) = (Some(run), None);
            }
        });
        let old = SetKey { run, ..new.clone() };
        self.read_older(ui, &old, &new, at, now, total);
        let hours: Vec<DateTime<Utc>> = {
            let start = now.timestamp().div_euclid(3600) * 3600;
            (0..=AHEAD)
                .filter_map(|h| DateTime::from_timestamp(start + h * 3600, 0))
                .filter(|t| m.publishes(u16::try_from((*t - new.run).num_hours()).unwrap_or(0)))
                .collect()
        };
        let none = BTreeMap::new();
        let leads = |k: &SetKey| self.cache.get(k).map_or(&none, |s| &s.leads);
        let line = |k: &SetKey| -> Vec<Cell> {
            hours
                .iter()
                .map(|t| match cell(leads(k), m, k.run, *t, total) {
                    Cell::Value(v) => Cell::Value(convert(v)),
                    none => none,
                })
                .collect()
        };
        let (a, b) = (line(&old), line(&new));
        if total {
            ui.weak(format!(
                "Totals since {} and since {} cover different times, so this is what falls in the \
                 hour before each time.",
                name(old.run),
                name(new.run)
            ));
        }
        if a.iter().all(|c| c.value().is_none()) {
            return;
        }
        let near = |t: DateTime<Utc>| {
            hours
                .iter()
                .copied()
                .min_by_key(|h| (*h - t).num_seconds().abs())
                .unwrap_or(t)
        };
        let cursor = near(self.cursor.unwrap_or(now));
        let series = |c: &[Cell]| -> Series {
            let v = c.iter().map(Cell::value);
            hours.iter().copied().zip(v).collect()
        };
        let (sa, sb) = (series(&a), series(&b));
        let lines = [
            page::ChartLine {
                label: "Older run",
                color: OLD,
                points: &sa,
            },
            page::ChartLine {
                label: "Newer run",
                color: model_color(m),
                points: &sb,
            },
        ];
        let (over, set) = ui
            .push_id("history", |ui| {
                page::paint_lines(ui, &lines, unit, decimals, tz, now, cursor)
            })
            .inner;
        if let Some(t) = set {
            self.cursor = Some(near(t));
        }
        let cursor = over.map_or(cursor, near);
        let row = hours.iter().position(|h| *h == cursor).unwrap_or(0);
        let say = |c: &Cell| match c {
            Cell::Value(v) => format!("{v:.decimals$} {unit}"),
            Cell::None(why) => (*why).to_owned(),
        };
        let words = match (&a[row], &b[row]) {
            (Cell::Value(x), Cell::Value(y)) => format!(
                "{}: {}, was {}, {}",
                card_time(cursor, tz),
                say(&b[row]),
                say(&a[row]),
                change(*x, *y, decimals)
            ),
            _ => format!(
                "{}: {}; earlier run: {}",
                card_time(cursor, tz),
                say(&b[row]),
                say(&a[row])
            ),
        };
        ui.strong(words);
        self.rows(ui, &hours, (&a, &b), (old.run, new.run), row, decimals, tz);
        let ages: Vec<String> = [&old, &new]
            .iter()
            .filter_map(|k| Some((k.run, self.cache.get(k)?.read)))
            .map(|(r, read)| format!("{} read {}", name(r), section::ago(now - read)))
            .collect();
        ui.weak(format!("{}. Kept on this device.", ages.join(", ")));
    }

    /// The hours as a table; a tap on one moves the cursor there.
    #[allow(clippy::too_many_arguments)]
    fn rows(
        &mut self,
        ui: &mut egui::Ui,
        hours: &[DateTime<Utc>],
        (a, b): (&[Cell], &[Cell]),
        (old, new): (DateTime<Utc>, DateTime<Utc>),
        on: usize,
        decimals: usize,
        tz: Option<wxdata::tz::Tz>,
    ) {
        egui::Grid::new("point_models_history_grid")
            .striped(true)
            .num_columns(4)
            .show(ui, |ui| {
                ui.label("");
                ui.weak(old.format("%HZ").to_string());
                ui.weak(new.format("%HZ").to_string());
                ui.weak("Change");
                ui.end_row();
                for (i, t) in hours.iter().enumerate() {
                    touch_rows(ui);
                    if ui.selectable_label(i == on, card_time(*t, tz)).clicked() {
                        self.cursor = Some(*t);
                    }
                    for c in [&a[i], &b[i]] {
                        match c {
                            Cell::Value(v) => ui.label(format!("{v:.decimals$}")),
                            Cell::None(why) => ui.weak(*why),
                        };
                    }
                    match (a[i].value(), b[i].value()) {
                        (Some(x), Some(y)) => ui.label(change(x, y, decimals)),
                        _ => ui.weak("\u{2014}"),
                    };
                    ui.end_row();
                }
            });
    }

    /// The older run's hours that are not here, read on request.
    fn read_older(
        &mut self,
        ui: &mut egui::Ui,
        old: &SetKey,
        new: &SetKey,
        at: (f64, f64),
        now: DateTime<Utc>,
        total: bool,
    ) {
        let n = self.wants(old, now, total);
        if let Some(line) = &self.history.reading {
            let (got, of) = (line.got, line.expected);
            ui.horizontal_wrapped(|ui| {
                touch_rows(ui);
                ui.spinner();
                ui.label(format!("{got} of {of} hours"));
                if button(ui, "Stop reading") {
                    self.absorb_history();
                    self.history.reading = None;
                }
            });
            return;
        }
        if let Some(why) = &self.history.trouble {
            ui.colored_label(section::WARN, format!("Some hours are missing: {why}."));
        }
        if n == 0 {
            return;
        }
        let size = self
            .sizes
            .get(&size_name(old.model, &old.product, old.small))
            .copied()
            .or_else(|| section::measured(old.model, &old.product, old.small));
        let size = size.map_or("size not known yet".to_owned(), |b| {
            format!("about {}", section::size_text(n as u64 * u64::from(b)))
        });
        let over = if self.metered { " on mobile data" } else { "" };
        let hours = if n == 1 { "hour" } else { "hours" };
        let text = format!(
            "Read {n} {hours} of the {} run\n{size}{over}",
            old.run.format("%HZ")
        );
        if !button(ui, &text) {
            return;
        }
        let from = now - chrono::Duration::hours(if total { 2 } else { 1 });
        let known = self.cache.get(new).and_then(|s| s.resolved.clone());
        let have = self.cache.get(old).map(|s| {
            let some = s.leads.iter().filter(|(_, v)| v.is_some());
            (old.run, some.map(|(l, _)| *l).collect())
        });
        self.history.trouble = None;
        self.history.older = Some(old.run);
        self.history.key = Some(old.clone());
        self.history.ask = Some(Ask {
            model: old.model,
            product: old.product.clone(),
            small: old.model.cut().filter(|_| old.small),
            at,
            window: (from, now + chrono::Duration::hours(AHEAD)),
            step: 1,
            first: from,
            known: Some((old.run, known)),
            now,
            picked: Some(old.run),
            listed: self.runs.of(old.model),
            have: have.into_iter().collect(),
        });
        ui.ctx().request_repaint();
    }

    /// Keeping the place, and forgetting it.
    fn upkeep(&mut self, ui: &mut egui::Ui, id: (i32, i32), runs: usize) {
        let own = self.cache.is_saved(id);
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            ui.weak(format!(
                "{runs} model {} held for this place, for {} days at most.",
                if runs == 1 { "run is" } else { "runs are" },
                if own {
                    cache::SAVED_AGE_H / 24
                } else {
                    cache::MAX_AGE_H / 24
                },
            ));
        });
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            let kept = |p: &&(f64, f64)| super::super::point_forecast::point_key(p.0, p.1) == id;
            if !own && button(ui, "Keep this place's forecasts longer") {
                self.history.keep = Some(true);
            } else if self.kept.iter().find(kept).is_some() && button(ui, "Stop keeping this place")
            {
                self.history.keep = Some(false);
            }
            if !self.history.sure {
                self.history.sure = button(ui, "Remove this history");
                return;
            }
            if button(ui, &format!("Remove {runs}")) {
                self.halt();
                self.history.stop();
                self.cache.remove(id);
                self.cache.save();
            }
            if button(ui, "Keep") {
                self.history.sure = false;
            }
        });
        let others: Vec<(f64, f64)> = self
            .kept
            .iter()
            .copied()
            .filter(|p| super::super::point_forecast::point_key(p.0, p.1) != id)
            .collect();
        if !others.is_empty() {
            ui.weak("Forecasts are kept for these places too:");
            ui.horizontal_wrapped(|ui| {
                touch_rows(ui);
                for (lon, lat) in others {
                    if button(ui, &place_text(lon, lat)) {
                        self.go = Some((lon, lat));
                        ui.ctx().request_repaint();
                    }
                }
            });
        }
    }
}

/// "35.18° N, 97.44° W".
fn place_text(lon: f64, lat: f64) -> String {
    let (ns, ew) = (
        if lat < 0.0 { 'S' } else { 'N' },
        if lon < 0.0 { 'W' } else { 'E' },
    );
    format!("{:.2}\u{b0} {ns}, {:.2}\u{b0} {ew}", lat.abs(), lon.abs())
}

fn product_kind(p: &Product) -> TimingKind {
    match p {
        Product::Quick(q) => q.spec().kind,
        Product::Field { kind, .. } => *kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HRRR: PointModel = PointModel::Regional(Regional::Hrrr);

    fn t(h: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_791_763_200 + h * 3600, 0).unwrap()
    }

    #[test]
    fn an_hour_without_a_value_says_why() {
        let leads = BTreeMap::from([(1, Some(10.0)), (2, None)]);
        let at = |h| cell(&leads, HRRR, t(0), t(h), false);
        assert_eq!(at(1), Cell::Value(10.0));
        assert_eq!(at(2), Cell::None("not published"));
        assert_eq!(at(3), Cell::None("not read"));
        assert_eq!(at(-1), Cell::None("before this run"));
        assert_eq!(at(60), Cell::None("after this run ends"));
    }

    /// Two runs' totals are compared as what falls in an hour, which needs both of its ends.
    #[test]
    fn totals_become_hours() {
        let leads = BTreeMap::from([
            (1, Some(0.5)),
            (2, Some(2.0)),
            (3, Some(1.98)),
            (5, Some(9.0)),
        ]);
        let at = |h| cell(&leads, HRRR, t(0), t(h), true);
        assert_eq!(at(1), Cell::Value(0.5));
        assert_eq!(at(2), Cell::Value(1.5));
        assert_eq!(at(3), Cell::Value(0.0));
        assert_eq!(at(5), Cell::None("needs the hour before"));
        assert_eq!(at(0), Cell::None("before this run"));
    }

    #[test]
    fn a_change_is_said_at_the_places_shown() {
        assert_eq!(change(70.0, 73.2, 0), "up 3");
        assert_eq!(change(1.0, 0.75, 2), "down 0.25");
        assert_eq!(change(70.0, 70.3, 0), "the same");
    }
}
