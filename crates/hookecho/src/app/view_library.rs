//! Saved views in the app: what is on screen put into words, a view saved with its picture, and a
//! snapshot opened again at its own times. The page is `view_library_ui`; what is stored is
//! `crate::library`.

use super::observe::Sat;
use super::*;
use crate::library::{self, pictures, Back, CaseRef, Fact, Key, Snapshot, Sort, StormRef};
use crate::render::field_ramps::{ramp_for, FieldScale, RampScale};
use crate::render::FieldLayer as FL;
use std::collections::{HashMap, HashSet};

/// How long the map stands alone before its picture is taken, so that it is drawn to the edges.
const STAND_S: f64 = 0.5;
/// How long a reopened snapshot is given to load before what is missing counts as missing.
const LAND_S: f64 = 40.0;
/// Nothing but radar has a setting for this: older than it, a live layer is late.
const LATE_S: i64 = 20 * 60;
/// Further than this from the clock of a replay is worth saying.
const OFF_CLOCK_S: i64 = 10 * 60;
/// The longer side of a kept picture.
const PICTURE_PX: u32 = if cfg!(target_arch = "wasm32") {
    720
} else {
    1280
};

struct Shoot {
    id: String,
    since: f64,
    asked: bool,
    /// Its record is of the map as pictured, not of what a page left in sight.
    record: bool,
}

/// A snapshot just opened, checked until all of it is back or its time is up.
pub(crate) struct Returned {
    pub name: String,
    saved: Vec<Fact>,
    since: f64,
    checked: f64,
    /// Said beside the layers: a case that is not here.
    pub also: Option<String>,
    pub back: Vec<(Fact, Back)>,
    pub done: bool,
}

#[derive(Default)]
pub(crate) struct ViewLibrary {
    pub open: bool,
    pub(super) was_open: bool,
    /// The chrome as it was before the page covered it: that is what a view keeps.
    pub(super) chrome: Option<crate::workspace::Chrome>,
    pub(crate) page: super::view_library_ui::Page,
    started: bool,
    shoot: Option<Shoot>,
    pub(crate) returned: Option<Returned>,
}

impl ViewLibrary {
    /// The map stands alone for its picture.
    pub(crate) fn shooting(&self) -> bool {
        self.shoot.is_some()
    }
}

/// The user's own marks, off the map for a picture.
pub(crate) struct Private {
    markers: Vec<crate::settings::Marker>,
    zones: Vec<crate::settings::AlertPolygon>,
    here: Option<(f64, f64)>,
    peers: HashMap<String, crate::share::Peer>,
    track: crate::chaselog::Track,
    places: bool,
}

fn open_id() -> egui::Id {
    egui::Id::new("open-saved-views")
}

/// Open the page, from a menu that has no hold of the app.
pub(crate) fn show_saved_views(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(open_id(), true));
    ctx.request_repaint();
}

/// "22 min before the time on the clock".
fn off_clock(t: i64, clock: i64) -> Option<String> {
    let min = (t - clock).abs() / 60;
    let side = if t < clock { "before" } else { "after" };
    ((t - clock).abs() > OFF_CLOCK_S).then(|| format!("{min} min {side} the time on the clock"))
}

/// At most nine colours of a scale, its ends among them.
fn few(all: Vec<Key>) -> Vec<Key> {
    const MOST: usize = 9;
    if all.len() <= MOST {
        return all;
    }
    let n = all.len() - 1;
    let pick = |i: usize| all[i * n / (MOST - 1)].clone();
    (0..MOST).map(pick).collect()
}

fn number(v: f32) -> String {
    let places = if v.abs() >= 10.0 || v.fract().abs() < 0.05 {
        0
    } else if v.abs() >= 1.0 {
        1
    } else {
        2
    };
    format!("{v:.places$}")
}

