//! Inspecting the 3D volume of a pane: an altitude range and a vertical cut dragged on the map
//! or typed, and a section panel along the cut whose cursor is the point marked in the 3D view.
//! Readings come from the scan's own tilts at full resolution, never from the preview or the
//! resampled grid, and say when no beam passed rather than show an empty value.

use super::*;
use crate::loop3d::{SmoothSpec, Sweeps, Tilts};
use crate::render3d::VerticalPlane;
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;
use egui_phosphor::regular as ph;
use wxdata::columns::{LineColumns, Place};

/// Height of the section panel, points.
const PANEL_H: f32 = 118.0;
/// Room beside it for the altitude handles.
const GRIP_W: f32 = 34.0;
/// The panel's sampling. Coarse: the reading goes back to the gates.
const PANEL_CELLS: (usize, usize) = (240, 120);
const CUT: egui::Color32 = egui::Color32::from_rgb(200, 130, 255);
const CURSOR: egui::Color32 = egui::Color32::from_rgb(255, 240, 120);

/// A point on the cut: km along it from its foot (rightwards as the kept side is faced), and km
/// above the radar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CutPoint {
    pub along_km: f32,
    pub height_km: f32,
}

/// A pane's camera and cut as they are kept between runs and in workspaces.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SavedVolumeView {
    pub pitch: f32,
    pub bearing: f32,
    pub vertical: f32,
    pub clip: [f32; 6],
    /// Bearing and offset of the cut, when there is one.
    pub cut: Option<[f32; 2]>,
    pub slab: Option<f32>,
    pub inspect: bool,
    pub small: bool,
    /// Only what a beam measured is drawn. Not in older saves: then as inspecting has it.
    pub measured: Option<bool>,
    pub pin: Option<Pin>,
}

impl Default for SavedVolumeView {
    fn default() -> Self {
        Self {
            pitch: 50.0,
            bearing: 0.0,
            vertical: 1.0,
            clip: WHOLE,
            cut: None,
            slab: None,
            inspect: false,
            small: false,
            measured: None,
            pin: None,
        }
    }
}

const WHOLE: [f32; 6] = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0];

impl SavedVolumeView {
    /// What a pane showing 3D holds now, or held when it last did.
    pub fn of(v: &MapView) -> Self {
        let m = &v.map_3d;
        let (pitch, bearing) = if m.enabled {
            (v.camera.pitch, v.camera.bearing)
        } else {
            m.last_camera.unwrap_or((50.0, 0.0))
        };
        Self {
            pitch,
            bearing,
            vertical: m.vertical_exaggeration,
            clip: m.clip,
            cut: m.plane.map(|p| [p.bearing_deg, p.offset]),
            slab: m.plane.and_then(|p| p.thickness),
            inspect: m.inspect,
            small: m.inspect_small,
            measured: (m.measured != m.inspect).then_some(m.measured),
            pin: m.pin,
        }
    }

    /// Put it back. A damaged file's numbers are bounded, never trusted.
    pub fn apply(&self, v: &mut MapView) {
        let within = |x: f32, lo: f32, hi: f32, or: f32| {
            if x.is_finite() {
                x.clamp(lo, hi)
            } else {
                or
            }
        };
        let camera = (
            within(
                self.pitch,
                0.0,
                crate::render::mercator::MAX_PITCH_DEG,
                50.0,
            ),
            within(self.bearing, -180.0, 180.0, 0.0),
        );
        let m = &mut v.map_3d;
        m.last_camera = Some(camera);
        m.vertical_exaggeration = within(self.vertical, 1.0, 8.0, 1.0);
        let mut clip = self.clip;
        let whole = WHOLE.as_chunks::<2>().0;
        for (pair, whole) in clip.as_chunks_mut::<2>().0.iter_mut().zip(whole) {
            let (lo, hi) = (
                within(pair[0], 0.0, 1.0, whole[0]),
                within(pair[1], 0.0, 1.0, whole[1]),
            );
            pair[0] = lo.min(hi);
            pair[1] = hi.max(lo);
        }
        m.clip = clip;
        m.plane = self.cut.map(|[bearing, offset]| VerticalPlane {
            bearing_deg: within(bearing, 0.0, 360.0, 0.0),
            offset: within(offset, -1.0, 1.0, 0.0),
            thickness: self.slab.map(|t| within(t, 0.02, 1.0, 0.1)),
        });
        m.inspect = self.inspect;
        m.inspect_small = self.small;
        m.measured = self.measured.unwrap_or(self.inspect);
        m.pin = self.pin.and_then(Pin::sound);
        if m.enabled {
            (v.camera.pitch, v.camera.bearing) = camera;
        }
    }
}

/// The quick camera views: name, pitch and bearing; `None` faces the cut.
const VIEWS: [(&str, f32, Option<f32>); 6] = [
    ("Top", 0.0, Some(0.0)),
    ("From S", 62.0, Some(0.0)),
    ("From W", 62.0, Some(90.0)),
    ("From N", 62.0, Some(180.0)),
    ("From E", 62.0, Some(-90.0)),
    ("Face the cut", 72.0, None),
];

/// The preset buttons, for the panel on the map and the 3D view window alike.
pub(super) fn camera_views(ui: &mut egui::Ui, view: &mut MapView) {
    ui.horizontal_wrapped(|ui| {
        for (name, pitch, bearing) in VIEWS {
            let cut = view.map_3d.plane.map(|p| p.bearing_deg);
            let to = bearing.or(cut);
            if ui
                .add_enabled(to.is_some(), egui::Button::new(name))
                .clicked()
            {
                view.camera.pitch = pitch;
                view.camera.bearing = signed(to.unwrap_or_default());
            }
        }
    });
}

/// A bearing in the camera's -180..180.
fn signed(deg: f32) -> f32 {
    (deg + 180.0).rem_euclid(360.0) - 180.0
}

/// The cut in one pane's volume box.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cut {
    plane: VerticalPlane,
    center: [f64; 2],
    half_km: f32,
    top_km: f32,
}

impl Cut {
    fn offset_km(&self) -> f32 {
        self.plane.offset * self.half_km
    }

    /// The ground under `along_km` of the cut.
    pub(super) fn ground(&self, along_km: f32) -> [f64; 2] {
        let b = f64::from(self.plane.bearing_deg);
        let foot = crate::geo::destination_point(self.center, b, f64::from(self.offset_km()));
        crate::geo::destination_point(foot, b + 90.0, f64::from(along_km))
    }

    /// Km along the cut of a ground point on it.
    pub(super) fn along(&self, ll: [f64; 2]) -> f32 {
        self.along_and_out(ll).0
    }

