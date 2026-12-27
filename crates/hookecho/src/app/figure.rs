//! Publication figures on the capture path: the active pane cropped from the window capture,
//! sized for a journal column or a slide, with its physical size and its source written into the
//! PNG. Pixels are never invented — a pane smaller than the preset is kept at its own resolution
//! and the effective DPI is reported, so a figure is never upscaled past what the screen drew.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// The frame being drawn is the one a figure is captured from.
static FIGURE_FRAME: AtomicBool = AtomicBool::new(false);

/// Make the frame being drawn a figure frame: [`clean_if_figure_frame`] strips it of floating
/// windows, menus, toasts and tooltips and the pane outlines are not drawn, so a figure is the
/// map with its legend and source stamp and nothing of the interface around it.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn clean_next_frame() {
    FIGURE_FRAME.store(true, Ordering::Relaxed);
}

/// Whether this frame is a figure frame (the pane outline skips itself).
pub(crate) fn is_figure_frame() -> bool {
    FIGURE_FRAME.load(Ordering::Relaxed)
}

/// At the end of a figure frame: blank every layer above the maps (egui's Middle, Foreground and
/// Tooltip orders: windows, popups, toasts, tooltips). The maps, their legends and the pane
/// stamps are painted on the background layer and stay.
pub(crate) fn clean_if_figure_frame(ctx: &egui::Context) {
    if !FIGURE_FRAME.swap(false, Ordering::Relaxed) {
        return;
    }
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    ctx.graphics_mut(|g| {
        for id in layers.into_iter().filter(|l| {
            matches!(
                l.order,
                egui::Order::Middle | egui::Order::Foreground | egui::Order::Tooltip
            )
        }) {
            if let Some(list) = g.get_mut(id) {
                for i in 0..list.next_idx().0 {
                    list.reset_shape(egui::layers::ShapeIdx(i));
                }
            }
        }
    });
}

/// Where a pending screenshot is delivered: saved to a file, or copied to the clipboard, or
/// captured as one frame of a loop-GIF export.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) enum ShotDest {
    File(std::path::PathBuf),
    Clipboard,
    Loop,
    /// Pushed to the user's ntfy topic as an attachment, captioned with this title.
    Push(String),
    /// Written silently for the Android home-screen widget to pick up.
    Widget(std::path::PathBuf),
    /// The map image for an analysis export (ROADMAP_NEW K4); see `app/report.rs`.
    Report,
    /// The thumbnail of the scene just saved under this name (`app/scenes.rs`).
    SceneThumb(String),
    /// The picture of the saved view with this id (`app/view_library.rs`).
    View(String),
    /// The window for the local API's snapshot endpoint, sent back to the waiting request.
    /// A publication figure: the active pane at a preset size, with its source on record.
    Figure(std::path::PathBuf, FigurePreset),
    #[cfg(not(target_arch = "wasm32"))]
    Api(std::sync::mpsc::Sender<Result<Vec<u8>, String>>),
}

/// A figure size: width in inches at a resolution, as journals and slides ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum FigurePreset {
    /// One journal column: 3.5 in at 300 dpi (AMS, AGU, Elsevier single column).
    SingleColumn,
    /// A full page width: 7 in at 300 dpi.
    DoubleColumn,
    /// A 16:9 slide: 13.33 in at 150 dpi (2000 px).
    Slide,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl FigurePreset {
    pub(crate) const ALL: [FigurePreset; 3] = [
        FigurePreset::SingleColumn,
        FigurePreset::DoubleColumn,
        FigurePreset::Slide,
    ];

    /// (width in inches, dots per inch).
    pub(crate) fn size(self) -> (f32, f32) {
        match self {
            FigurePreset::SingleColumn => (3.5, 300.0),
            FigurePreset::DoubleColumn => (7.0, 300.0),
            FigurePreset::Slide => (13.333, 150.0),
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            FigurePreset::SingleColumn => "single column (3.5 in, 300 dpi)",
            FigurePreset::DoubleColumn => "double column (7 in, 300 dpi)",
            FigurePreset::Slide => "slide (13.3 in, 150 dpi)",
        }
    }

    pub(crate) fn slug(self) -> &'static str {
        match self {
            FigurePreset::SingleColumn => "single-column",
            FigurePreset::DoubleColumn => "double-column",
            FigurePreset::Slide => "slide",
        }
    }
}

/// A figure ready to write, and what was done to make it.
pub(crate) struct Figure {
    pub image: image::RgbaImage,
    /// The resolution the pixels carry at the preset's width.
    pub dpi: f32,
    pub note: String,
}

/// Crop `shot` (the whole window) to `pane` (physical pixels) and size it for `preset`.
pub(crate) fn make(
    shot: &egui::ColorImage,
    pane: egui::Rect,
    preset: FigurePreset,
) -> Option<Figure> {
    let (w, h) = (shot.size[0] as u32, shot.size[1] as u32);
    let x0 = pane.left().max(0.0).round() as u32;
    let y0 = pane.top().max(0.0).round() as u32;
    let x1 = (pane.right().round() as u32).min(w);
    let y1 = (pane.bottom().round() as u32).min(h);
    if x1 <= x0 + 8 || y1 <= y0 + 8 {
        return None;
    }
    let mut crop = image::RgbaImage::new(x1 - x0, y1 - y0);
    for (x, y, p) in crop.enumerate_pixels_mut() {
        let c = shot.pixels[((y + y0) * w + (x + x0)) as usize];
        *p = image::Rgba([c.r(), c.g(), c.b(), 255]);
    }
    let (inches, dpi) = preset.size();
    let want = (inches * dpi).round() as u32;
    Some(if crop.width() > want {
        let hh = (crop.height() as f32 * want as f32 / crop.width() as f32).round() as u32;
        Figure {
            image: image::imageops::resize(
                &crop,
                want,
                hh.max(1),
                image::imageops::FilterType::Lanczos3,
            ),
            dpi,
            note: format!(
                "{} × {} px at {dpi:.0} dpi, downsampled from the {} px pane",
                want,
                hh,
                crop.width()
            ),
        }
    } else {
        let eff = crop.width() as f32 / inches;
        Figure {
            note: if crop.width() < want {
                format!(
                    "the pane is {} px wide: {eff:.0} dpi at {inches} in, below {dpi:.0}. Enlarge the \
                     window or the pane for full resolution; nothing was upscaled",
                    crop.width()
                )
            } else {
                format!("{} × {} px at {dpi:.0} dpi", crop.width(), crop.height())
            },
            dpi: eff,
            image: crop,
        }
    })
}