fn table_keys(table: &ColorTable, factor: f32) -> Vec<Key> {
    let of = |s: &crate::colormap::PalStop| Key {
        rgb: [s.rgba[0], s.rgba[1], s.rgba[2]],
        says: number(s.value * factor),
    };
    few(table.stops.iter().map(of).collect())
}

/// `Some((units, legend))` for a layer with a scale of its own.
fn ramp_keys(layer: FL, unit: crate::settings::TempUnit) -> Option<(String, Vec<Key>)> {
    let r = ramp_for(layer)?;
    let (lo, hi, units) = r.legend_bounds(unit);
    let keys = match &r.scale {
        FieldScale::Categorical(c) => {
            let of = |&(_, rgb, says): &(u8, [u8; 3], &str)| Key {
                rgb,
                says: says.into(),
            };
            return Some((units.into(), c.iter().map(of).collect()));
        }
        FieldScale::Ramp { scale, stops, .. } => stops.iter().map(|&(t, rgb)| {
            let v = match scale {
                RampScale::Log if lo > 0.0 => lo * (hi / lo).powf(t),
                _ => lo + (hi - lo) * t,
            };
            Key {
                rgb,
                says: number(v),
            }
        }),
    };
    Some((units.into(), few(keys.collect())))
}

impl HookEchoApp {
    /// Every layer on screen in its source's own terms.
    pub(super) fn view_facts(&self) -> Vec<Fact> {
        let mut out = Vec::new();
        for idx in 0..self.views.len() {
            self.radar_fact(idx, &mut out);
            self.field_facts(idx, &mut out);
        }
        let pane = self.active;
        let clock = self.model_target_time(pane).map(|t| t.timestamp());
        if self.show_glm {
            let read = self.lightning_read();
            let late = read.as_ref().is_some_and(|c| self.lightning_late(c));
            out.push(Fact {
                pane,
                what: "Lightning flashes".into(),
                source: format!("GLM on {}", self.sat_name()),
                site: None,
                sort: Sort::Observed,
                time: read.as_ref().map(|c| c.from.timestamp()),
                to: read.as_ref().map(|c| c.to.timestamp()),
                run: None,
                units: String::new(),
                late: late.then(|| "stops short of the clock".into()),
                legend: Vec::new(),
            });
        }
        if self.filters.show_alerts {
            let (list, at) = self.warnings_beside_markers();
            let rects = placed_pane_rects(self.chrome_rect, self.views.len(), self.pane_layout);
            let size = rects
                .get(pane)
                .map_or(self.chrome_rect.size(), |r| r.size());
            let b = self.views[pane].camera.bounds((size.x, size.y));
            let mut kinds: Vec<(String, [u8; 3], usize)> = Vec::new();
            for f in list.unwrap_or_default() {
                let shown = f
                    .bbox()
                    .is_some_and(|w| w.0 <= b.2 && w.2 >= b.0 && w.1 <= b.3 && w.3 >= b.1);
                if !shown || f.kind != wxdata::overlay::FeatureKind::Warning {
                    continue;
                }
                match kinds.iter_mut().find(|k| k.0 == f.title) {
                    Some(k) => k.2 += 1,
                    None => {
                        let [r, g, b, _] = f.stroke;
                        kinds.push((f.title.clone(), [r, g, b], 1));
                    }
                }
            }
            out.push(Fact {
                pane,
                what: "Warnings in this view".into(),
                source: match clock {
                    Some(_) => "National Weather Service, as recorded",
                    None => "National Weather Service",
                }
                .into(),
                site: None,
                sort: Sort::Official,
                time: list.map(|_| at.timestamp()),
                to: None,
                run: None,
                units: library::COUNTS.into(),
                late: None,
                legend: kinds
                    .into_iter()
                    .map(|(title, rgb, n)| Key {
                        rgb,
                        says: format!("{title}: {n}"),
                    })
                    .collect(),
            });
        }
        out
    }

