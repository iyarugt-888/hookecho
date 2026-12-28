//! Which runs of the HRRR, RAP and GFS are out, and for which hours: from the public buckets'
//! own listings, read when a model is read or when the user asks. The run read is the newest that
//! has the hours asked for, or the one the user picked, and never another in its place.
use super::*;
use crate::ui::forecast_window::{button, touch_rows};
use egui::RichText;
use wxdata::run_inventory::{files_out, Files, Published};

/// Runs whose listing is kept.
const KEPT: usize = 40;
/// Runs looked at to find one with the hours asked for.
const LOOKED_AT: usize = 4;
/// Listings asked for at once.
const LISTED_AT_ONCE: usize = 2;
/// Bytes of one run's listing, the most of the three.
pub(super) const LISTING_BYTES: u64 = 5_000;

/// What a listing said of a run, in hours after its start.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::app) struct Inventory {
    asked: BTreeSet<u16>,
    out: BTreeSet<u16>,
    pub at: DateTime<Utc>,
    /// The listing gave no answer.
    failed: Option<String>,
}

/// What is known of one hour of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Hour {
    Out,
    /// Not there, and the run is still coming out.
    Pending,
    /// Not there, though later hours are or the run should be done.
    Absent,
    /// Nobody asked the listing about it, or it did not answer.
    Unlisted,
}

impl Inventory {
    pub fn listed(p: Published, at: DateTime<Utc>) -> Self {
        let hours = |s: BTreeSet<u16>| s.into_iter().map(|m| m / 60).collect();
        Inventory {
            asked: hours(p.asked),
            out: hours(p.there),
            at,
            failed: None,
        }
    }

    pub fn failed(why: String, at: DateTime<Utc>) -> Self {
        Inventory {
            at,
            failed: Some(why),
            ..Default::default()
        }
    }

    pub fn hour(&self, m: PointModel, run: DateTime<Utc>, lead: u16) -> Hour {
        if self.out.contains(&lead) {
            Hour::Out
        } else if !self.asked.contains(&lead) {
            Hour::Unlisted
        } else if self.out.range(lead..).next().is_none() && self.at - run < done_after(m) {
            Hour::Pending
        } else {
            Hour::Absent
        }
    }

    /// Whether it still says how things are at `now`, for `leads`.
    fn holds(&self, leads: &[u16], now: DateTime<Utc>) -> bool {
        let age = now - self.at;
        if self.failed.is_some() {
            return age < chrono::Duration::seconds(30);
        }
        leads.iter().all(|l| self.asked.contains(l))
            && (age < chrono::Duration::minutes(2) || self.asked == self.out)
    }

    /// In a few words, with the gaps by their hours.
    fn says(&self, m: PointModel, run: DateTime<Utc>) -> String {
        if let Some(why) = &self.failed {
            return format!("could not check ({why})");
        }
        let Some(last) = self.out.last() else {
            return match self.asked.first().map(|l| self.hour(m, run, *l)) {
                Some(Hour::Pending) => "not out yet".into(),
                Some(Hour::Absent) => "not published".into(),
                _ => "not checked".into(),
            };
        };
        let missing: Vec<u16> = self
            .asked
            .iter()
            .copied()
            .filter(|l| l < last && !self.out.contains(l))
            .collect();
        let first = self.out.first().unwrap_or(last);
        let more = self.asked.iter().any(|l| l > last);
        // Of a long run only the hours wanted are asked about.
        let whole = self.asked.contains(&0) && self.asked.len() > 12;
        let mut s = match (whole, more && self.at - run < done_after(m)) {
            (true, false) => format!("out to F+{last}h"),
            (true, true) => format!("out so far to F+{last}h"),
            (false, _) => format!("F+{first}h to F+{last}h are out, the rest not checked"),
        };
        if !missing.is_empty() {
            s += &format!("; {} missing", leads_text(&missing));
        }
        s
    }
}

/// How long after its start a run that is not all there is called incomplete rather than late.
fn done_after(m: PointModel) -> chrono::Duration {
    chrono::Duration::hours(match m {
        PointModel::Global(_) => 8,
        PointModel::Regional(_) => 4,
    })
}

