//! Vertically pointing view: a time × height panel of one stare sweep from a file, as measured.
//!
//! A profiler's rays all look up the same line, so neither the map nor the RHI panel can show
//! them. This panel reads the file's own rays ([`wxdata::profiler::Profile::panel`]): each
//! column is the ray nearest its time, each row the gate under its height; the hover names
//! that native gate, and the source page beside it says what the file said.

use crate::ui::rhi_window::slot_moment;
use std::sync::Arc;
use wxdata::radar_file::OpenedRhi;

/// One file's profiler view: which stare sweep and field, and the panel's height.
pub struct ProfileView {
    pub file: String,
    pub opened: Arc<OpenedRhi>,
    pub profile: usize,
    pub field: usize,
    pub top_km: f32,
    pub raise: u8,
    tex: Option<((usize, usize, u32), egui::TextureHandle)>,
}

impl ProfileView {
    pub fn new(file: String, opened: Arc<OpenedRhi>) -> Self {
        let top_km = opened
            .profiles
            .first()
            .map_or(12.0, |p| (p.top_km() as f32).clamp(0.2, 20.0));
        ProfileView {
            file,
            opened,
            profile: 0,
            field: 0,
            top_km,
            raise: 3,
            tex: None,
        }
    }

    pub fn has_panel(&self) -> bool {
        self.tex.is_some()
    }
}

const TITLE: &str = "Vertically pointing";
const COLS: usize = 480;
const ROWS: usize = 200;

fn hms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.format("%H:%M:%S%.3f").to_string())
        .unwrap_or_default()
}

/// The hover line for `time_ms` and `height_km` above the antenna.
pub fn readout(
    p: &wxdata::profiler::Profile,
    field: usize,
    time_ms: i64,
    height_km: f64,
) -> String {
    let unit = p
        .sweep
        .fields
        .get(field)
        .map_or("", |f| slot_moment(f.slot).units());
    match p.gate_at(field, time_ms, height_km) {
        None => format!(
            "{} UTC, {height_km:.2} km up: no ray within {:.1} s or no gate here",
            hms(time_ms),
            p.ray_tolerance_ms() as f64 / 1000.0
        ),
        Some(g) => {
            format!(
            "ray {} ({} UTC, el {:.2}°) gate {}: range {:.3} km, {:.3} km above the antenna — {}",
            g.ray + 1,
            hms(g.time_ms),
            g.elevation_deg,
            g.gate + 1,
            g.range_km,
            g.height_km,
            g.value
                .map_or("no value in the file".to_string(), |v| format!("{v:.2} {unit}"))
        )
        }
    }
}