    fn radar_fact(&self, idx: usize, out: &mut Vec<Fact>) {
        let v = &self.views[idx];
        let Some(site) = v.site.as_ref().filter(|_| v.show_radar) else {
            return;
        };
        if self.imagery_only(idx) {
            return;
        }
        let time = v.displayed_radar_time();
        let clock = self.model_target_time(idx);
        let late = time.and_then(|t| match clock {
            Some(c) => off_clock(t.timestamp(), c.timestamp()),
            None => {
                let old = (Utc::now() - t).num_seconds();
                (old > self.radar_fresh_secs())
                    .then(|| format!("STALE: {} min old when saved", old / 60))
            }
        });
        let own = self.product_legend(idx);
        let worked = v.srv || v.column_max || v.clean_reflectivity || own.is_some();
        let (what, units, legend) = match own {
            Some((table, name, units)) => (name, units, table_keys(&table, 1.0)),
            None => {
                let (factor, units) = display_units(v.moment, &self.settings);
                let mut what = crate::products::name(v.moment, v.srv).to_string();
                if v.column_max && v.moment == Moment::Reflectivity {
                    what += ", column maximum";
                }
                let table = self.palettes.table(v.moment);
                (what, units.to_string(), table_keys(table, factor))
            }
        };
        let tilt = v.volume.as_ref().and_then(|vol| vol.elevations.get(v.tilt));
        out.push(Fact {
            pane: idx,
            what,
            source: match tilt {
                Some(deg) => format!("weather radar, {deg:.1}\u{b0} tilt"),
                None => "weather radar".into(),
            },
            site: Some(self.archive_name(site)),
            sort: if worked {
                Sort::Derived
            } else {
                Sort::Observed
            },
            time: time.map(|t| t.timestamp()),
            to: None,
            run: None,
            units,
            late,
            legend,
        });
    }

    fn field_facts(&self, idx: usize, out: &mut Vec<Fact>) {
        let clock = self.model_target_time(idx);
        let mut layers: Vec<FL> = FL::DRAW_ORDER.to_vec();
        layers.retain(|l| self.views[idx].fields_on.contains(l));
        for (_, l) in self.imagery_panes().into_iter().filter(|p| p.0 == idx) {
            if !layers.contains(&l) {
                layers.push(l);
            }
        }
        for layer in layers {
            let request = self.selected_model_request_for(idx, layer);
            let goes = goes_context::is_goes(layer);
            let state = match request {
                Some(r) => self.model_fields.get(&r).map(|slot| &slot.state),
                None => self.field_state_for(idx, layer),
            };
            let ready = request.is_none() || self.model_field_ready_for(idx, layer);
            let stamp = state.and_then(|s| s.stamp.as_ref()).filter(|_| ready);
            let sat = goes.then(|| self.sat_shown(idx, layer));
            let time = match &sat {
                Some(Sat::Shown(t)) => Some(*t),
                Some(_) => None,
                None => stamp.map(|s| s.valid_time),
            };
            let reflectivity = matches!(layer, FL::Mrms | FL::Mosaic | FL::Hrrr);
            let scale = if reflectivity {
                let table = self.palettes.table(Moment::Reflectivity);
                Some(("dBZ".to_string(), table_keys(table, 1.0)))
            } else {
                ramp_keys(layer, self.settings.temp_unit)
            };
            let (what, source, sort, scale) = match request {
                Some(r) => {
                    let all = r.description();
                    let source = all.split(" / ").next().unwrap_or_default().to_string();
                    let past = matches!(r, ModelRequest::Analysis(..)) || r.lead_min() == Some(0);
                    let sort = if past { Sort::Analysis } else { Sort::Forecast };
                    let pick = self.views[idx].models.field.as_ref();
                    let scale = match pick.filter(|_| layer == FL::ModelField) {
                        Some(p) => {
                            let p = p.pick();
                            let grid = state.and_then(|s| s.grid.as_ref());
                            let range = grid.and_then(model_field::field_range);
                            let keys = match range {
                                _ if p.minus.is_some() => Vec::new(),
                                _ if p.is_probability() => {
                                    table_keys(&model_field::probability_table(), 1.0)
                                }
                                Some((a, b)) => table_keys(&crate::colormap::ramp_table(a, b), 1.0),
                                None => Vec::new(),
                            };
                            Some((p.unit().to_string(), keys))
                        }
                        None => scale,
                    };
                    (r.product_name(), source, sort, scale)
                }
                None if goes => {
                    let what = format!("Satellite, {}", super::observe::band_name(layer));
                    (what, self.sat_name().into(), Sort::Observed, scale)
                }
                None => {
                    let name = layer.descriptor().map(|d| d.name.to_string());
                    let name = name.or_else(|| ramp_for(layer).map(|r| r.label.to_string()));
                    let what = name.unwrap_or_else(|| layer.slug().into());
                    let source = stamp.map_or("not loaded".into(), |s| s.source_id.clone());
                    (what, source, Sort::Derived, scale)
                }
            };
            let late = time
                .filter(|_| request.is_none())
                .and_then(|t| match clock {
                    Some(c) => off_clock(t.timestamp(), c.timestamp()),
                    None => {
                        let old = (Utc::now() - t).num_seconds();
                        (old > LATE_S).then(|| format!("STALE: {} min old when saved", old / 60))
                    }
                });
            let (units, legend) = scale.unwrap_or_default();
            out.push(Fact {
                pane: idx,
                what,
                source,
                site: None,
                sort,
                time: time.map(|t| t.timestamp()),
                to: None,
                run: request
                    .and_then(|r| stamp.and_then(|s| s.run_time).or(r.run()))
                    .map(|t| t.timestamp()),
                units,
                late,
                legend,
            });
        }
    }