/// "F+3h, F+5h to F+7h".
fn leads_text(leads: &[u16]) -> String {
    let mut spans: Vec<(u16, u16)> = Vec::new();
    for l in leads {
        match spans.last_mut() {
            Some((_, to)) if *to + 1 == *l => *to = *l,
            _ => spans.push((*l, *l)),
        }
    }
    let more = spans.len().saturating_sub(3);
    let mut s: Vec<String> = spans
        .iter()
        .take(3)
        .map(|(a, b)| match b - a {
            0 => format!("F+{a}h"),
            _ => format!("F+{a}h to F+{b}h"),
        })
        .collect();
    if more > 0 {
        s.push(format!("{more} more"));
    }
    s.join(", ")
}

type Key = (PointModel, DateTime<Utc>);
type Listed = (Key, Inventory);
/// Runs to look up, with the hours wanted of each.
type Wanted = Vec<(DateTime<Utc>, Vec<u16>)>;

/// The listings held, and which run the user picked of each model.
#[derive(Default)]
pub(super) struct Runs {
    known: HashMap<Key, Inventory>,
    picked: HashMap<PointModel, DateTime<Utc>>,
    /// The model whose runs are on show.
    model: Option<PointModel>,
    checking: Option<(PointModel, std::sync::mpsc::Receiver<Listed>, Stop)>,
    ask: Option<(PointModel, Wanted)>,
}

impl Runs {
    /// The page closed: the listings stay for the next time.
    pub fn stop(&mut self) {
        (self.checking, self.ask) = (None, None);
        self.picked.clear();
    }

    pub fn picked(&self, m: PointModel) -> Option<DateTime<Utc>> {
        self.picked.get(&m).copied()
    }

    pub fn get(&self, m: PointModel, run: DateTime<Utc>) -> Option<&Inventory> {
        self.known.get(&(m, run))
    }

    pub fn put(&mut self, key: Key, new: Inventory) {
        // A listing that failed says nothing against what an earlier one said.
        let held = self.known.get(&key).is_some_and(|i| i.failed.is_none());
        if new.failed.is_some() && held {
            return;
        }
        self.known.insert(key, new);
        while self.known.len() > KEPT {
            let Some(oldest) = self.known.iter().min_by_key(|(_, i)| i.at).map(|(k, _)| *k) else {
                return;
            };
            self.known.remove(&oldest);
        }
    }

    /// Ask again of what was not all there, or gave no answer.
    pub fn forget_unsettled(&mut self, m: PointModel) {
        self.known
            .retain(|k, i| k.0 != m || (i.failed.is_none() && i.asked == i.out));
    }

    /// The listings of `m` held, for a reading to start from.
    pub fn of(&self, m: PointModel) -> HashMap<DateTime<Utc>, Inventory> {
        let own = self.known.iter().filter(|(k, _)| k.0 == m);
        own.map(|(k, i)| (k.1, i.clone())).collect()
    }

    fn drain(&mut self) {
        let mut done = false;
        let mut came = Vec::new();
        if let Some((_, rx, _)) = &self.checking {
            loop {
                match rx.try_recv() {
                    Ok(x) => came.push(x),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        done = true;
                        break;
                    }
                }
            }
        }
        for (k, i) in came {
            self.put(k, i);
        }
        if done {
            self.checking = None;
        }
    }

    /// Start looking up what was asked for.
    pub fn sync(
        &mut self,
        http: &reqwest::Client,
        spawner: &crate::rt::Spawner,
        ctx: &egui::Context,
        now: DateTime<Utc>,
    ) -> Option<Arc<wxdata::net::Tally>> {
        self.drain();
        let (m, runs) = self.ask.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let (stop, registration) = futures_util::future::AbortHandle::new_pair();
        self.checking = Some((m, rx, Stop(Some(stop))));
        let tally = Arc::<wxdata::net::Tally>::default();
        let (http, ctx) = (http.clone(), ctx.clone());
        let job = async move {
            use futures_util::StreamExt;
            let list = runs.into_iter().map(|(run, leads)| {
                let http = &http;
                async move { ((m, run), look(http, m, run, &leads, now).await) }
            });
            let mut list = futures_util::stream::iter(list).buffered(LISTED_AT_ONCE);
            while let Some(one) = list.next().await {
                if tx.send(one).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            drop(tx);
            ctx.request_repaint();
        };
        let job = wxdata::net::tallied(tally.clone(), job);
        spawner.spawn(async move {
            let _ = futures_util::future::Abortable::new(job, registration).await;
        });
        Some(tally)
    }
}

