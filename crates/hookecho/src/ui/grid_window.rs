//! Projected grid view: one horizontal level of a gridded radar file, as the file holds it.
//!
//! A grid's values were interpolated by the tool that made it; this view draws its native cells
//! (north up, one pixel block per cell), names the cell under the pointer with its place and
//! height, and states the height datum and how much of the level holds data. It is a type of its
//! own, not a radar frame: nothing is put on the timeline or re-sampled into rays.

use crate::ui::rhi_window::slot_moment;
use std::sync::Arc;
use wxdata::grid::Grid;
use wxdata::radar_file::OpenedGrid;

pub struct GridView {
    pub file: String,
    pub opened: Arc<OpenedGrid>,
    pub field: usize,
    pub level: usize,
    pub raise: u8,
    tex: Option<((usize, usize), egui::TextureHandle)>,
}

impl GridView {
    pub fn new(file: String, opened: Arc<OpenedGrid>) -> Self {
        // Start on the lowest level that holds data.
        let level = (0..opened.grid.z.len())
            .find(|&k| opened.grid.coverage(0, k) > 0.0)
            .unwrap_or(0);
        GridView {
            file,
            opened,
            field: 0,
            level,
            raise: 3,
            tex: None,
        }
    }

    pub fn has_panel(&self) -> bool {
        self.tex.is_some()
    }
}

const TITLE: &str = "Projected grid";

/// The colour scale for a grid field, by its name.
pub fn field_moment(name: &str) -> wxdata::level2::Moment {
    slot_moment(wxdata::polar_build::slot_for(None, name).unwrap_or(0))
}