    /// Keep what is on screen: as a layout to open on live weather, or as a snapshot of these
    /// scans and runs. Its picture follows. Returns its id.
    pub(super) fn save_view(
        &mut self,
        snapshot: bool,
        name: &str,
        bookmarks: bool,
        ctx: &egui::Context,
    ) -> String {
        let mut ws = self.capture_workspace();
        if let Some(chrome) = self.library.chrome.clone().filter(|_| self.library.open) {
            ws.chrome = Some(chrome);
        }
        for p in &mut ws.panes {
            // The archive's name for a radar of a saved case is the one that means something later.
            p.site = p.site.as_ref().map(|s| self.archive_name(s));
        }
        let clock = self.model_target_time(self.active);
        let mut card = library::Card {
            id: crate::settings::new_marker_id(),
            ..Default::default()
        };
        let mut plain = ws.name.clone();
        if snapshot {
            let facts = self.view_facts();
            pin_runs(&mut ws, &facts);
            let time = clock.unwrap_or_else(Utc::now);
            plain = facts.first().map_or_else(
                || "Snapshot".into(),
                |f| format!("{} {}", f.site.clone().unwrap_or_default(), f.what),
            );
            plain += &format!(", {}", crate::archive_events::stamp(time, self.active_tz()));
            card.snapshot = Some(Snapshot {
                time: time.timestamp(),
                live: clock.is_none(),
                scans: (0..self.views.len()).map(|i| self.shown_time(i)).collect(),
                facts,
                case: self.linked_case(),
                storm: self.picked_storm(),
                strokes: scenes::stored_strokes(&self.strokes),
                bookmarks: if bookmarks {
                    self.settings.bookmarks.clone()
                } else {
                    Vec::new()
                },
                credits: self.map_credits(),
            });
        }
        let name = match name.trim() {
            "" => plain.trim(),
            n => n,
        };
        ws.name = library::free_name(&self.settings.workspaces, name);
        ws.set_card(&card);
        self.settings.workspaces.insert(0, ws);
        self.settings.save();
        self.take_picture(&card.id, ctx);
        if let Some(s) = self.library.shoot.as_mut().filter(|_| snapshot) {
            s.record = true;
            for v in &mut self.views {
                v.timeline.playing = false;
            }
        }
        card.id
    }

