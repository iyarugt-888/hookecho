//! Native RHI view: a range–height panel of one RHI sweep from a file, as measured.
//!
//! The plan-position views cannot show an RHI, and a section rebuilt from PPI tilts is a
//! different thing. This panel reads the file's own rays: each cell is the nearest measured ray
//! (within half the ray spacing) and the gate under it ([`wxdata::rhi::RhiSweep::section`]), the
//! hover names that native gate, and the source page beside it says what the file said.

use std::sync::Arc;
use wxdata::level2::Moment;
use wxdata::radar_file::OpenedRhi;

/// One file's RHI view: which sweep and field, and the panel's height.
pub struct RhiView {
    pub file: String,
    pub opened: Arc<OpenedRhi>,
    pub sweep: usize,
    pub field: usize,
    pub top_km: f32,
    /// Frames left to bring the page to the front: the import page raises itself when files
    /// are dropped, in the same frame this view first opens, so one try is not enough.
    pub raise: u8,
    /// What the last Save panel did, shown under the controls.
    pub saved: Option<String>,
    /// Set by Show on map; the app recentres the active pane on the sweep and clears it.
    pub show_on_map: bool,
    tex: Option<((usize, usize, u32), egui::TextureHandle)>,
}

impl RhiView {
    pub fn new(file: String, opened: Arc<OpenedRhi>) -> Self {
        let top_km = default_top(&opened);
        RhiView {
            file,
            opened,
            sweep: 0,
            field: 0,
            top_km,
            raise: 3,
            saved: None,
            show_on_map: false,
            tex: None,
        }
    }

    /// Whether a panel has been drawn for the current choice.
    pub fn has_panel(&self) -> bool {
        self.tex.is_some()
    }
}

/// A panel top that shows the first sweep: its reach (a zenith-crossing RHI rises as far as it
/// reaches), at most 12 km.
fn default_top(o: &OpenedRhi) -> f32 {
    o.sweeps
        .first()
        .map_or(12.0, |s| (s.max_range_km() as f32).clamp(0.5, 12.0))
}

/// The colour scale for a field the polar reader put in model slot `slot`.
pub fn slot_moment(slot: usize) -> Moment {
    match slot {
        1 => Moment::Velocity,
        2 => Moment::SpectrumWidth,
        3 => Moment::DifferentialReflectivity,
        4 => Moment::DifferentialPhase,
        5 => Moment::CorrelationCoefficient,
        _ => Moment::Reflectivity,
    }
}

const TITLE: &str = "Native RHI";
const COLS: usize = 480;
const ROWS: usize = 200;

/// The hover line for a point `ground_km` along (negative: far side) and `height_km` up.
pub fn readout(s: &wxdata::rhi::RhiSweep, field: usize, ground_km: f64, height_km: f64) -> String {
    let unit = s
        .sweep
        .fields
        .get(field)
        .map_or("", |f| slot_moment(f.slot).units());
    match s.gate_at(field, ground_km, height_km) {
        None => format!("{ground_km:.1} km, {height_km:.2} km up: no measured ray or gate here"),
        Some(g) => format!(
            "ray {} (el {:.2}°, az {:.1}°, {}) gate {}: slant {:.2} km, ground {:.2} km, \
             {:.2} km above the antenna — {}",
            g.ray + 1,
            g.elevation_deg,
            g.azimuth_deg,
            chrono::DateTime::from_timestamp_millis(g.time_ms)
                .map(|t| t.format("%H:%M:%S%.3f UTC").to_string())
                .unwrap_or_default(),
            g.gate + 1,
            g.slant_km,
            g.ground_km,
            g.height_km,
            g.value
                .map_or("no value in the file".to_string(), |v| format!(
                    "{v:.2} {unit}"
                ))
        ),
    }
}