/// Show the window; `false` once closed.
pub fn show(
    ctx: &egui::Context,
    v: &mut ProfileView,
    drawer: &mut crate::ui::drawer::Drawer,
) -> bool {
    let mut open = true;
    if v.opened.profiles.is_empty() {
        return false;
    }
    if v.raise > 0 {
        v.raise -= 1;
        drawer.raise(TITLE);
    }
    let Some(window) = drawer.page_sized(
        ctx,
        TITLE,
        &mut open,
        false,
        620.0,
        egui::Window::new(TITLE),
    ) else {
        return open;
    };
    window.show(ctx, |ui| {
        let r = &v.opened.record;
        ui.add(
            egui::Label::new(format!(
                "{} · {} · {} ({:.4}, {:.4}, {:.0} m) · {}",
                v.file,
                r.format.label(),
                r.source_id,
                r.lat,
                r.lon,
                r.height_m,
                r.time.format("%Y-%m-%d %H:%M:%S UTC")
            ))
            .wrap(),
        );
        let profiles = &v.opened.profiles;
        v.profile = v.profile.min(profiles.len() - 1);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("profile_sweep")
                .selected_text(label(&profiles[v.profile]))
                .show_ui(ui, |ui| {
                    for (i, p) in profiles.iter().enumerate() {
                        ui.selectable_value(&mut v.profile, i, label(p));
                    }
                });
            let p = &profiles[v.profile];
            v.field = v.field.min(p.sweep.fields.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("profile_field")
                .selected_text(p.field_names().get(v.field).copied().unwrap_or("—"))
                .show_ui(ui, |ui| {
                    for (i, name) in p.field_names().into_iter().enumerate() {
                        ui.selectable_value(&mut v.field, i, name);
                    }
                });
        });
        ui.add(
            egui::Slider::new(&mut v.top_km, 0.1..=20.0)
                .logarithmic(true)
                .text("km top"),
        );
        let p = &profiles[v.profile];
        let (t0, t1) = p.time_span_ms();
        let key = (v.profile, v.field, v.top_km.to_bits());
        if v.tex.as_ref().is_none_or(|(k, _)| *k != key) {
            if let Some(cs) = p.panel(v.field, COLS, ROWS, v.top_km) {
                let slot = p.sweep.fields[v.field].slot;
                let img = crate::ui::xsection_window::to_image(
                    &cs,
                    crate::colormap::default_table(slot_moment(slot)),
                );
                v.tex = Some((
                    key,
                    ui.ctx()
                        .load_texture("profile_panel", img, egui::TextureOptions::NEAREST),
                ));
            }
        }
        if let Some((_, tex)) = &v.tex {
            let w = ui.available_width().max(200.0);
            let size = egui::vec2(w, w * ROWS as f32 / COLS as f32);
            let resp = ui.add(egui::Image::new((tex.id(), size)).sense(egui::Sense::hover()));
            let rect = resp.rect;
            let pa = ui.painter_at(rect.expand(1.0));
            let axis = egui::Color32::from_gray(170);
            let font = egui::FontId::proportional(11.0);
            pa.text(
                rect.left_bottom() + egui::vec2(4.0, -2.0),
                egui::Align2::LEFT_BOTTOM,
                hms(t0),
                font.clone(),
                axis,
            );
            pa.text(
                rect.right_bottom() + egui::vec2(-4.0, -2.0),
                egui::Align2::RIGHT_BOTTOM,
                hms(t1),
                font.clone(),
                axis,
            );
            pa.text(
                rect.left_top() + egui::vec2(4.0, 2.0),
                egui::Align2::LEFT_TOP,
                format!("{:.2} km", v.top_km),
                font,
                axis,
            );
            if let Some(pos) = resp.hover_pos() {
                let t = t0
                    + (f64::from((pos.x - rect.left()) / rect.width()) * (t1 - t0) as f64) as i64;
                let h = f64::from(v.top_km) * f64::from((rect.bottom() - pos.y) / rect.height());
                ui.label(readout(p, v.field, t, h));
            } else {
                ui.weak("Hover the panel to read the native gate under the pointer.");
            }
        }
        ui.weak(format!(
            "{} rays over {:.0} s at a mean {:.1}° elevation, {} gates of {:.0} m to {:.2} km up. \
             Time runs left to right; heights are above the antenna. Empty: no ray within {:.1} s \
             or no gate.",
            p.rays().len(),
            (t1 - t0) as f64 / 1000.0,
            p.mean_elevation_deg(),
            p.sweep.gates,
            p.sweep.gate_m,
            p.top_km(),
            p.ray_tolerance_ms() as f64 / 1000.0
        ));
        egui::CollapsingHeader::new("What the file said")
            .id_salt("profile_source")
            .show(ui, |ui| {
                for n in &r.notes {
                    ui.weak(n);
                }
                for m in &r.missing {
                    ui.weak(m);
                }
                for (k, val) in r.attributes.iter().take(40) {
                    ui.weak(format!("{k} = {val}"));
                }
            });
    });
    open
}

fn label(p: &wxdata::profiler::Profile) -> String {
    let (t0, t1) = p.time_span_ms();
    format!("Sweep {} · {}–{} UTC", p.number, hms(t0), hms(t1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::polar_build::{Field, PolarSweep, Ray};

    #[test]
    fn the_readout_names_the_native_gate_or_says_none() {
        let p = wxdata::profiler::Profile::new(
            1,
            PolarSweep {
                fixed_angle: 90.0,
                rays: (0..10)
                    .map(|i| Ray {
                        time_ms: 1_765_000_000_000 + i * 1000,
                        azimuth: 0.0,
                        elevation: 90.0,
                    })
                    .collect(),
                gates: 4,
                first_gate_m: 100.0,
                gate_m: 100.0,
                fields: vec![Field {
                    slot: 0,
                    name: "DBZ".into(),
                    values: (0..40).map(|v| v as f32).collect(),
                }],
                positions: Vec::new(),
                mode: Some("vertical_pointing".into()),
            },
        );
        let line = readout(&p, 0, 1_765_000_003_000, 0.2);
        assert!(line.starts_with("ray 4 ("), "{line}");
        assert!(
            line.contains("gate 2") && line.contains("13.00 dBZ"),
            "{line}"
        );
        assert!(readout(&p, 0, 1_765_000_003_000, 5.0).contains("no gate here"));
    }
}