    /// Where the box begins and ends along the cut; `None` when the cut misses it.
    fn span(&self) -> Option<(f32, f32)> {
        let (sin, cos) = self.plane.bearing_deg.to_radians().sin_cos();
        let foot = [sin * self.offset_km(), cos * self.offset_km()];
        let (mut lo, mut hi) = (f32::NEG_INFINITY, f32::INFINITY);
        for (at, step) in foot.into_iter().zip([cos, -sin]) {
            if step.abs() < 1e-5 {
                if at.abs() > self.half_km {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-self.half_km - at) / step, (self.half_km - at) / step);
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        }
        (hi - lo > 0.5).then_some((lo, hi))
    }

    /// Km along the cut and along its normal (from the box's centre) of a ground point.
    fn along_and_out(&self, ll: [f64; 2]) -> (f32, f32) {
        let km = crate::geo::great_circle(self.center, ll).0;
        let b = crate::geo::bearing_deg(self.center, ll) - f64::from(self.plane.bearing_deg);
        let (sin, cos) = b.to_radians().sin_cos();
        ((km * sin) as f32, (km * cos) as f32)
    }

    /// The part of the cut `width_km` wide around `middle_km` that is inside the box.
    fn window(&self, middle_km: f32, width_km: f32) -> Option<(f32, f32)> {
        let (lo, hi) = self.span()?;
        let width = width_km.clamp(10.0, 400.0).min(hi - lo);
        let from = (middle_km - width / 2.0).clamp(lo, hi - width);
        Some((from, from + width))
    }
}

/// What the panel was drawn from.
#[derive(Clone, Debug, PartialEq)]
struct PanelKey {
    tilts: crate::loop3d::TiltKey,
    ends: [[f64; 2]; 2],
    palette: u64,
    theme: crate::settings::Theme,
    fill: bool,
}

/// The section along the cut: opaque for the card, and with its gaps clear for the cut's face in
/// the scene.
struct Drawn {
    key: PanelKey,
    panel: egui::TextureHandle,
    face: egui::TextureHandle,
    span: (f32, f32),
}

/// A pane's section panel, drawn once per scan and cut.
#[derive(Default)]
pub(crate) struct CutPanel {
    drawn: Option<Drawn>,
    /// The scan on screen has no tilts of this product.
    empty: Option<crate::loop3d::TiltKey>,
    card: Option<egui::Rect>,
    /// The cut's numbers are unfolded.
    numbers: bool,
    pub(super) trail: probe::Trail,
}

impl HookEchoApp {
    /// Open or close the inspection of pane `idx`: opening shows the resampled volume (the
    /// observed tilts have no box to cut) with a cut facing the viewer, closing puts back what
    /// was drawn before and the whole volume.
    pub(crate) fn set_volume_inspect(&mut self, idx: usize, on: bool) {
        let supported = self.volume3d_supported;
        let v = &mut self.views[idx];
        v.map_3d.inspect = on;
        if on {
            v.set_map_3d(true);
            v.map_3d.inspect_small = false;
            let was = std::mem::replace(&mut v.map_3d.measured, true);
            v.map_3d.before_measured.get_or_insert(was);
            if v.map_3d.plane.is_none() {
                v.map_3d.plane = Some(VerticalPlane {
                    bearing_deg: v.camera.bearing.rem_euclid(360.0),
                    offset: 0.0,
                    thickness: None,
                });
            }
            let rep = v.map_3d.representation;
            if rep == Map3dRepresentation::ObservedSweeps && supported {
                if let Some(volume) = view3d_state::volume_representation(v.moment) {
                    v.map_3d.before_inspect = Some(rep);
                    v.map_3d.representation = volume;
                }
            }
        } else {
            v.map_3d.plane = None;
            v.map_3d.clip = WHOLE;
            v.map_3d.cut_point = None;
            v.map_3d.measured = v.map_3d.before_measured.take().unwrap_or(false);
            if let Some(rep) = v.map_3d.before_inspect.take() {
                v.map_3d.representation = rep;
            }
        }
    }

    pub(super) fn cut(&self, idx: usize) -> Option<Cut> {
        let m = &self.views[idx].map_3d;
        (m.enabled && m.inspect).then(|| self.cut_of(idx)).flatten()
    }

    /// The pane's cut, whether or not it is being inspected.
    pub(super) fn cut_of(&self, idx: usize) -> Option<Cut> {
        let m = &self.views[idx].map_3d;
        let center = self.smooth_box_center(idx)?;
        let (half_km, top_km) = match self.smooth_vol_dims[idx] {
            Some((_, _, half, top, _)) if m.representation.smooth_moment().is_some() => (half, top),
            // Without a volume (no 3D textures here, or still building) the cut still reads.
            _ => (230.0, VOL3D_TOP_KM),
        };
        Some(Cut {
            plane: m.plane?,
            center,
            half_km,
            top_km,
        })
    }

    /// The displayed scan's prepared tilts, asked for when they are not held.
    fn inspect_tilts(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
    ) -> (Option<crate::loop3d::TiltKey>, Option<Arc<Tilts>>) {
        let key = match self.current_smooth_key(idx) {
            Some(key) => key.tilts(),
            None => {
                let Some(source) = self.shown_volume_key(idx) else {
                    return (None, None);
                };
                crate::loop3d::TiltKey::plain(source, self.views[idx].moment)
            }
        };
        if let Some(tilts) = self.loop3d_jobs.tilts(&key) {
            return (Some(key), Some(tilts));
        }
        // The volume's own build prepares them; only ask when it is not running.
        let building = self
            .current_smooth_key(idx)
            .is_some_and(|k| self.loop3d_jobs.started(&JobKey::Smooth(idx, k)).is_some());
        let known_empty = self.cut_panels[idx].empty.as_ref() == Some(&key);
        if !building && !known_empty && !self.loop3d_jobs.preparing(&key) {
            let moment = self.views[idx].moment;
            let spec = self.smooth_spec(idx, false).unwrap_or(SmoothSpec {
                moment,
                invert: false,
                full_range: false,
                fill: false,
                table: crate::colormap::effective_table(
                    &self.palettes,
                    moment,
                    self.settings.theme,
                ),
                max_dim: 64,
                max_voxels: 0,
                top_km: VOL3D_TOP_KM,
                storm_uv: None,
                product: None,
                roi: None,
            });
            if let Some(vol) = self.views[idx].volume.as_ref() {
                let sweeps = Sweeps::captured(Arc::clone(&vol.scan), key.acquisition());
                self.loop3d_jobs
                    .prepare(key.clone(), spec, sweeps, &self.spawner, ctx);
            }
        }
        if self.loop3d_jobs.unprepared(&key) {
            self.cut_panels[idx].empty = Some(key.clone());
        }
        (Some(key), None)
    }

    /// A tap in pane `idx` that lands on the cut moves the cursor there. False when it misses.
    pub(crate) fn tap_cut(
        &mut self,
        idx: usize,
        prect: egui::Rect,
        vp: (f32, f32),
        at: egui::Pos2,
    ) -> bool {
        if self.tool != MapTool::Interrogate {
            return false;
        }
        let Some(cut) = self.cut(idx) else {
            return false;
        };
        let Some(hit) = self.cut_under(idx, &cut, vp, at - prect.min) else {
            return false;
        };
        self.views[idx].map_3d.cut_point = Some(hit);
        true
    }