impl PointModel {
    /// Its files, where one short listing tells what is out.
    pub(super) fn listing(self) -> Option<Files> {
        self.cut()?;
        Some(match self {
            PointModel::Regional(m) => Files::Regional(m),
            PointModel::Global(g) => Files::Global(g),
        })
    }

    /// The runs that may be out or coming out at `now`, newest first.
    fn cycles(self, now: DateTime<Utc>) -> impl Iterator<Item = DateTime<Utc>> {
        let step = self.cut().map_or(6, Cut::cycle_hours) * 3600;
        let first = now.timestamp().div_euclid(step) * step;
        (0..).filter_map(move |n| DateTime::from_timestamp(first - n * step, 0))
    }

    /// What to ask a listing of `run`, for `wanted`: the whole run where that is little.
    fn asks(self, run: DateTime<Utc>, wanted: &[u16]) -> Vec<u16> {
        match self {
            PointModel::Regional(_) => (0..=self.max_lead(run)).collect(),
            PointModel::Global(_) => wanted.to_vec(),
        }
    }
}

async fn look(
    http: &reqwest::Client,
    m: PointModel,
    run: DateTime<Utc>,
    leads: &[u16],
    at: DateTime<Utc>,
) -> Inventory {
    let minutes: Vec<u16> = leads.iter().map(|l| l * 60).collect();
    let got = match m.listing() {
        Some(files) => files_out(http, files, run, &minutes).await,
        None => Err(anyhow::anyhow!("no listing")),
    };
    match got {
        Ok(p) => Inventory::listed(p, at),
        Err(e) => Inventory::failed(wxdata::forecast::reason(&e), at),
    }
}

/// What a reading knows of a model's runs, and tells as it learns more.
pub(super) struct Finder<'a> {
    pub http: &'a reqwest::Client,
    pub model: PointModel,
    pub held: HashMap<DateTime<Utc>, Inventory>,
    pub now: DateTime<Utc>,
}