    fn map_credits(&self) -> Vec<String> {
        let mut out = Vec::new();
        for v in &self.views {
            let custom = self.settings.custom_tile_attribution.trim();
            let of = match v.basemap.attribution() {
                "" => custom,
                a => a,
            };
            for one in [of, "\u{a9} OpenMapTiles \u{a9} OpenStreetMap"] {
                if !one.is_empty() && !out.iter().any(|o| o == one) {
                    out.push(one.to_string());
                }
            }
        }
        out
    }

    fn linked_case(&self) -> Option<CaseRef> {
        let id = self.offline_replay()?.to_string();
        let name = self.replay_name()?;
        Some(CaseRef { id, name })
    }

    fn picked_storm(&self) -> Option<StormRef> {
        let id = self
            .storm_inspector
            .selected
            .filter(|_| self.storm_inspector.open)?;
        let w = self.settings.watchlist.storms.iter().find(|w| w.id == id)?;
        Some(StormRef {
            site: self.archive_name(&w.site),
            name: w.name.clone(),
            seed: *w.seeds.first()?,
        })
    }

    /// Stand the map alone and take its picture for view `id`.
    pub(super) fn take_picture(&mut self, id: &str, ctx: &egui::Context) {
        self.library.shoot = Some(Shoot {
            id: id.into(),
            since: ctx.input(|i| i.time),
            asked: false,
            record: false,
        });
        ctx.request_repaint();
    }

    /// Once a pass, before anything is drawn.
    pub(crate) fn drive_library(&mut self, ctx: &egui::Context) {
        // Also after settings came in from a file.
        let list = &mut self.settings.workspaces;
        if list.iter().any(|w| w.id().is_none()) && library::name_all(list) {
            self.settings.save();
        }
        if !std::mem::replace(&mut self.library.started, true) {
            self.start_library(ctx);
        }
        if ctx.data_mut(|d| d.remove_temp::<bool>(open_id())).is_some() {
            self.open_library();
        }
        let now = ctx.input(|i| i.time);
        if let Some(s) = &mut self.library.shoot {
            ctx.request_repaint();
            let waited = now - s.since;
            if !s.asked && waited >= STAND_S && self.screenshot_pending.is_none() {
                s.asked = true;
                self.screenshot_pending = Some(ShotDest::View(s.id.clone()));
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            } else if waited > 5.0 {
                self.library.shoot = None;
                if matches!(self.screenshot_pending, Some(ShotDest::View(_))) {
                    self.screenshot_pending = None;
                }
                self.toast(
                    ToastKind::Error,
                    "Saved, but its picture could not be taken",
                );
            }
        }
        self.check_returned(now, ctx);
        self.drive_briefing();
    }

    fn start_library(&mut self, ctx: &egui::Context) {
        let ids = self.settings.workspaces.iter();
        let ids: HashSet<String> = ids.filter_map(|w| w.id()).map(str::to_string).collect();
        // Pictures of views deleted in an earlier run, whose undo went with it.
        pictures::keep_only(&ids);
        let first = self.settings.startup_view.clone();
        if let Some(id) = first.filter(|id| ids.contains(id)) {
            self.open_view(&id, ctx);
        }
    }

    pub(crate) fn open_library(&mut self) {
        self.library.open = true;
        self.drawer.raise(super::view_library_ui::PAGE);
    }

    /// The picture came: keep it, and give the screen back.
    pub(crate) fn store_view_picture(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        image: &egui::ColorImage,
    ) {
        let record = self.library.shoot.take().is_some_and(|s| s.record);
        if record {
            self.record_as_pictured(id);
        }
        let ppp = ctx.pixels_per_point();
        let kept = view_jpeg(image, self.chrome_rect * ppp).ok_or("it was empty".to_string());
        match kept.and_then(|jpeg| pictures::put(id, &jpeg)) {
            Ok(()) => {
                self.library.page.forget_picture(id);
                let named = library::find(&self.settings.workspaces, id).map(|w| w.name.clone());
                let name = named.unwrap_or_default();
                self.toast(ToastKind::Success, format!("Saved \u{201c}{name}\u{201d}"));
            }
            Err(e) => self.toast(
                ToastKind::Error,
                format!("Saved, but its picture was not: {e}"),
            ),
        }
    }