/// Encode `fig` as PNG with its physical size (`pHYs`) and `text` (source, time, provenance)
/// as an `iTXt` Description chunk.
pub(crate) fn png(fig: &Figure, text: &str) -> anyhow::Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    fig.image.write_to(&mut out, image::ImageFormat::Png)?;
    let mut png = out.into_inner();
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let mut c = Vec::with_capacity(data.len() + 12);
        c.extend_from_slice(&(data.len() as u32).to_be_bytes());
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        c.extend_from_slice(&crc.sum().to_be_bytes());
        c
    };
    let ppm = (fig.dpi / 0.0254).round() as u32;
    let mut phys = Vec::new();
    phys.extend_from_slice(&ppm.to_be_bytes());
    phys.extend_from_slice(&ppm.to_be_bytes());
    phys.push(1); // unit: metre
    let mut itxt = b"Description\0\0\0\0\0".to_vec();
    itxt.extend_from_slice(text.as_bytes());
    // After the signature (8) and IHDR (8 + 13 + 4).
    let at = 33;
    anyhow::ensure!(png.get(12..16) == Some(b"IHDR"), "not a PNG");
    let extra = [chunk(b"pHYs", &phys), chunk(b"iTXt", &itxt)].concat();
    png.splice(at..at, extra);
    Ok(png)
}

impl HookEchoApp {
    /// Save the active pane as a figure at `preset` (the capture path, then crop and size).
    pub(crate) fn save_figure(
        &mut self,
        image: &egui::ColorImage,
        path: &std::path::Path,
        preset: FigurePreset,
        ppp: f32,
    ) {
        let n = self.views.len();
        let Some(pane) = placed_pane_rects(self.maps_rect, n, self.pane_layout)
            .get(self.active.min(n.saturating_sub(1)))
            .copied()
        else {
            return;
        };
        let pane = egui::Rect::from_min_max(
            (pane.min.to_vec2() * ppp).to_pos2(),
            (pane.max.to_vec2() * ppp).to_pos2(),
        );
        let Some(fig) = make(image, pane, preset) else {
            self.toast(ToastKind::Error, "Figure failed: the pane is not on screen");
            return;
        };
        let view = &self.views[self.active];
        let source = open_volume::pane_credit(view).unwrap_or_else(|| "HookEcho".into());
        let mut text = format!("{source}\nFigure: {} — {}", preset.label(), fig.note);
        if let Some(p) = view
            .volume
            .as_ref()
            .and_then(|v| crate::open_volume::provenance(&v.name))
        {
            text.push_str("\nProvenance: ");
            text.push_str(&p.to_string());
        }
        match png(&fig, &text).and_then(|b| Ok(std::fs::write(path, b)?)) {
            Ok(()) => self.toast(ToastKind::Success, format!("Figure saved: {}", fig.note)),
            Err(e) => self.toast(ToastKind::Error, format!("Figure failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shot(w: usize, h: usize) -> egui::ColorImage {
        let mut img = egui::ColorImage::new([w, h], vec![egui::Color32::BLACK; w * h]);
        for y in 0..h {
            for x in 0..w {
                img.pixels[y * w + x] =
                    egui::Color32::from_rgb((x % 256) as u8, (y % 256) as u8, 7);
            }
        }
        img
    }

    #[test]
    fn a_figure_is_the_pane_sized_down_never_up_with_its_size_and_source_in_the_png() {
        let big = shot(3000, 1600);
        let pane = egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(2700.0, 1550.0));
        let f = make(&big, pane, FigurePreset::SingleColumn).unwrap();
        assert_eq!(f.image.width(), 1050);
        assert_eq!(f.dpi, 300.0);
        // The crop starts at the pane's corner, not the window's.
        let small = make(
            &big,
            egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(600.0, 400.0)),
            FigurePreset::DoubleColumn,
        )
        .unwrap();
        assert_eq!(small.image.width(), 500, "never upscaled");
        assert!((small.dpi - 500.0 / 7.0).abs() < 0.1);
        assert!(
            small.note.contains("nothing was upscaled"),
            "{}",
            small.note
        );
        assert_eq!(small.image.get_pixel(0, 0).0[..2], [100, 50]);

        let bytes = png(&f, "Source: KTLX20130520_200356_V06.gz").unwrap();
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!(back.width(), 1050, "still a valid PNG");
        let find = |k: &[u8]| bytes.windows(k.len()).position(|w| w == k);
        let phys = find(b"pHYs").unwrap();
        let ppm = u32::from_be_bytes(bytes[phys + 4..phys + 8].try_into().unwrap());
        assert_eq!(ppm, (300.0f32 / 0.0254).round() as u32);
        assert!(find(b"KTLX20130520_200356_V06.gz").is_some());
        assert!(make(
            &big,
            egui::Rect::from_min_max(egui::pos2(-50.0, -50.0), egui::pos2(-10.0, -10.0)),
            FigurePreset::Slide
        )
        .is_none());
    }
}