impl Finder<'_> {
    /// The hours of `run` between two times that the model publishes.
    async fn listing(
        &mut self,
        run: DateTime<Utc>,
        wanted: &[u16],
        tell: &impl Fn(DateTime<Utc>, Inventory) -> bool,
    ) -> Inventory {
        let leads = self.model.asks(run, wanted);
        if let Some(i) = self.held.get(&run).filter(|i| i.holds(&leads, self.now)) {
            return i.clone();
        }
        let i = look(self.http, self.model, run, &leads, self.now).await;
        tell(run, i.clone());
        self.held.insert(run, i.clone());
        i
    }

    /// The run to read: `picked` whatever it has, or else the newest with every hour from `first`
    /// to `to`, or the most of them; the newest looked at where none has any. `None` where a listing
    /// gave no answer and the others do not settle it.
    pub async fn run(
        &mut self,
        picked: Option<DateTime<Utc>>,
        known: Option<DateTime<Utc>>,
        (first, to): (DateTime<Utc>, DateTime<Utc>),
        step: u16,
        tell: &impl Fn(DateTime<Utc>, Inventory) -> bool,
    ) -> Option<(DateTime<Utc>, Inventory)> {
        let m = self.model;
        if let Some(run) = picked {
            let i = self
                .listing(run, &m.leads(run, first, to, step), tell)
                .await;
            return Some((run, i));
        }
        let out = |run, i: &Inventory, leads: &[u16]| {
            let there = |l: &&u16| matches!(i.hour(m, run, **l), Hour::Out | Hour::Unlisted);
            leads.iter().filter(there).count()
        };
        // The run in hand is read further where it goes that far, rather than read twice.
        if let Some(run) = known.filter(|r| m.reaches(*r, (first, to))) {
            let leads = m.leads(run, first, to, step);
            let i = self.listing(run, &leads, tell).await;
            if i.failed.is_none() && out(run, &i, &leads) == leads.len() {
                return Some((run, i));
            }
        }
        let runs = candidates(m, self.now, to);
        let most = runs.iter().map(|r| m.leads(*r, first, to, step).len());
        let most = most.max().unwrap_or(0);
        let mut best: Option<(usize, DateTime<Utc>, Inventory)> = None;
        let (mut nothing, mut silent) = (None, false);
        for run in runs {
            let leads = m.leads(run, first, to, step);
            let i = self.listing(run, &leads, tell).await;
            if i.failed.is_some() {
                silent = true;
                continue;
            }
            let n = out(run, &i, &leads);
            let better = best
                .as_ref()
                .is_none_or(|(b, r, _)| n > *b || (n == *b && run > *r));
            if n == 0 {
                nothing = nothing.or(Some((run, i)));
            } else if better {
                best = Some((n, run, i));
            }
            if n == most {
                break;
            }
        }
        let best = best.map(|(_, run, i)| (run, i));
        best.or(nothing.filter(|_| !silent))
    }
}

/// Runs to look at for hours up to `to`: those that last longest towards it first, then the newest.
fn candidates(m: PointModel, now: DateTime<Utc>, to: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let delay = chrono::Duration::minutes(match m {
        PointModel::Global(_) => 210,
        PointModel::Regional(_) => 50,
    });
    let near = chrono::Duration::hours(24 + 2 * m.cut().map_or(6, Cut::cycle_hours));
    let mut runs: Vec<_> = m
        .cycles(now - delay)
        .take_while(|r| now - *r < near)
        .collect();
    let ends =
        |r: &DateTime<Utc>| (*r + chrono::Duration::hours(i64::from(m.max_lead(*r)))).min(to);
    runs.sort_by_key(|r| std::cmp::Reverse((ends(r), *r)));
    runs.truncate(LOOKED_AT);
    runs
}

/// Why hours of `run` are not read: one line, or nothing.
pub(super) fn not_read(
    i: &Inventory,
    m: PointModel,
    run: DateTime<Utc>,
    leads: &[u16],
) -> Option<String> {
    let of = |what: Hour| -> Vec<u16> {
        let own = leads.iter().copied();
        own.filter(|l| i.hour(m, run, *l) == what).collect()
    };
    let say = |l: Vec<u16>, what: &str| {
        (!l.is_empty()).then(|| {
            let is = if l.len() == 1 { "is" } else { "are" };
            format!("{} {is} {what}", leads_text(&l))
        })
    };
    let words = [
        say(of(Hour::Absent), "not published"),
        say(of(Hour::Pending), "not out yet"),
    ];
    let words: Vec<String> = words.into_iter().flatten().collect();
    (!words.is_empty()).then(|| words.join("; "))
}

impl PointModels {
    /// Read `m` from `run`, or from the newest that will do. What was on its way is let go.
    pub(super) fn pick_run(&mut self, m: PointModel, run: Option<DateTime<Utc>>) {
        self.absorb();
        match run {
            Some(run) => self.runs.picked.insert(m, run),
            None => self.runs.picked.remove(&m),
        };
        self.history.stop();
        self.lines.remove(&m);
        self.waiting.remove(m.id());
        self.forget_gaps(m);
        if self.metered && self.wanted.is_some() {
            self.waiting.insert(m.id());
        }
    }