/// One level of a field as an image, north at the top.
pub fn level_image(g: &Grid, field: usize, k: usize) -> Option<egui::ColorImage> {
    let (nx, ny, _) = g.dims();
    let level = g.level(field, k)?;
    let table = crate::colormap::default_table(field_moment(&g.fields[field].name));
    let north_first = g.y[ny - 1] > g.y[0];
    let mut buf = vec![0u8; nx * ny * 4];
    for row in 0..ny {
        let j = if north_first { ny - 1 - row } else { row };
        for i in 0..nx {
            let v = level[j * nx + i];
            let rgba = if v.is_finite() {
                table.sample(v).unwrap_or([18, 18, 18, 255])
            } else {
                [18, 18, 18, 255]
            };
            buf[(row * nx + i) * 4..(row * nx + i) * 4 + 4].copy_from_slice(&rgba);
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([nx, ny], &buf))
}

/// The hover line for grid coordinates `x`, `y` on level `k`.
pub fn readout(g: &Grid, field: usize, x: f64, y: f64, k: usize) -> String {
    let unit = g.fields.get(field).map_or("", |f| f.units.as_str());
    match g.cell_at(field, x, y, k) {
        None => "outside the grid".into(),
        Some(c) => {
            let place = g
                .lat_lon(c.x, c.y)
                .map(|(la, lo)| format!("{la:.4}, {lo:.4}"))
                .unwrap_or_else(|| "projection not placed".into());
            let xy = if g.projection == wxdata::grid::Projection::LatLon {
                format!("{:.4}°E, {:.4}°N", c.x, c.y)
            } else {
                format!("{:.1} km E, {:.1} km N", c.x / 1000.0, c.y / 1000.0)
            };
            format!(
                "cell ({}, {}, {}) · {xy} ({place}) · {:.2} km up — {}",
                c.i + 1,
                c.j + 1,
                c.k + 1,
                c.z / 1000.0,
                c.value
                    .map_or("no value in the file".to_string(), |v| format!(
                        "{v:.2} {unit}"
                    ))
            )
        }
    }
}

/// Show the window; `false` once closed.
pub fn show(ctx: &egui::Context, v: &mut GridView, drawer: &mut crate::ui::drawer::Drawer) -> bool {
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
        560.0,
        egui::Window::new(TITLE),
    ) else {
        return open;
    };
    window.show(ctx, |ui| {
        let r = &v.opened.record;
        let g = &v.opened.grid;
        let (nx, ny, nz) = g.dims();
        ui.add(
            egui::Label::new(format!(
                "{} · {} · origin ({:.4}, {:.4}) · {}",
                v.file,
                r.object,
                g.origin_lat,
                g.origin_lon,
                g.time.format("%Y-%m-%d %H:%M:%S UTC")
            ))
            .wrap(),
        );
        v.field = v.field.min(g.fields.len() - 1);
        v.level = v.level.min(nz - 1);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("grid_field")
                .selected_text(&g.fields[v.field].name)
                .show_ui(ui, |ui| {
                    for (i, f) in g.fields.iter().enumerate() {
                        ui.selectable_value(&mut v.field, i, &f.name);
                    }
                });
            if nz > 1 {
                ui.add(
                    egui::Slider::new(&mut v.level, 0..=nz - 1)
                        .custom_formatter(|k, _| format!("{:.2} km", g.z[k as usize] / 1000.0))
                        .text("level"),
                );
            }
        });
        let key = (v.field, v.level);
        if v.tex.as_ref().is_none_or(|(k, _)| *k != key) {
            if let Some(img) = level_image(g, v.field, v.level) {
                v.tex = Some((
                    key,
                    ui.ctx()
                        .load_texture("grid_level", img, egui::TextureOptions::NEAREST),
                ));
            }
        }
        if let Some((_, tex)) = &v.tex {
            let w = ui.available_width().max(200.0);
            let size = egui::vec2(w, w * ny as f32 / nx as f32);
            let resp = ui.add(egui::Image::new((tex.id(), size)).sense(egui::Sense::hover()));
            let rect = resp.rect;
            if let Some(pos) = resp.hover_pos() {
                let fx = f64::from((pos.x - rect.left()) / rect.width());
                let fy = f64::from((pos.y - rect.top()) / rect.height());
                let (x0, x1) = (g.x[0], g.x[nx - 1]);
                let (ylo, yhi) = (g.y[0].min(g.y[ny - 1]), g.y[0].max(g.y[ny - 1]));
                let hx = (x1 - x0).abs() / (nx - 1) as f64 / 2.0;
                let hy = (yhi - ylo) / (ny - 1) as f64 / 2.0;
                let x = x0.min(x1) - hx + fx * ((x1 - x0).abs() + 2.0 * hx);
                let y = yhi + hy - fy * ((yhi - ylo) + 2.0 * hy);
                ui.label(readout(g, v.field, x, y, v.level));
            } else {
                ui.weak("Hover the grid to read the native cell under the pointer.");
            }
        }
        let f = &g.fields[v.field];
        ui.weak(format!(
            "{} [{}] · {nx} × {ny} cells · level {} of {nz} at {:.2} km · {:.0}% of the level \
             holds data (the rest is outside the radar's coverage or missing in the file).",
            if f.long_name.is_empty() {
                &f.name
            } else {
                &f.long_name
            },
            f.units,
            v.level + 1,
            g.z[v.level] / 1000.0,
            g.coverage(v.field, v.level) * 100.0
        ));
        ui.weak(format!("Height datum: {}.", g.z_datum));
        egui::CollapsingHeader::new("What the file said")
            .id_salt("grid_source")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_draws_north_up_and_the_readout_names_the_cell() {
        // A 3 × 2 grid whose northern row is missing.
        let g = Grid {
            time: chrono::DateTime::UNIX_EPOCH,
            origin_lat: 35.0,
            origin_lon: -97.0,
            origin_alt_m: None,
            projection: wxdata::grid::Projection::AzimuthalEquidistant,
            x: vec![-1000.0, 0.0, 1000.0],
            y: vec![0.0, 1000.0],
            z: vec![500.0],
            z_datum: "test".into(),
            fields: vec![wxdata::grid::GridField {
                name: "DBZ".into(),
                long_name: String::new(),
                units: "dBZ".into(),
                values: vec![40.0, 45.0, 50.0, f32::NAN, f32::NAN, f32::NAN],
            }],
            attributes: Vec::new(),
            notes: Vec::new(),
        };
        let img = level_image(&g, 0, 0).unwrap();
        assert_eq!(img.size, [3, 2]);
        // Top row (north) is the missing one.
        assert_eq!(img.pixels[0], egui::Color32::from_rgb(18, 18, 18));
        assert_ne!(img.pixels[3], egui::Color32::from_rgb(18, 18, 18));
        let line = readout(&g, 0, 1000.0, 0.0, 0);
        assert!(
            line.starts_with("cell (3, 1, 1) · 1.0 km E, 0.0 km N"),
            "{line}"
        );
        assert!(line.contains("50.00 dBZ"), "{line}");
        assert_eq!(readout(&g, 0, 9000.0, 0.0, 0), "outside the grid");
    }
}