    /// Where the sight line through a pane pixel meets the cut, inside the shown altitudes.
    fn cut_under(&self, idx: usize, cut: &Cut, vp: (f32, f32), px: egui::Vec2) -> Option<CutPoint> {
        let v = &self.views[idx];
        let (eye, ray) = v.camera.screen_ray((px.x, px.y), vp)?;
        let (ax, ay) = local_km(&v.camera, cut.center);
        let km_px = km_to_px(&v.camera, cut.center[1]);
        let (sin, cos) = f64::from(cut.plane.bearing_deg).to_radians().sin_cos();
        // In km from the box's centre: x east, y north.
        let (ox, oy) = (f64::from(eye.x) / km_px - ax, f64::from(eye.y) / km_px - ay);
        let (rx, ry) = (f64::from(ray.x) / km_px, f64::from(ray.y) / km_px);
        let toward = rx * sin + ry * cos;
        if toward.abs() < 1e-9 {
            return None;
        }
        let t = (f64::from(cut.offset_km()) - (ox * sin + oy * cos)) / toward;
        if t <= 0.0 {
            return None;
        }
        let (x, y) = (ox + rx * t, oy + ry * t);
        let along = (x * cos - y * sin) as f32;
        let vex = f64::from(v.map_3d.vertical_exaggeration);
        let msl = (f64::from(eye.z) + f64::from(ray.z) * t) / km_px / vex;
        let height = (msl - self.antenna_km(idx)) as f32;
        let (lo, hi) = cut.span()?;
        let [.., z0, z1] = v.map_3d.clip;
        let inside = (lo..=hi).contains(&along)
            && (z0 * cut.top_km..=z1 * cut.top_km).contains(&height)
            && height >= 0.0;
        inside.then_some(CutPoint {
            along_km: along,
            height_km: height,
        })
    }

    fn antenna_km(&self, idx: usize) -> f64 {
        self.views[idx]
            .site
            .as_deref()
            .and_then(wxdata::sites::site_by_id)
            .map_or(0.0, |s| {
                (f64::from(s.elevation_meters) + wxdata::towers::tower_m(s.id)) / 1000.0
            })
    }