    fn record_as_pictured(&mut self, id: &str) {
        let facts = self.view_facts();
        let scans = (0..self.views.len()).map(|i| self.shown_time(i)).collect();
        let list = &mut self.settings.workspaces;
        let Some(ws) = list.iter_mut().find(|w| w.id() == Some(id)) else {
            return;
        };
        let Some(mut card) = ws.card() else { return };
        if let Some(s) = &mut card.snapshot {
            (s.facts, s.scans) = (facts, scans);
            ws.set_card(&card);
            self.settings.save();
        }
    }

    /// Take the user's own places, areas, position and drives off the map while its picture is
    /// taken. `None` when none is being taken.
    pub(crate) fn hide_private(&mut self) -> Option<Private> {
        self.library.shooting().then(|| Private {
            markers: std::mem::take(&mut self.settings.markers),
            zones: std::mem::take(&mut self.settings.alert_polygons),
            here: self.chase_pos.take(),
            peers: std::mem::take(&mut self.peers),
            track: std::mem::take(&mut self.chase_track),
            places: std::mem::take(&mut self.storm_inspector.impact.on),
        })
    }

    pub(crate) fn show_private(&mut self, p: Option<Private>) {
        let Some(p) = p else { return };
        // One added in this very pass stays too.
        let markers = std::mem::replace(&mut self.settings.markers, p.markers);
        self.settings.markers.extend(markers);
        let zones = std::mem::replace(&mut self.settings.alert_polygons, p.zones);
        self.settings.alert_polygons.extend(zones);
        self.chase_pos = p.here;
        self.peers = p.peers;
        self.chase_track = p.track;
        self.storm_inspector.impact.on = p.places;
    }

    pub(crate) fn open_view(&mut self, id: &str, ctx: &egui::Context) {
        let Some(mut ws) = library::find(&self.settings.workspaces, id).cloned() else {
            return self.toast(ToastKind::Error, "That view is not saved here any more");
        };
        self.library.returned = None;
        self.library.open = false;
        self.close_browser();
        if self.replaying() || self.settings.archive.before.is_some() {
            self.end_replay(ctx);
        }
        let snapshot = ws.card().and_then(|c| c.snapshot);
        let Some(s) = snapshot else {
            if ws.is_snapshot() {
                let why = "A newer HookEcho saved this snapshot. Its layout is open, on live data.";
                self.toast(ToastKind::Error, why);
            } else {
                self.toast(ToastKind::Info, format!("Workspace: {}", ws.name));
            }
            return self.apply_workspace(&ws, ctx);
        };
        let also = s
            .case
            .as_ref()
            .and_then(|c| self.play_linked(c, s.time, ctx));
        // In a saved case each radar goes by the name of its files.
        let named: Vec<(String, String)> = self
            .views
            .iter()
            .filter_map(|v| v.site.clone())
            .map(|site| (self.archive_name(&site), site))
            .collect();
        let here = |site: &str| {
            let of = named.iter().find(|n| n.0 == site && self.replaying());
            of.map_or(site.to_string(), |n| n.1.clone())
        };
        for p in &mut ws.panes {
            p.site = p.site.as_deref().map(here);
        }
        let storm = s.storm.clone().map(|st| StormRef {
            site: here(&st.site),
            ..st
        });
        self.apply_workspace(&ws, ctx);
        for (i, v) in self.views.iter_mut().enumerate() {
            let at = s.scans.get(i).copied().flatten().unwrap_or(s.time);
            let Some(t) = DateTime::from_timestamp(at, 0) else {
                continue;
            };
            v.timeline.playing = false;
            v.timeline.replay_span_min = 0;
            let site = v.site.clone().unwrap_or_default();
            if v.timeline.seek_to_valid_time(&site, t) {
                v.volume = None; // of another day or radar
                v.loading = false;
            }
        }
        let at = s
            .scans
            .get(self.active)
            .copied()
            .flatten()
            .unwrap_or(s.time);
        self.select_linked_explicit(self.active, DateTime::from_timestamp(at, 0));
        let drawn = scenes::drawn_strokes(&s.strokes);
        crate::case::merge_by(&mut self.strokes, &drawn, |s| s.points.clone());
        let known = &mut self.settings.bookmarks;
        if crate::case::merge_by(known, &s.bookmarks, |b| b.name.clone()) > 0 {
            self.settings.save();
        }
        if let Some(st) = storm {
            let list = &mut self.settings.watchlist;
            let same = |w: &&crate::storm_scans::Watch| {
                w.site == st.site && w.seeds.first() == Some(&st.seed)
            };
            let known = list.storms.iter().find(same).map(|w| w.id);
            let id = known.or_else(|| list.add(&st.site, st.seed, Some(st.name)).ok());
            self.storm_inspector.selected = id.or(self.storm_inspector.selected);
            self.storm_inspector.revisit();
            self.open_storm_inspector();
        }
        if self.settings.archive.before.is_none() {
            self.filters.show_alerts |= s.facts.iter().any(|f| f.sort == Sort::Official);
        }
        self.library.returned = Some(Returned {
            name: ws.name,
            saved: s.facts,
            since: ctx.input(|i| i.time),
            checked: f64::MIN,
            also,
            back: Vec::new(),
            done: false,
        });
        self.rebuild_overlays();
        ctx.request_repaint();
    }