    /// The runs of the models that list them, one model at a time.
    pub(super) fn run_picker(
        &mut self,
        ui: &mut egui::Ui,
        now: DateTime<Utc>,
        tz: Option<wxdata::tz::Tz>,
    ) {
        let ours: Vec<PointModel> = self
            .models
            .iter()
            .copied()
            .filter(|m| m.listing().is_some() && m.unreadable_here().is_none())
            .collect();
        let Some(first) = ours.first().copied() else {
            return;
        };
        let picked: Vec<String> = ours
            .iter()
            .filter_map(|m| {
                Some(format!(
                    "{} {}",
                    m.label(),
                    self.runs.picked(*m)?.format("%HZ")
                ))
            })
            .collect();
        let title = match picked.is_empty() {
            true => "Model runs: latest".to_owned(),
            false => format!("Model runs: {}", picked.join(", ")),
        };
        touch_rows(ui);
        egui::CollapsingHeader::new(title)
            .id_salt("point_models_runs")
            .show(ui, |ui| {
                let m = self
                    .runs
                    .model
                    .filter(|m| ours.contains(m))
                    .unwrap_or(first);
                if ours.len() > 1 {
                    ui.horizontal_wrapped(|ui| {
                        touch_rows(ui);
                        for x in &ours {
                            let text = RichText::new(x.label()).color(model_color(*x));
                            if ui.selectable_label(*x == m, text).clicked() {
                                self.runs.model = Some(*x);
                            }
                        }
                    });
                }
                self.runs_of(ui, m, now, tz);
            });
    }