    /// The cut and its cursor over the 3D map, its handle, and the panel (or, with nothing being
    /// inspected, the button that opens it).
    pub(crate) fn volume_inspect(
        &mut self,
        idx: usize,
        prect: egui::Rect,
        vp: (f32, f32),
        ctx: &egui::Context,
    ) {
        if !self.views[idx].map_3d.enabled || self.output.overlays.drawing() {
            return;
        }
        self.keep_inspect_representation(idx);
        if self.views[idx].map_3d.inspect && self.views[idx].map_3d.plane.is_none() {
            // Switched off in the 3D view window: the altitudes and views stay in hand.
            self.views[idx].map_3d.cut_point = None;
        }
        if let Some(cut) = self.cut(idx) {
            self.cut_handle(idx, &cut, prect, vp, ctx);
        }
        let accent = crate::theme::accent(self.settings.theme);
        let t = ws::Tokens::new(accent);
        let phone = crate::platform::phone_layout();
        // On a phone the tools stand at the left edge; the card keeps off them.
        let gutter = if phone { 66.0 } else { 0.0 };
        let width = (prect.width() - gutter - 16.0).clamp(180.0, 340.0);
        let bottom = prect.bottom() - if phone { 34.0 } else { 40.0 };
        let on_card = self.cut_panels[idx].card.is_some_and(|r| {
            ctx.input(|i| i.pointer.press_origin().is_some_and(|p| r.contains(p)))
        });
        let moving = self.gesture_live && !on_card;
        let inspecting = self.views[idx].map_3d.inspect;
        let shown = egui::Area::new(egui::Id::new(("volume_inspect", idx)))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(egui::pos2(prect.right() - 8.0, bottom))
            .constrain_to(prect)
            .show(ctx, |ui| {
                ws::style_scope(ui, &t);
                if !inspecting {
                    self.inspect_button(idx, ui, &t);
                    return;
                }
                let frame = ws::card_frame(&t).inner_margin(egui::Margin::symmetric(8, 6));
                frame.show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    ui.spacing_mut().interact_size.y = finger(24.0, 40.0);
                    let small = moving || self.views[idx].map_3d.inspect_small;
                    let room = if phone {
                        (prect.height() * 0.5).max(210.0)
                    } else {
                        (prect.height() - 90.0).max(120.0)
                    };
                    self.inspect_card(idx, ui, &t, small, room, vp);
                });
            });
        self.cut_panels[idx].card = Some(shown.response.rect);
    }

    /// Follow the pane's product with the volume that shows it, while inspecting.
    fn keep_inspect_representation(&mut self, idx: usize) {
        let supported = self.volume3d_supported;
        let v = &mut self.views[idx];
        let current = v.map_3d.representation.smooth_moment().map(|(m, _)| m);
        if !v.map_3d.inspect || current == Some(v.moment) || !supported {
            return;
        }
        if let Some(volume) = view3d_state::volume_representation(v.moment) {
            v.map_3d.before_inspect = Some(Map3dRepresentation::ObservedSweeps);
            v.map_3d.representation = volume;
        }
    }

    fn inspect_button(&mut self, idx: usize, ui: &mut egui::Ui, t: &ws::Tokens) {
        let m = &self.views[idx].map_3d;
        let filled = m.representation.smooth_moment().is_some() && !m.measured;
        let said = self.volume_state(idx);
        let said = said.or(filled.then_some("Filled between beams"));
        ws::card_frame(t).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(said) = said {
                    ui.label(ws::text(said, 12.0, t.text));
                }
                let button = egui::Button::new(format!("{}  Cut and read", ph::CUBE))
                    .min_size(egui::vec2(0.0, finger(28.0, 44.0)));
                if ui
                    .add(button)
                    .on_hover_text("Cut into the volume and read values at any height")
                    .clicked()
                {
                    self.set_volume_inspect(idx, true);
                }
            });
        });
    }

    /// What the volume on screen is short of, if anything.
    fn volume_state(&self, idx: usize) -> Option<&'static str> {
        let key = self.current_smooth_key(idx)?;
        if self.smooth_vol_key[idx].as_ref() == Some(&key) {
            return None;
        }
        Some(if self.smooth_vol_preview[idx].as_ref() == Some(&key) {
            "Preview · full detail building"
        } else if self.loop3d_jobs.came_up_empty(&JobKey::Smooth(idx, key)) {
            "No 3D volume in this scan"
        } else {
            "Building the volume…"
        })
    }

    fn inspect_card(
        &mut self,
        idx: usize,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        small: bool,
        room: f32,
        vp: (f32, f32),
    ) {
        let ctx = ui.ctx().clone();
        let tz = self.active_tz();
        let time = self.views[idx].volume.as_ref().map(|v| v.time);
        let (key, tilts) = self.inspect_tilts(idx, &ctx);
        let cut = self.cut(idx);
        let mut close = false;
        ui.horizontal(|ui| {
            let title = time.map_or_else(
                || "Volume cut".to_owned(),
                |at| format!("Cut · scan {}", crate::timefmt::fmt_clock(at, tz, false)),
            );
            // The buttons first: the title gets what they leave.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = tap_glyph(ui, t, ph::X, "Close the volume cut").clicked();
                let m = &mut self.views[idx].map_3d;
                let (glyph, name) = if m.inspect_small {
                    (ph::CARET_UP, "Show the cut's controls")
                } else {
                    (ph::CARET_DOWN, "Fold the cut's controls")
                };
                if tap_glyph(ui, t, glyph, name).clicked() {
                    m.inspect_small = !m.inspect_small;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(ws::text(title, 13.0, t.text)).truncate());
                });
            });
        });
        if close {
            self.set_volume_inspect(idx, false);
            return;
        }
        if let Some(state) = self.volume_state(idx) {
            ws::note(ui, t, state);
        } else if self.views[idx].timeline.playing && self.volume3d_supported {
            ws::note(
                ui,
                t,
                "Lighter volume while playing; readings are full detail",
            );
        }
        if crate::ui::motion::degraded() && self.volume3d_supported {
            ws::note(ui, t, "Drawn coarser to keep up; readings are full detail");
        }
        if !self.volume3d_supported {
            ws::note(
                ui,
                t,
                "No solid volume on this device; the cut still reads full detail",
            );
        }
        let span = cut.and_then(|c| c.window(self.cut_middle(idx, &c), self.view_km(idx, vp)));
        if let (Some(cut), Some(span), Some(key), Some(tilts)) = (&cut, span, &key, &tilts) {
            self.draw_section(idx, &ctx, key.clone(), cut, span, tilts);
        } else {
            self.cut_panels[idx].drawn = None;
        }
        if small {
            self.inspect_reading(idx, ui, t, cut.as_ref(), tilts.as_deref(), true);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("volume_inspect_scroll", idx))
            .max_height(room - 40.0)
            // The card grows up from the map's foot; without this it would keep its first height.
            .min_scrolled_height(room - 40.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                self.inspect_section(idx, ui, t, cut.as_ref(), key, tilts.as_deref(), span);
                let m = &self.views[idx].map_3d;
                let row = m.cut_point.is_some() || m.pin.is_some();
                // On the smallest screens the reading comes first, so it needs no scrolling to.
                let last = room < 300.0;
                if last {
                    self.inspect_reading(idx, ui, t, cut.as_ref(), tilts.as_deref(), false);
                }
                if row {
                    ui.horizontal_wrapped(|ui| self.pin_buttons(idx, ui, cut.as_ref()));
                }
                if !last {
                    self.inspect_reading(idx, ui, t, cut.as_ref(), tilts.as_deref(), false);
                }
                let measured = &mut self.views[idx].map_3d.measured;
                let mut fill = !*measured;
                let check = ui.checkbox(&mut fill, "Fill between beams (estimate)");
                let check = check.on_hover_text(
                    "Draw values worked out from the beams around a gap. They were not measured, \
                     and the reading still says so",
                );
                if check.changed() {
                    *measured = !fill;
                    if self.xsection_cut_3d && self.section_pane() == idx {
                        self.section.kept.fill = fill;
                    }
                }
                ui.horizontal(|ui| {
                    ui.menu_button("Views", |ui| camera_views(ui, &mut self.views[idx]));
                    let numbers = &mut self.cut_panels[idx].numbers;
                    if ui.selectable_label(*numbers, "Numbers").clicked() {
                        *numbers = !*numbers;
                    }
                    if ui
                        .button("Reset")
                        .on_hover_text("Whole altitudes, and the cut through the middle facing you")
                        .clicked()
                    {
                        self.reset_cut(idx);
                    }
                });
                if self.cut_panels[idx].numbers {
                    let was = self.views[idx].map_3d.plane;
                    self.inspect_numbers(idx, ui, t);
                    self.keep_through_pin(idx, was);
                }
            });
    }

    /// The section along the cut with its cursor, and the altitude handles beside it.
    #[allow(clippy::too_many_arguments)]
    fn inspect_section(
        &mut self,
        idx: usize,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        cut: Option<&Cut>,
        key: Option<crate::loop3d::TiltKey>,
        tilts: Option<&Tilts>,
        window: Option<(f32, f32)>,
    ) {
        let (all, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), PANEL_H),
            egui::Sense::hover(),
        );
        let rect = all.with_max_x(all.right() - GRIP_W);
        let painter = ui.painter_at(all.expand(1.0));
        painter.rect_filled(rect, 0.0, egui::Color32::from_gray(18));
        let top_km = cut.map_or(VOL3D_TOP_KM, |c| c.top_km);
        let say = |text: &str| {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(210),
            );
        };
        match (cut, window, tilts) {
            (None, ..) => say("No cut: turn it on below"),
            (_, None, _) => say("The cut is outside the volume"),
            (.., None) if key.is_some() && self.cut_panels[idx].empty == key => {
                say("This scan has none of this product")
            }
            (.., None) => say("Reading the scan…"),
            (Some(cut), Some((from, to)), Some(_)) => {
                if let Some(d) = &self.cut_panels[idx].drawn {
                    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                    painter.image(d.panel.id(), rect, uv, egui::Color32::WHITE);
                }
                let y_of = |km: f32| rect.bottom() - km / top_km * rect.height();
                let x_of =
                    |km: f32| rect.left() + (km - from) / (to - from).max(0.1) * rect.width();
                // What the altitude range leaves out is dimmed, still there to be read.
                let [.., z0, z1] = self.views[idx].map_3d.clip;
                let dim = egui::Color32::from_black_alpha(150);
                painter.rect_filled(rect.with_max_y(y_of(z1 * top_km)), 0.0, dim);
                painter.rect_filled(rect.with_min_y(y_of(z0 * top_km)), 0.0, dim);
                for km in [5.0, 10.0, 15.0] {
                    painter.text(
                        egui::pos2(rect.left() + 3.0, y_of(km)),
                        egui::Align2::LEFT_CENTER,
                        format!("{km:.0} km"),
                        egui::FontId::proportional(10.0),
                        egui::Color32::from_white_alpha(190),
                    );
                }
                painter.text(
                    rect.right_top() + egui::vec2(-3.0, 1.0),
                    egui::Align2::RIGHT_TOP,
                    format!("{:.0} km across", to - from),
                    egui::FontId::proportional(10.0),
                    egui::Color32::from_white_alpha(190),
                );
                let id = ui.id().with(("cut cursor", idx));
                let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
                let resp = resp.named("Section along the cut. Arrow keys move the cursor");
                if let Some(pin) = self.views[idx].map_3d.pin {
                    let (along, out) = cut.along_and_out(pin.ll);
                    if (out - cut.offset_km()).abs() < 1.0 && (from..=to).contains(&along) {
                        let up = self.pin_height(idx, &pin);
                        probe::pin_mark(&painter, egui::pos2(x_of(along), y_of(up)));
                    }
                }
                let point = &mut self.views[idx].map_3d.cut_point;
                if resp.clicked() {
                    resp.request_focus();
                }
                if let Some(p) = resp
                    .interact_pointer_pos()
                    .filter(|_| resp.clicked() || resp.dragged())
                {
                    let x = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let y = ((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0);
                    *point = Some(CutPoint {
                        along_km: from + x * (to - from),
                        height_km: y * top_km,
                    });
                }
                if resp.has_focus() {
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            resp.id,
                            egui::EventFilter {
                                horizontal_arrows: true,
                                vertical_arrows: true,
                                ..Default::default()
                            },
                        );
                    });
                    let step = ui.input(|i| {
                        let n = |k| i.num_presses(k) as f32;
                        egui::vec2(
                            n(egui::Key::ArrowRight) - n(egui::Key::ArrowLeft),
                            n(egui::Key::ArrowUp) - n(egui::Key::ArrowDown),
                        )
                    });
                    if step != egui::Vec2::ZERO {
                        let p = point.get_or_insert(CutPoint {
                            along_km: (from + to) / 2.0,
                            height_km: top_km / 4.0,
                        });
                        p.along_km = (p.along_km + step.x * (to - from) / 100.0).clamp(from, to);
                        p.height_km = (p.height_km + step.y * 0.25).clamp(0.0, top_km);
                    }
                }
                if let Some(p) = *point {
                    let at = egui::pos2(x_of(p.along_km), y_of(p.height_km));
                    let line = egui::Stroke::new(1.0, CURSOR);
                    painter.hline(rect.x_range(), at.y, line);
                    if rect.x_range().contains(at.x) {
                        painter.vline(at.x, rect.y_range(), line);
                        painter.circle_stroke(at, 5.0, egui::Stroke::new(2.0, CURSOR));
                    }
                }
            }
        }
        self.altitude_grips(idx, ui, t, all.with_min_x(rect.right()), top_km);
    }

    /// The two handles that drag the top and bottom of the altitudes shown.
    fn altitude_grips(
        &mut self,
        idx: usize,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        rail: egui::Rect,
        top_km: f32,
    ) {
        let clip = &mut self.views[idx].map_3d.clip;
        let x = rail.center().x;
        let painter = ui.painter().clone();
        painter.vline(x, rail.y_range(), egui::Stroke::new(2.0, t.line));
        let y_of = |f: f32| rail.bottom() - f * rail.height();
        painter.line_segment(
            [egui::pos2(x, y_of(clip[4])), egui::pos2(x, y_of(clip[5]))],
            egui::Stroke::new(4.0, t.accent),
        );
        for (at, name) in [(5, "Top of the altitudes shown"), (4, "Bottom")] {
            let y = y_of(clip[at]);
            // Each handle's reach runs away from the other, so both can be caught when they meet.
            let (up, down) = if at == 5 { (26.0, 10.0) } else { (10.0, 26.0) };
            let hit = egui::Rect::from_x_y_ranges(rail.x_range(), y - up..=y + down);
            let id = ui.id().with(("altitude", idx, at));
            let resp = ui.interact(hit, id, egui::Sense::drag());
            let km = clip[at] * top_km;
            resp.widget_info(|| {
                egui::WidgetInfo::slider(true, f64::from(km), format!("{name}, km above the radar"))
            });
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                let f = ((rail.bottom() - p.y) / rail.height()).clamp(0.0, 1.0);
                clip[at] = if at == 5 {
                    f.max(clip[4] + 0.02).min(1.0)
                } else {
                    f.min(clip[5] - 0.02).max(0.0)
                };
            }
            let live = resp.dragged() || resp.hovered();
            let grip = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(26.0, 9.0));
            let fill = if live { egui::Color32::WHITE } else { t.accent };
            painter.rect_filled(grip, 4.0, fill);
        }
    }

    /// Draw the section along the cut from `span.0` to `span.1` km, unless it is drawn already.
    fn draw_section(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
        tilts_key: crate::loop3d::TiltKey,
        cut: &Cut,
        span: (f32, f32),
        tilts: &Tilts,
    ) {
        let ends = [cut.ground(span.0), cut.ground(span.1)];
        let fill = !self.views[idx].map_3d.measured;
        let key = PanelKey {
            tilts: tilts_key,
            ends,
            palette: self.palettes.gen,
            theme: self.settings.theme,
            fill,
        };
        let drawn = self.cut_panels[idx].drawn.as_ref();
        if drawn.is_some_and(|d| d.key == key) {
            return;
        }
        let (cols, rows) = PANEL_CELLS;
        let Some(columns) = LineColumns::along(&tilts.sweeps, ends[0], ends[1], cols) else {
            return;
        };
        let section = columns.section(rows, cut.top_km, |_| 0.0, fill);
        let v = &self.views[idx];
        let product = (v.map_3d.representation == Map3dRepresentation::SmoothProduct)
            .then(|| self.product_spec(idx))
            .flatten();
        let table = match product {
            Some(p) => p.table.unwrap_or_else(|| {
                let (lo, hi) = tilts
                    .sweeps
                    .first()
                    .map_or((0.0, 1.0), |s| (s.value_min, s.value_max));
                crate::colormap::ramp_table(lo, hi)
            }),
            None => crate::colormap::effective_table(&self.palettes, v.moment, self.settings.theme),
        };
        let load = |name: &str, image| {
            let name = format!("volume_cut_{name}_{idx}");
            ctx.load_texture(name, image, egui::TextureOptions::NEAREST)
        };
        self.cut_panels[idx].drawn = Some(Drawn {
            panel: load(
                "panel",
                ui::xsection_window::to_measured_image(&section, &table),
            ),
            face: load("face", ui::xsection_window::to_face_image(&section, &table)),
            key,
            span,
        });
    }

    /// How pane `idx`'s cut and pin are read out.
    fn cut_say(&self, idx: usize) -> super::section_window::Say {
        let v = &self.views[idx];
        let (factor, unit) = if v.map_3d.representation == Map3dRepresentation::SmoothProduct {
            (1.0, "")
        } else {
            display_units(v.moment, &self.settings)
        };
        super::section_window::Say {
            moment: v.moment,
            factor,
            unit,
            metric: self.metric_in(idx),
            tz: self.active_tz(),
        }
    }

    fn inspect_reading(
        &mut self,
        idx: usize,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        cut: Option<&Cut>,
        tilts: Option<&Tilts>,
        brief: bool,
    ) {
        let m = &self.views[idx].map_3d;
        let (point, pin, filled) = (m.cut_point, m.pin, !m.measured);
        let point = cut.zip(point);
        if point.is_none() && !brief && cut.is_some() {
            ws::note(ui, t, "Tap the cut or drag here to read a value");
        }
        if point.is_none() && pin.is_none() {
            return;
        }
        let Some(tilts) = tilts else {
            ws::note(ui, t, "Reading the scan\u{2026}");
            return;
        };
        let ctx = ui.ctx().clone();
        let say = self.cut_say(idx);
        let over = |ll: [f64; 2]| Place::new(&tilts.sweeps, ll[0], ll[1]);
        // A cursor on the pin says nothing the pin does not.
        let on_pin = |cut: &Cut, p: &CutPoint| {
            pin.is_some_and(|pin| {
                let km = crate::geo::great_circle(cut.ground(p.along_km), pin.ll).0;
                km < 0.2 && (p.height_km - self.pin_height(idx, &pin)).abs() < 0.02
            })
        };
        let point = point.filter(|(cut, p)| !on_pin(cut, p));
        if let Some((cut, p)) = point {
            let ll = cut.ground(p.along_km);
            let at = (ll, p.height_km);
            let (value, detail) = self.say_reading(idx, &say, &over(ll), at, filled, &ctx);
            ui.label(ws::text(value, 15.0, t.text).strong());
            let antenna = self.antenna_msl_km(idx);
            let ground = self.ground_under(ll, &ctx);
            let height = f64::from(p.height_km);
            let mut words = super::section_window::altitudes(&say, height, antenna, ground);
            if !brief {
                words.push_str(&format!("\n{detail}"));
            }
            ws::note(ui, t, words);
        }
        if let Some(pin) = pin {
            self.pin_reading(idx, ui, t, &say, &over(pin.ll), (filled, brief));
        }
    }

    /// The same cut in numbers.
    fn inspect_numbers(&mut self, idx: usize, ui: &mut egui::Ui, t: &ws::Tokens) {
        let (half_km, top_km) = self.smooth_vol_dims[idx]
            .map_or((230.0, VOL3D_TOP_KM), |(_, _, half, top, _)| (half, top));
        let bearing = self.views[idx].camera.bearing;
        let m = &mut self.views[idx].map_3d;
        let km = |v: &mut f32,
                  scale: f32,
                  range: std::ops::RangeInclusive<f32>,
                  name: &str,
                  ui: &mut egui::Ui| {
            let mut x = *v * scale;
            let drag = egui::DragValue::new(&mut x)
                .range(*range.start() * scale..=*range.end() * scale)
                .speed(scale / 300.0)
                .max_decimals(1)
                .suffix(" km");
            if ui.add(drag).named(name).changed() {
                *v = x / scale;
            }
        };
        ws::prop_row(ui, t, "Altitudes", |ui| {
            let [.., z0, z1] = &mut m.clip;
            km(
                z0,
                top_km,
                0.0..=(*z1 - 0.02).max(0.0),
                "Bottom, km above the radar",
                ui,
            );
            ui.label("to");
            km(
                z1,
                top_km,
                (*z0 + 0.02).min(1.0)..=1.0,
                "Top, km above the radar",
                ui,
            );
        });
        let mut on = m.plane.is_some();
        ui.horizontal(|ui| {
            if ui.checkbox(&mut on, "Cut").changed() {
                m.plane = on.then_some(VerticalPlane {
                    bearing_deg: bearing.rem_euclid(360.0),
                    offset: 0.0,
                    thickness: None,
                });
            }
            if let Some(p) = &mut m.plane {
                let mut slab = p.thickness.is_some();
                if ui
                    .checkbox(&mut slab, "Slice")
                    .on_hover_text("Keep only a slice around the cut")
                    .changed()
                {
                    p.thickness = slab.then_some((5.0 / half_km).clamp(0.02, 1.0));
                }
                if let Some(thick) = &mut p.thickness {
                    km(thick, half_km, 0.02..=1.0, "Half the slice's thickness", ui);
                }
            }
        });
        if let Some(p) = &mut m.plane {
            ws::prop_row(ui, t, "Faces", |ui| {
                ui.add(
                    egui::DragValue::new(&mut p.bearing_deg)
                        .range(0.0..=360.0)
                        .suffix("°")
                        .max_decimals(0),
                )
                .named("Bearing the cut faces, degrees");
                if ui.button("Me").named("Turn the cut to face me").clicked() {
                    p.bearing_deg = bearing.rem_euclid(360.0);
                }
            });
            ws::prop_row(ui, t, "Moved by", |ui| {
                km(
                    &mut p.offset,
                    half_km,
                    -1.0..=1.0,
                    "Cut's distance from the middle",
                    ui,
                );
                for (name, step) in [("−", -2.0f32), ("+", 2.0)] {
                    let button = egui::Button::new(name).min_size(egui::vec2(28.0, 0.0));
                    let said = if step < 0.0 {
                        "Bring the cut 2 km nearer"
                    } else {
                        "Push the cut 2 km farther"
                    };
                    if ui.add(button).named(said).clicked() {
                        p.offset = (p.offset + step / half_km).clamp(-1.0, 1.0);
                    }
                }
            });
            if let Some(at) = &mut m.cut_point {
                ws::prop_row(ui, t, "Cursor", |ui| {
                    km(
                        &mut at.along_km,
                        1.0,
                        -half_km * 1.42..=half_km * 1.42,
                        "Along the cut",
                        ui,
                    );
                    km(
                        &mut at.height_km,
                        1.0,
                        0.0..=top_km,
                        "Height above the radar",
                        ui,
                    );
                });
            }
        }
    }

    fn pin_buttons(&mut self, idx: usize, ui: &mut egui::Ui, cut: Option<&Cut>) {
        if let (Some(cut), Some(p)) = (cut, self.views[idx].map_3d.cut_point) {
            let hint = "Keep reading this place while the view, the cut and the scan change";
            if ui.button("Pin").on_hover_text(hint).clicked() {
                self.pin_at(idx, cut.ground(p.along_km), p.height_km);
            }
        }
        if let Some(pin) = self.views[idx].map_3d.pin {
            if ui.button("Cut through the pin").clicked() {
                self.cut_through(idx, &pin);
            }
            if ui.button("Unpin").clicked() {
                self.views[idx].map_3d.pin = None;
            }
        }
    }

    /// Move the cut, as it faces, onto the pinned place, with its cursor there.
    fn cut_through(&mut self, idx: usize, pin: &Pin) {
        if self.views[idx].map_3d.plane.is_none() {
            self.reset_cut(idx);
        }
        let Some(cut) = self.cut_of(idx) else { return };
        let (along_km, out) = cut.along_and_out(pin.ll);
        let height_km = self.pin_height(idx, pin);
        let m = &mut self.views[idx].map_3d;
        if let Some(p) = &mut m.plane {
            p.offset = (out / cut.half_km).clamp(-1.0, 1.0);
        }
        m.cut_point = Some(CutPoint {
            along_km,
            height_km,
        });
    }

    /// A cut through the pin that is turned swings about it.
    fn keep_through_pin(&mut self, idx: usize, was: Option<VerticalPlane>) {
        let m = &self.views[idx].map_3d;
        let (Some(pin), Some(was), Some(now)) = (m.pin, was, m.plane) else {
            return;
        };
        if was.bearing_deg == now.bearing_deg || was.offset != now.offset {
            return;
        }
        let Some(cut) = self.cut_of(idx) else { return };
        let out = Cut { plane: was, ..cut }.along_and_out(pin.ll).1;
        if (out - was.offset * cut.half_km).abs() < 0.3 {
            self.cut_through(idx, &pin);
        }
    }

    /// The whole altitudes and a cut through the middle, facing the viewer.
    fn reset_cut(&mut self, idx: usize) {
        let bearing_deg = self.views[idx].camera.bearing.rem_euclid(360.0);
        let m = &mut self.views[idx].map_3d;
        m.clip = WHOLE;
        m.cut_point = None;
        m.plane = Some(VerticalPlane {
            bearing_deg,
            offset: 0.0,
            thickness: None,
        });
    }

    /// Km along the cut nearest the middle of the map.
    fn cut_middle(&self, idx: usize, cut: &Cut) -> f32 {
        let c = self.views[idx].camera.center;
        let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
        cut.along_and_out([lon, lat]).0
    }

    /// How much ground the pane is wide, km.
    fn view_km(&self, idx: usize, vp: (f32, f32)) -> f32 {
        let cam = &self.views[idx].camera;
        let lat = crate::render::mercator::world_to_lonlat(cam.center.0, cam.center.1).1;
        (f64::from(vp.0) / km_to_px(cam, lat)) as f32
    }

    /// What the beams measured, painted on the cut itself, seen from its open side. A device
    /// without solid volumes gets it too, over the whole tilts.
    fn cut_face(
        &self,
        idx: usize,
        cut: &Cut,
        painter: &egui::Painter,
        at: impl Fn(f32, f32) -> Option<egui::Pos2>,
    ) {
        let v = &self.views[idx];
        let Some(d) = &self.cut_panels[idx].drawn else {
            return;
        };
        // Never one scan's face under another's time.
        let shown = self.shown_volume_key(idx);
        if shown.is_none_or(|k| !d.key.tilts.is_of(&k)) {
            return;
        }
        let toward = (v.camera.bearing - cut.plane.bearing_deg)
            .to_radians()
            .cos();
        let solid = v.map_3d.representation.smooth_moment().is_some();
        if solid && toward < 0.1 {
            return;
        }
        const N: (u32, u32) = (24, 6);
        let [.., z0, z1] = v.map_3d.clip;
        let mut mesh = egui::Mesh::with_texture(d.face.id());
        for r in 0..=N.1 {
            let up = z0 + (z1 - z0) * r as f32 / N.1 as f32;
            for c in 0..=N.0 {
                let x = c as f32 / N.0 as f32;
                let along = d.span.0 + (d.span.1 - d.span.0) * x;
                let Some(pos) = at(along, up * cut.top_km) else {
                    return; // behind the eye
                };
                mesh.vertices.push(egui::epaint::Vertex {
                    pos,
                    uv: egui::pos2(x, 1.0 - up),
                    color: egui::Color32::WHITE,
                });
            }
        }
        let w = N.0 + 1;
        for r in 0..N.1 {
            for c in 0..N.0 {
                let i = r * w + c;
                mesh.indices
                    .extend([i, i + 1, i + w, i + 1, i + w + 1, i + w]);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    }

    /// The cut's outline and cursor in the scene, and the handle that slides it over the ground.
    fn cut_handle(
        &mut self,
        idx: usize,
        cut: &Cut,
        prect: egui::Rect,
        vp: (f32, f32),
        ctx: &egui::Context,
    ) {
        let cam = self.views[idx].camera;
        let vex = f64::from(self.views[idx].map_3d.vertical_exaggeration);
        let antenna = self.antenna_km(idx);
        let at = |along: f32, km: f32| {
            let ll = cut.ground(along);
            crate::render3d::lonlat_alt_screen(&cam, vp, ll[0], ll[1], antenna + f64::from(km), vex)
                .map(|p| prect.min + egui::vec2(p.0, p.1))
        };
        let layer = egui::LayerId::new(egui::Order::Background, egui::Id::new(("cut", idx)));
        let painter = ctx.layer_painter(layer).with_clip_rect(prect);
        self.cut_face(idx, cut, &painter, at);
        let middle = self.cut_middle(idx, cut);
        if let Some((lo, hi)) = cut.window(middle, self.view_km(idx, vp)) {
            let [.., z0, z1] = self.views[idx].map_3d.clip;
            for km in [z0 * cut.top_km, z1 * cut.top_km] {
                let line: Vec<_> = (0..=16)
                    .filter_map(|i| at(lo + (hi - lo) * i as f32 / 16.0, km))
                    .collect();
                painter.add(egui::Shape::line(line, egui::Stroke::new(1.5, CUT)));
            }
        }
        if let Some(p) = self.views[idx].map_3d.cut_point {
            if let (Some(ground), Some(point)) = (at(p.along_km, 0.0), at(p.along_km, p.height_km))
            {
                let line = egui::Stroke::new(1.5, CURSOR);
                painter.line_segment([ground, point], line);
                painter.circle_filled(ground, 3.0, CURSOR);
                painter.circle_stroke(point, 7.0, egui::Stroke::new(4.0, egui::Color32::BLACK));
                painter.circle_stroke(point, 7.0, egui::Stroke::new(2.0, CURSOR));
            }
        }
        // The handle stands on the cut's ground line, as near the map's middle as is in reach.
        let Some((lo, hi)) = cut.window(middle, self.view_km(idx, vp)) else {
            return;
        };
        let inner = prect.shrink(24.0);
        let card = self.cut_panels[idx].card.unwrap_or(egui::Rect::NOTHING);
        let reach = |p: &egui::Pos2| inner.contains(*p) && !card.expand(22.0).contains(*p);
        let centre = prect.center().x;
        let foot = (0..=24)
            .filter_map(|i| at(lo + (hi - lo) * i as f32 / 24.0, 0.0))
            .filter(reach)
            .min_by(|a, b| (a.x - centre).abs().total_cmp(&(b.x - centre).abs()));
        let Some(foot) = foot else { return };
        let size = egui::Vec2::splat(44.0);
        let moved = egui::Area::new(egui::Id::new(("cut_handle", idx)))
            .order(egui::Order::Middle)
            .fixed_pos(foot - size / 2.0)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::drag());
                let resp = resp.named("Drag to slide the cut");
                let live = resp.dragged() || resp.hovered();
                let painter = ui.painter();
                painter.circle_filled(
                    rect.center(),
                    if live { 13.0 } else { 11.0 },
                    egui::Color32::from_black_alpha(190),
                );
                painter.circle_stroke(rect.center(), 11.0, egui::Stroke::new(2.0, CUT));
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    ph::DOTS_SIX_VERTICAL,
                    egui::FontId::proportional(14.0),
                    CUT,
                );
                resp.dragged().then(|| resp.drag_delta())
            })
            .inner;
        let Some(delta) = moved.filter(|d| *d != egui::Vec2::ZERO) else {
            return;
        };
        let ground = |p: egui::Pos2| {
            let w = cam.screen_to_world((p.x - prect.left(), p.y - prect.top()), vp);
            let (lon, lat) = crate::render::mercator::world_to_lonlat(w.0, w.1);
            cut.along_and_out([lon, lat]).1
        };
        // By the change over the ground, so the handle's own size never makes the cut jump.
        let by = ground(foot + delta) - ground(foot);
        if let Some(p) = &mut self.views[idx].map_3d.plane {
            p.offset = (p.offset + by / cut.half_km).clamp(-1.0, 1.0);
        }
    }

    /// The cut's line on the ground when nothing is being inspected: ties the 3D view's cut back
    /// to geographic context. ObservedSweeps draws gates, with no box for a plane to cut.
    pub(crate) fn paint_cut_line(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let m = &self.views[idx].map_3d;
        if !m.enabled || m.inspect || m.representation == Map3dRepresentation::ObservedSweeps {
            return;
        }
        let (Some(plane), Some((_, _, half_km, _, _)), Some(center)) = (
            m.plane,
            self.smooth_vol_dims[idx],
            self.smooth_box_center(idx),
        ) else {
            return;
        };
        let (a, b) = crate::render3d::plane_ground_track(plane, center, half_km);
        let screen = |ll: [f64; 2]| {
            let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
            let (sx, sy) = cam.world_to_screen(w, vp);
            egui::pos2(prect.left() + sx, prect.top() + sy)
        };
        painter.line_segment([screen(a), screen(b)], egui::Stroke::new(2.0, CUT));
    }

    /// Keep each pane's 3D camera and cut in the settings once they settle.
    pub(crate) fn keep_volume_views(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_down() || i.any_touches()) {
            return;
        }
        let mut changed = false;
        for (i, v) in self.views.iter().enumerate() {
            let now = SavedVolumeView::of(v);
            let kept = self.settings.volume_views.get(i).copied();
            if kept.unwrap_or_default() == now || self.obs_mode {
                continue;
            }
            let kept = &mut self.settings.volume_views;
            if kept.len() <= i {
                kept.resize(i + 1, SavedVolumeView::default());
            }
            kept[i] = now;
            changed = true;
        }
        if changed {
            self.settings.save();
        }
    }
}