    /// Open the saved case a snapshot was taken in. `Some` says why it is not from there.
    #[cfg(not(target_arch = "wasm32"))]
    fn play_linked(&mut self, c: &CaseRef, at: i64, ctx: &egui::Context) -> Option<String> {
        let event = crate::offline_case::with(|l| l.case(&c.id).map(|c| c.event.clone())).flatten();
        if let Some(e) = event {
            let e = crate::archive_events::Event {
                offline: Some(c.id.clone()),
                at,
                ..e
            };
            self.start_replay(e, false, ctx);
        }
        self.gone(c)
    }

    #[cfg(target_arch = "wasm32")]
    fn play_linked(&mut self, c: &CaseRef, _at: i64, _: &egui::Context) -> Option<String> {
        self.gone(c)
    }

    fn gone(&self, c: &CaseRef) -> Option<String> {
        (!self.replaying()).then(|| {
            format!(
                "The saved case \u{201c}{}\u{201d} is not on this device. Its scans are looked for in the archive.",
                c.name
            )
        })
    }

    fn check_returned(&mut self, now: f64, ctx: &egui::Context) {
        let Some(r) = self.library.returned.as_ref().filter(|r| !r.done) else {
            return;
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        if now - r.checked < 0.5 {
            return;
        }
        let shown = self.view_facts();
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        r.checked = now;
        let back = library::compare(&r.saved, &shown);
        r.done = back.iter().all(|b| *b == Back::Same) || now - r.since > LAND_S;
        r.back = r.saved.iter().cloned().zip(back).collect();
    }
}

/// A snapshot names the runs it showed: "the latest" would be another one next time.
fn pin_runs(ws: &mut crate::workspace::Workspace, facts: &[Fact]) {
    for (i, p) in ws.panes.iter_mut().enumerate() {
        let model = |f: &&Fact| f.pane == i && matches!(f.sort, Sort::Forecast | Sort::Analysis);
        let run = facts.iter().filter(model).find_map(|f| f.run);
        let run = run.and_then(|t| DateTime::from_timestamp(t, 0));
        let slot = p.extra.get_mut("models");
        let slot = slot.and_then(|m| m.get_mut("controls")?.get_mut("model_run"));
        if let (Some(run), Some(slot)) = (run, slot) {
            if slot.is_null() {
                *slot = serde_json::to_value(run).unwrap_or_default();
            }
        }
    }
}

/// `rect` (physical pixels) of a screenshot as a JPEG no larger than a kept picture is.
fn view_jpeg(image: &egui::ColorImage, rect: egui::Rect) -> Option<Vec<u8>> {
    let (w, h) = (image.size[0] as u32, image.size[1] as u32);
    let x0 = (rect.left().max(0.0) as u32).min(w);
    let y0 = (rect.top().max(0.0) as u32).min(h);
    let cw = (rect.width() as u32).min(w - x0);
    let ch = (rect.height() as u32).min(h - y0);
    if cw < 16 || ch < 16 {
        return None;
    }
    let rgb = image::RgbImage::from_fn(cw, ch, |x, y| {
        let p = image.pixels[((y0 + y) * w + x0 + x) as usize];
        image::Rgb([p.r(), p.g(), p.b()])
    });
    let k = (PICTURE_PX as f32 / cw.max(ch) as f32).min(1.0);
    let size = ((cw as f32 * k) as u32, (ch as f32 * k) as u32);
    let small = image::imageops::resize(
        &rgb,
        size.0.max(1),
        size.1.max(1),
        image::imageops::FilterType::Triangle,
    );
    let mut out = Vec::new();
    let quality = if cfg!(target_arch = "wasm32") { 65 } else { 82 };
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&small)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_the_map_alone_and_no_larger_than_it_has_to_be() {
        let mut image = egui::ColorImage::filled([2000, 1000], egui::Color32::RED);
        for y in 100..900 {
            for x in 0..2000 {
                image.pixels[y * 2000 + x] = egui::Color32::BLUE;
            }
        }
        let r = egui::Rect::from_min_max(egui::pos2(0.0, 110.0), egui::pos2(2000.0, 890.0));
        let jpeg = view_jpeg(&image, r).unwrap();
        let back = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (1280, 499));
        assert!(back.pixels().all(|p| p[2] > 200 && p[0] < 60));
        assert!(view_jpeg(&image, egui::Rect::NOTHING).is_none());
    }

    #[test]
    fn a_snapshot_names_the_run_it_showed_and_leaves_a_picked_one() {
        let mut ws = crate::workspace::starters().remove(0);
        let mut v = crate::view::MapView::new(
            Some("KTLX".into()),
            crate::render::mercator::Camera::at_lonlat(-97.0, 35.0, 7.0),
        );
        ws.panes = vec![crate::workspace::PaneSnap::capture(&v)];
        let picked = DateTime::from_timestamp(1_716_206_400, 0);
        v.models.model_run = picked;
        ws.panes.push(crate::workspace::PaneSnap::capture(&v));
        let mut facts = Vec::new();
        for pane in 0..2 {
            let mut f = library::tests::fact("Composite reflectivity", Sort::Forecast, 9);
            f.pane = pane;
            f.run = Some(1_716_228_000);
            facts.push(f);
        }
        pin_runs(&mut ws, &facts);
        for (p, want) in ws.panes.iter().zip([1_716_228_000, 1_716_206_400]) {
            p.apply(&mut v);
            assert_eq!(v.models.model_run.map(|t| t.timestamp()), Some(want));
        }
    }

    #[test]
    fn a_scale_keeps_its_ends_and_its_units() {
        let (units, keys) = ramp_keys(FL::Cape, crate::settings::TempUnit::Fahrenheit).unwrap();
        assert!(units.starts_with("J/kg") && keys.len() > 2 && keys.len() <= 9);
        let r = ramp_for(FL::Cape).unwrap();
        let hi = r.legend_bounds(crate::settings::TempUnit::Fahrenheit).1;
        assert_eq!(keys.last().unwrap().says, number(hi));
        assert_eq!(
            off_clock(0, 1320).unwrap(),
            "22 min before the time on the clock"
        );
        assert_eq!(off_clock(0, 300), None);
    }
}