/// Show the window; `false` once closed.
pub fn show(ctx: &egui::Context, v: &mut RhiView, drawer: &mut crate::ui::drawer::Drawer) -> bool {
    let mut open = true;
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
        let opened = v.opened.clone();
        let r = &opened.record;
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
        let sweeps = &opened.sweeps;
        v.sweep = v.sweep.min(sweeps.len().saturating_sub(1));
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("rhi_sweep")
                .selected_text(sweep_label(&sweeps[v.sweep]))
                .show_ui(ui, |ui| {
                    for (i, s) in sweeps.iter().enumerate() {
                        ui.selectable_value(&mut v.sweep, i, sweep_label(s));
                    }
                });
            let s = &sweeps[v.sweep];
            v.field = v.field.min(s.sweep.fields.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("rhi_field")
                .selected_text(s.field_names().get(v.field).copied().unwrap_or("—"))
                .show_ui(ui, |ui| {
                    for (i, name) in s.field_names().into_iter().enumerate() {
                        ui.selectable_value(&mut v.field, i, name);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::Slider::new(&mut v.top_km, 0.2..=20.0)
                    .logarithmic(true)
                    .text("km top"),
            );
            if ui
                .button("Show on map")
                .on_hover_text("Centre the active map pane on this sweep's line")
                .clicked()
            {
                v.show_on_map = true;
            }
            if ui
                .button("Save panel…")
                .on_hover_text(
                    "A PNG of this panel at 1200 × 500 with the file, sweep, field and what the \
                     file said written into it (PNG text \"HookEcho source\")",
                )
                .clicked()
            {
                let name = format!(
                    "{}-rhi-sweep{}.png",
                    v.file.rsplit_once('.').map_or(v.file.as_str(), |(b, _)| b),
                    v.opened.sweeps.get(v.sweep).map_or(0, |s| s.number)
                );
                v.saved = Some(match export_png(v) {
                    Err(e) => format!("Not saved: {e}"),
                    Ok(bytes) => match crate::dialog::save_bytes(&name, "png", &bytes) {
                        crate::dialog::Saved::Cancelled => String::new(),
                        crate::dialog::Saved::Where(w) => format!("Saved to {w}"),
                        crate::dialog::Saved::Failed(e) => format!("Not saved: {e}"),
                    },
                });
            }
        });
        if let Some(msg) = v.saved.as_ref().filter(|m| !m.is_empty()) {
            ui.weak(msg);
        }
        let s = &sweeps[v.sweep];
        let max_range = s.max_range_km();
        let start = s.panel_start_km(max_range);
        let key = (v.sweep, v.field, v.top_km.to_bits());
        if v.tex.as_ref().is_none_or(|(k, _)| *k != key) {
            if let Some(cs) = s.section(v.field, COLS, ROWS, max_range, v.top_km) {
                let slot = s.sweep.fields[v.field].slot;
                let img = crate::ui::xsection_window::to_image(
                    &cs,
                    crate::colormap::default_table(slot_moment(slot)),
                );
                v.tex = Some((
                    key,
                    ui.ctx()
                        .load_texture("rhi_panel", img, egui::TextureOptions::NEAREST),
                ));
            }
        }
        if let Some((_, tex)) = &v.tex {
            let w = ui.available_width().max(200.0);
            let size = egui::vec2(w, w * ROWS as f32 / COLS as f32);
            let resp = ui.add(egui::Image::new((tex.id(), size)).sense(egui::Sense::hover()));
            let rect = resp.rect;
            let p = ui.painter_at(rect.expand(1.0));
            let axis = egui::Color32::from_gray(170);
            let font = egui::FontId::proportional(11.0);
            // Antenna position and the ground distance ticks.
            let x_of =
                |km: f64| rect.left() + ((km - start) / (max_range - start)) as f32 * rect.width();
            p.line_segment(
                [
                    egui::pos2(x_of(0.0), rect.top()),
                    egui::pos2(x_of(0.0), rect.bottom()),
                ],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(60)),
            );
            let step = if max_range > 60.0 {
                20.0
            } else if max_range > 20.0 {
                10.0
            } else {
                5.0
            };
            let mut km = (start / step).ceil() * step;
            while km <= max_range {
                p.text(
                    egui::pos2(x_of(km), rect.bottom() - 2.0),
                    egui::Align2::CENTER_BOTTOM,
                    format!("{}", (km.abs() * 10.0).round() / 10.0),
                    font.clone(),
                    axis,
                );
                km += step;
            }
            p.text(
                rect.left_top() + egui::vec2(4.0, 2.0),
                egui::Align2::LEFT_TOP,
                format!("{:.1} km", v.top_km),
                font.clone(),
                axis,
            );
            if s.crosses_zenith() {
                p.text(
                    egui::pos2(rect.left() + 4.0, rect.bottom() - 16.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("az {:.0}° ←", (s.azimuth_deg() + 180.0).rem_euclid(360.0)),
                    font.clone(),
                    axis,
                );
            }
            p.text(
                egui::pos2(rect.right() - 4.0, rect.bottom() - 16.0),
                egui::Align2::RIGHT_BOTTOM,
                format!("→ az {:.0}°", s.azimuth_deg()),
                font,
                axis,
            );
            if let Some(pos) = resp.hover_pos() {
                let gx =
                    start + f64::from((pos.x - rect.left()) / rect.width()) * (max_range - start);
                let gy = f64::from(v.top_km) * f64::from((rect.bottom() - pos.y) / rect.height());
                ui.label(readout(s, v.field, gx, gy));
            } else {
                ui.weak("Hover the panel to read the native gate under the pointer.");
            }
        }
        let (lo, hi) = s.elevation_span();
        ui.weak(format!(
            "{} rays from {lo:.1}° to {hi:.1}°, {} gates of {:.0} m to {:.1} km. Heights are above \
             the antenna (4/3 earth). Empty cells: no measured ray within {:.2}° or no gate.",
            s.rays().len(),
            s.sweep.gates,
            s.sweep.gate_m,
            max_range,
            s.ray_tolerance_deg()
        ));
        egui::CollapsingHeader::new("What the file said")
            .id_salt("rhi_source")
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

/// Where the shown sweep lies on the map, `[lon, lat]` end to end: from the far end of a
/// horizon-to-horizon sweep (or the radar) out along the measured azimuth to the last gate.
pub fn map_line(v: &RhiView) -> Option<([f64; 2], [f64; 2])> {
    let s = v.opened.sweeps.get(v.sweep)?;
    let r = &v.opened.record;
    let site = [r.lon, r.lat];
    let reach = s.max_range_km();
    let az = f64::from(s.azimuth_deg());
    let near = s.panel_start_km(reach);
    let from = if near < 0.0 {
        crate::geo::destination_point(site, (az + 180.0).rem_euclid(360.0), -near)
    } else {
        site
    };
    Some((from, crate::geo::destination_point(site, az, reach)))
}

/// A camera that puts the whole sweep line ([`map_line`]) in the middle half of a pane about
/// `pane_px` across, at most zoom 12.
pub fn map_camera(v: &RhiView, pane_px: f64) -> Option<crate::render::mercator::Camera> {
    use crate::render::mercator::{lonlat_to_world, world_to_lonlat, Camera};
    let (a, b) = map_line(v)?;
    let (wa, wb) = (lonlat_to_world(a[0], a[1]), lonlat_to_world(b[0], b[1]));
    let extent = (wa.0 - wb.0).abs().max((wa.1 - wb.1).abs()).max(1e-7);
    let zoom = (pane_px * 0.5 / (256.0 * extent)).log2().clamp(2.0, 12.0);
    let (lon, lat) = world_to_lonlat((wa.0 + wb.0) / 2.0, (wa.1 + wb.1) / 2.0);
    Some(Camera::at_lonlat(lon, lat, zoom))
}

/// Pixel size of a saved panel: two and a half times the window's own grid.
const EXPORT_COLS: usize = 1200;
const EXPORT_ROWS: usize = 500;
/// The PNG text keyword the source stamp is written under.
pub const STAMP_KEY: &str = "HookEcho source";

/// The source stamp of the panel `v` shows: the file and its record, the sweep and field as
/// measured, the panel's extent, and what the file said (notes, missing values, attributes).
pub fn stamp(v: &RhiView) -> serde_json::Value {
    let r = &v.opened.record;
    let s = &v.opened.sweeps[v.sweep.min(v.opened.sweeps.len().saturating_sub(1))];
    let max_range = s.max_range_km();
    let (lo, hi) = s.elevation_span();
    let field = s.sweep.fields.get(v.field);
    serde_json::json!({
        "generator": format!("HookEcho {}", env!("CARGO_PKG_VERSION")),
        "view": "native RHI (nearest measured ray within half the ray spacing, no interpolation)",
        "file": v.file,
        "format": r.format.label(),
        "source_id": r.source_id,
        "site": {"lat": r.lat, "lon": r.lon, "height_m": r.height_m},
        "time": r.time.to_rfc3339(),
        "sweep": {
            "number": s.number,
            "azimuth_deg": s.azimuth_deg(),
            "file_fixed_angle_deg": s.fixed_azimuth_deg,
            "elevation_span_deg": [lo, hi],
            "rays": s.rays().len(),
            "gates": s.sweep.gates,
            "gate_m": s.sweep.gate_m,
        },
        "field": {
            "name": s.field_names().get(v.field).copied().unwrap_or(""),
            "units": field.map_or("", |f| slot_moment(f.slot).units()),
        },
        "panel": {
            "ground_km": [s.panel_start_km(max_range), max_range],
            "top_km_above_antenna": v.top_km,
            "pixels": [EXPORT_COLS, EXPORT_ROWS],
            "beam_model": "4/3 earth",
        },
        "notes": r.notes,
        "missing": r.missing,
        "attributes": r.attributes.iter().map(|(k, val)| [k, val]).collect::<Vec<_>>(),
    })
}

/// The panel `v` shows as a PNG, with [`stamp`] in a `tEXt` chunk under [`STAMP_KEY`].
pub fn export_png(v: &RhiView) -> anyhow::Result<Vec<u8>> {
    let s = v
        .opened
        .sweeps
        .get(v.sweep)
        .ok_or_else(|| anyhow::anyhow!("no sweep to save"))?;
    let max_range = s.max_range_km();
    let cs = s
        .section(v.field, EXPORT_COLS, EXPORT_ROWS, max_range, v.top_km)
        .ok_or_else(|| anyhow::anyhow!("this field has nothing to draw"))?;
    let slot = s.sweep.fields[v.field].slot;
    let img = crate::ui::xsection_window::to_image(
        &cs,
        crate::colormap::default_table(slot_moment(slot)),
    );
    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        img.as_raw(),
        EXPORT_COLS as u32,
        EXPORT_ROWS as u32,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(with_text(&png, STAMP_KEY, &stamp(v).to_string()))
}

/// `png` with a `tEXt` chunk `key` = `text` inserted right after the header. PNG text is
/// Latin-1, so anything outside it is written as JSON's own `\uXXXX` escape, which the stamp
/// (JSON, where such characters only occur inside strings) reads back unchanged.
fn with_text(png: &[u8], key: &str, text: &str) -> Vec<u8> {
    let latin1: Vec<u8> = text
        .chars()
        .flat_map(|c| match u8::try_from(u32::from(c)) {
            Ok(b) if b != 0 => vec![b],
            _ => c
                .encode_utf16(&mut [0; 2])
                .iter()
                .flat_map(|u| format!("\\u{u:04x}").into_bytes())
                .collect(),
        })
        .collect();
    let mut data = key.as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(&latin1);
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    let mut body = b"tEXt".to_vec();
    body.extend_from_slice(&data);
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&crc32(&body).to_be_bytes());
    // Signature (8) + IHDR (4 length + 4 type + 13 data + 4 CRC).
    let at = 8 + 25;
    let mut out = png[..at].to_vec();
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[at..]);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// The `tEXt` chunk `key` of a PNG, if it has one.
pub fn png_text(png: &[u8], key: &str) -> Option<String> {
    let mut i = 8;
    while i + 12 <= png.len() {
        let len = u32::from_be_bytes(png[i..i + 4].try_into().ok()?) as usize;
        let kind = &png[i + 4..i + 8];
        let data = png.get(i + 8..i + 8 + len)?;
        if kind == b"tEXt" {
            if let Some(z) = data.iter().position(|&b| b == 0) {
                if &data[..z] == key.as_bytes() {
                    return Some(data[z + 1..].iter().map(|&b| b as char).collect());
                }
            }
        }
        i += 12 + len;
    }
    None
}

fn sweep_label(s: &wxdata::rhi::RhiSweep) -> String {
    format!(
        "Sweep {} · az {:.1}° (file {:.1}°)",
        s.number,
        s.azimuth_deg(),
        s.fixed_azimuth_deg
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(path: &str) -> OpenedRhi {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../wxdata")
            .join(path);
        wxdata::radar_file::open_rhi(std::fs::read(&p).unwrap(), "f").unwrap()
    }

    #[test]
    fn the_readout_names_the_native_gate_or_says_none() {
        let o = opened("tests/data/pyart/example_cfradial_rhi.nc");
        let s = &o.sweeps[0];
        // Along the 10° ray at 9 km slant.
        let g = wxdata::xsection::ground_from_slant_km(9.0, 10.085);
        let h = wxdata::xsection::beam_height_km(9.0, 10.085);
        let line = readout(s, 0, g, h);
        assert!(line.starts_with("ray 3 (el 10.09°"), "{line}");
        assert!(line.contains("gate 11"), "{line}");
        assert!(readout(s, 0, 300.0, 1.0).contains("no measured ray or gate"));
        assert_eq!(slot_moment(s.sweep.fields[0].slot), Moment::Reflectivity);
    }

    #[test]
    fn the_map_line_runs_from_the_radar_along_the_measured_azimuth() {
        let o = Arc::new(opened("tests/data/pyart/example_cfradial_rhi.nc"));
        let v = RhiView::new("f".into(), o.clone());
        let (a, b) = map_line(&v).unwrap();
        let s = &o.sweeps[0];
        let site = [o.record.lon, o.record.lat];
        let reach = s.max_range_km();
        let (out_km, out_brg) = crate::geo::great_circle(site, b);
        assert!((out_km - reach).abs() < 0.05, "{out_km} vs {reach}");
        let d = (out_brg - f64::from(s.azimuth_deg())).rem_euclid(360.0);
        assert!(d.min(360.0 - d) < 0.1, "{out_brg}");
        // A horizon-to-horizon sweep starts on the far side, as far as it reaches there.
        if s.crosses_zenith() {
            let back = crate::geo::great_circle(site, a).0;
            assert!((back + s.panel_start_km(reach)).abs() < 0.05);
        } else {
            assert_eq!(a, site);
        }
    }

    #[test]
    fn show_on_map_frames_the_whole_line() {
        let o = Arc::new(opened("tests/data/pyart/example_cfradial_rhi.nc"));
        let v = RhiView::new("f".into(), o);
        let (a, b) = map_line(&v).unwrap();
        let cam = map_camera(&v, 800.0).unwrap();
        let px = |ll: [f64; 2]| {
            let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
            let (sx, sy) = cam.world_to_screen(w, (800.0, 800.0));
            (sx, sy)
        };
        for (x, y) in [px(a), px(b)] {
            assert!(
                (150.0..=650.0).contains(&x) && (150.0..=650.0).contains(&y),
                "{x} {y}"
            );
        }
        let (xa, ya) = px(a);
        let (xb, yb) = px(b);
        assert!((xa - xb).hypot(ya - yb) > 150.0, "the line is not a dot");
    }

    #[test]
    fn a_saved_panel_is_a_png_that_carries_its_source() {
        let o = Arc::new(opened("tests/data/pyart/example_cfradial_rhi.nc"));
        let v = RhiView::new("example_cfradial_rhi.nc".into(), o.clone());
        let png = export_png(&v).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (1200, 500));
        let text = png_text(&png, STAMP_KEY).expect("stamp chunk");
        let j: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(j["file"], "example_cfradial_rhi.nc");
        assert_eq!(j["format"], o.record.format.label());
        assert_eq!(j["source_id"], o.record.source_id.as_str());
        assert_eq!(j["sweep"]["number"], o.sweeps[0].number);
        assert_eq!(j["sweep"]["rays"], o.sweeps[0].rays().len());
        assert!(j["view"].as_str().unwrap().contains("no interpolation"));
        // Not every pixel is the empty colour: the panel has data in it.
        let rgba = img.to_rgba8();
        assert!(rgba.pixels().any(|p| p.0 != [18, 18, 18, 255]));
        assert!(png_text(&png, "nope").is_none());
        if let Ok(dir) = std::env::var("HOOKECHO_RHI_EXPORT_DIR") {
            std::fs::write(std::path::Path::new(&dir).join("rhi-export.png"), &png).unwrap();
        }
        // The chunk CRC is the standard one (zlib's check value for "123456789").
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