/// A control's size for a mouse, or for a finger on a phone or tablet.
fn finger(mouse: f32, finger: f32) -> f32 {
    if crate::platform::phone_layout() {
        finger
    } else {
        ws::touch_size(mouse, finger)
    }
}

/// An icon button a finger can hit.
fn tap_glyph(ui: &mut egui::Ui, t: &ws::Tokens, glyph: &str, name: &str) -> egui::Response {
    let side = finger(24.0, 40.0);
    let text = egui::RichText::new(glyph).size(16.0).color(t.text);
    ui.add(
        egui::Button::new(text)
            .frame(false)
            .min_size(egui::vec2(side, side)),
    )
    .named(name)
}

/// Pixels per km of ground at `lat`.
fn km_to_px(cam: &crate::render::mercator::Camera, lat: f64) -> f64 {
    crate::render::mercator::Camera::world_units_per_metre(lat) * 1_000.0 / cam.world_per_pixel()
}

/// Km east and north of the map's middle that `ll` is drawn at.
fn local_km(cam: &crate::render::mercator::Camera, ll: [f64; 2]) -> (f64, f64) {
    let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
    let dx = (w.0 - cam.center.0 + 0.5).rem_euclid(1.0) - 0.5;
    let px = cam.world_per_pixel() * km_to_px(cam, ll[1]);
    (dx / px, (cam.center.1 - w.1) / px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(bearing: f32, offset: f32) -> Cut {
        Cut {
            plane: VerticalPlane {
                bearing_deg: bearing,
                offset,
                thickness: None,
            },
            center: [-97.3, 35.3],
            half_km: 100.0,
            top_km: 18.0,
        }
    }

    #[test]
    fn the_cut_spans_its_box_and_no_more() {
        let near = |a: Option<(f32, f32)>, lo: f32, hi: f32| {
            let (x, y) = a.unwrap();
            assert!((x - lo).abs() < 0.1 && (y - hi).abs() < 0.1, "{a:?}");
        };
        near(cut(0.0, 0.0).span(), -100.0, 100.0);
        near(cut(90.0, 0.5).span(), -100.0, 100.0);
        near(cut(45.0, 0.0).span(), -141.42, 141.42);
        // Half a box out on the diagonal: shorter, by as much on each side.
        near(cut(45.0, 0.5).span(), -91.42, 91.42);
        near(cut(0.0, 0.0).window(95.0, 40.0), 60.0, 100.0);
    }

    #[test]
    fn a_place_on_the_cut_is_found_again() {
        for bearing in [0.0, 30.0, 200.0] {
            let c = cut(bearing, 0.3);
            let (along, out) = c.along_and_out(c.ground(42.0));
            assert!((along - 42.0).abs() < 0.3, "{bearing}: {along}");
            assert!((out - 30.0).abs() < 0.3, "{bearing}: {out}");
        }
        // Facing north, right is east.
        assert!(cut(0.0, 0.0).ground(10.0)[0] > -97.3);
    }

    #[test]
    fn a_damaged_saved_view_is_bounded() {
        let mut v = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.5, 35.3, 8.0));
        SavedVolumeView {
            pitch: f32::NAN,
            bearing: 9e9,
            vertical: -3.0,
            clip: [0.9, 0.1, f32::INFINITY, -2.0, 0.0, 5.0],
            cut: Some([f32::NAN, 40.0]),
            slab: Some(-1.0),
            inspect: true,
            small: false,
            measured: None,
            pin: Some(Pin {
                ll: [f64::NAN, 35.0],
                msl_km: 3.0,
            }),
        }
        .apply(&mut v);
        assert_eq!(v.map_3d.last_camera, Some((50.0, 180.0)));
        assert!(v.map_3d.measured && v.map_3d.pin.is_none());
        assert_eq!(v.map_3d.vertical_exaggeration, 1.0);
        assert_eq!(v.map_3d.clip, [0.1, 0.9, 0.0, 0.0, 0.0, 1.0]);
        let p = v.map_3d.plane.unwrap();
        assert_eq!(
            (p.bearing_deg, p.offset, p.thickness),
            (0.0, 1.0, Some(0.02))
        );
    }
}