    fn runs_of(
        &mut self,
        ui: &mut egui::Ui,
        m: PointModel,
        now: DateTime<Utc>,
        tz: Option<wxdata::tz::Tz>,
    ) {
        let span = self.wanted.unwrap_or(self.span);
        let (first, to) = (
            now - chrono::Duration::hours(1),
            now + chrono::Duration::hours(span.hours()),
        );
        let wants = |run| m.leads(run, first, to, span.step());
        let pick = self.runs.picked(m);
        let shown = self.shown_key(m).map(|k| k.run);
        let mut choose: Option<Option<DateTime<Utc>>> = None;
        let mut rows: Vec<DateTime<Utc>> = m.cycles(now).take(5).collect();
        rows.extend(pick.into_iter().chain(shown));
        rows.sort_by(|a, b| b.cmp(a));
        rows.dedup();
        // Not looked at yet, or some time ago: at once where that costs nothing to speak of.
        let ask: Wanted = rows
            .iter()
            .map(|r| (*r, m.asks(*r, &wants(*r))))
            .filter(|(r, l)| !self.runs.get(m, *r).is_some_and(|i| i.holds(l, now)))
            .collect();
        let never = rows.iter().any(|r| self.runs.get(m, *r).is_none());
        let busy = self.runs.checking.as_ref().is_some_and(|c| c.0 == m);
        let mut look = !busy && never && !self.metered;
        let wide = |ui: &mut egui::Ui, on: bool, text: String| {
            let b = egui::Button::selectable(on, text).wrap();
            ui.add(b.min_size(egui::vec2(
                ui.available_width(),
                ui.spacing().interact_size.y,
            )))
            .clicked()
        };
        touch_rows(ui);
        let latest = match (pick, shown) {
            (None, Some(r)) => format!("Latest with the hours shown\nNow {}", r.format("%a %HZ")),
            _ => "Latest with the hours shown".to_owned(),
        };
        if wide(ui, pick.is_none(), latest) && pick.is_some() {
            choose = Some(None);
        }
        for run in &rows {
            let said = match self.runs.get(m, *run) {
                Some(i) => i.says(m, *run),
                None if busy => "checking\u{2026}".into(),
                None => "not checked".into(),
            };
            let held = self.held_hours(m, *run);
            let held = match held {
                0 => String::new(),
                1 => "; 1 hour on this device".into(),
                n => format!("; {n} hours on this device"),
            };
            let local = match tz {
                Some(_) => format!(" ({})", section::hour(*run, tz)),
                None => String::new(),
            };
            let text = format!("{}{local}\n{said}{held}", run.format("%HZ %a %-d %b"));
            if wide(ui, pick == Some(*run), text) && pick != Some(*run) {
                choose = Some(Some(*run));
            }
        }
        if let Some(run) = shown {
            let hours = wants(run);
            let valid = |l: &u16| run + chrono::Duration::hours(i64::from(*l));
            if let (Some(a), Some(b)) = (hours.first(), hours.last()) {
                let time = |l: &u16| {
                    let t = valid(l);
                    format!("{} ({})", section::hour(t, tz), t.format("%HZ"))
                };
                let n = hours.iter().filter(|l| self.holds(m, run, **l)).count();
                ui.label(format!(
                    "{} {}, valid {} to {}: {n} of {} hours read.",
                    m.label(),
                    run.format("%HZ"),
                    time(a),
                    time(b),
                    hours.len()
                ));
            }
            let why = self.runs.get(m, run);
            if let Some(why) = why.and_then(|i| not_read(i, m, run, &hours)) {
                ui.colored_label(section::WARN, format!("{why}."));
            }
        }
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            if let Some(run) = shown {
                let before = history::before(m, run);
                let text = format!("Same hours from {}", before.format("%HZ"));
                if button(ui, &text) {
                    choose = Some(Some(before));
                }
            }
            let checked = rows.iter().filter_map(|r| Some(self.runs.get(m, *r)?.at));
            if busy {
                ui.spinner();
                ui.weak("Checking what is out\u{2026}");
            } else {
                if let Some(at) = checked.min() {
                    ui.weak(format!("Checked {}", section::ago(now - at)));
                }
                if !ask.is_empty() {
                    let over = if self.metered { " on mobile data" } else { "" };
                    let size = section::size_text(ask.len() as u64 * LISTING_BYTES);
                    look |= button(ui, &format!("Check what is out\nup to {size}{over}"));
                }
            }
        });
        if let Some(run) = choose {
            self.pick_run(m, run);
            ui.ctx().request_repaint();
        }
        if look && !ask.is_empty() {
            self.runs.ask = Some((m, ask));
            ui.ctx().request_repaint();
        }
    }

    fn held(&self, m: PointModel, run: DateTime<Utc>) -> Option<&cache::Set> {
        let (cell, product) = self.key.as_ref()?;
        self.cache.get(&SetKey {
            cell: *cell,
            model: m,
            product: product.clone(),
            run,
            small: self.small(m),
        })
    }

    fn held_hours(&self, m: PointModel, run: DateTime<Utc>) -> usize {
        self.held(m, run)
            .map_or(0, |s| s.leads.values().flatten().count())
    }

    fn holds(&self, m: PointModel, run: DateTime<Utc>, lead: u16) -> bool {
        self.held(m, run)
            .is_some_and(|s| s.leads.get(&lead).is_some_and(Option::is_some))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HRRR: PointModel = PointModel::Regional(Regional::Hrrr);
    const GFS: PointModel = PointModel::Global(GlobalModel::Gfs);

    fn t(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn inv(asked: std::ops::RangeInclusive<u16>, out: &[u16], at: &str) -> Inventory {
        Inventory {
            asked: asked.collect(),
            out: out.iter().copied().collect(),
            at: t(at),
            failed: None,
        }
    }

    #[test]
    fn an_hour_is_out_pending_absent_or_not_asked_about() {
        let run = t("2026-12-27T15:00:00Z");
        let i = inv(0..=18, &[0, 1, 2, 3, 4, 6, 12], "2026-12-27T16:10:00Z");
        let hour = |l| i.hour(HRRR, run, l);
        assert_eq!(hour(4), Hour::Out);
        assert_eq!(hour(5), Hour::Absent, "later ones are there");
        assert_eq!(hour(13), Hour::Pending);
        assert_eq!(hour(20), Hour::Unlisted);
        let said = "out so far to F+12h; F+5h, F+7h to F+11h missing";
        assert_eq!(i.says(HRRR, run), said);
        // Long after, what is not there is not coming.
        let late = inv(0..=18, &[0, 1], "2026-12-27T20:10:00Z");
        assert_eq!(late.hour(HRRR, run, 13), Hour::Absent);
        assert_eq!(late.says(HRRR, run), "out to F+1h");
        let words = not_read(&i, HRRR, run, &[4, 5, 13, 14]).unwrap();
        assert_eq!(
            words,
            "F+5h is not published; F+13h to F+14h are not out yet"
        );
        assert_eq!(not_read(&i, HRRR, run, &[1, 2]), None);
        let none = inv(0..=18, &[], "2026-12-27T15:10:00Z");
        assert_eq!(none.says(HRRR, run), "not out yet");
        let down = Inventory::failed("HTTP 503".into(), run);
        assert_eq!(down.hour(HRRR, run, 1), Hour::Unlisted);
        assert_eq!(down.says(HRRR, run), "could not check (HTTP 503)");
    }

    #[test]
    fn a_listing_is_asked_for_again_only_while_it_can_change() {
        let i = inv(0..=3, &[0, 1], "2026-12-27T16:10:00Z");
        assert!(i.holds(&[0, 3], t("2026-12-27T16:11:00Z")));
        assert!(!i.holds(&[0, 3], t("2026-12-27T16:13:00Z")));
        assert!(!i.holds(&[4], t("2026-12-27T16:11:00Z")), "not asked about");
        let done = inv(0..=1, &[0, 1], "2026-12-27T16:10:00Z");
        assert!(done.holds(&[0, 1], t("2026-12-28T16:10:00Z")));
    }

    #[test]
    fn long_runs_are_looked_at_first_for_long_spans() {
        let now = t("2026-12-27T17:30:00Z");
        let near = candidates(HRRR, now, now + chrono::Duration::hours(6));
        assert_eq!(near[0], t("2026-12-27T16:00:00Z"));
        assert_eq!(near.len(), LOOKED_AT);
        let far = candidates(HRRR, now, now + chrono::Duration::hours(48));
        assert_eq!(far[0], t("2026-12-27T12:00:00Z"));
        let gfs = candidates(GFS, now, now + chrono::Duration::hours(48));
        assert_eq!(gfs[0], t("2026-12-27T12:00:00Z"));
    }

    /// A run with its hour 12 and without the hours asked for is passed over; a picked run never.
    #[tokio::test]
    async fn the_run_is_the_newest_with_the_hours() {
        let now = t("2026-12-27T17:30:00Z");
        let run = |h: u32| t(&format!("2026-12-27T{h:02}:00:00Z"));
        let all: Vec<u16> = (0..=18).collect();
        let mut find = Finder {
            http: &reqwest::Client::new(),
            model: HRRR,
            held: HashMap::from([
                (run(16), inv(0..=18, &[0, 1, 2, 12], "2026-12-27T17:29:00Z")),
                (run(15), inv(0..=18, &all, "2026-12-27T17:29:00Z")),
            ]),
            now,
        };
        let span = (
            now - chrono::Duration::hours(1),
            now + chrono::Duration::hours(6),
        );
        let tell = |_, _| panic!("nothing is asked of the network");
        let got = find.run(None, None, span, 1, &tell).await.unwrap();
        assert_eq!(got.0, run(15));
        let got = find.run(Some(run(16)), None, span, 1, &tell).await.unwrap();
        assert_eq!(got.0, run(16));
        // One in hand is left when it lacks what is wanted now.
        let got = find.run(None, Some(run(16)), span, 1, &tell).await.unwrap();
        assert_eq!(got.0, run(15));
    }

    #[test]
    fn listings_kept_are_few_and_a_failure_takes_none_away() {
        let mut r = Runs::default();
        let run = t("2026-12-27T15:00:00Z");
        for h in 0..60 {
            let at = run + chrono::Duration::hours(h);
            let i = Inventory {
                at,
                ..inv(0..=1, &[0], "2026-12-27T15:00:00Z")
            };
            r.put((HRRR, at), i);
        }
        assert_eq!(r.known.len(), KEPT);
        let last = run + chrono::Duration::hours(59);
        r.put((HRRR, last), Inventory::failed("down".into(), last));
        assert!(r.get(HRRR, last).unwrap().failed.is_none());
    }
}
