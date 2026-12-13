//! The lite radar viewer: decode Level 3 super-res reflectivity/velocity and paint it into a 2D
//! canvas, on a CPU, in a wasm bundle small enough for a machine that cannot run the real app.
//!
//! The main app needs WebGPU or WebGL2 and megabytes of wasm. This has neither requirement: the
//! only thing it asks of the browser is `putImageData`. Everything asynchronous — fetching,
//! listing S3, the loop timer, the basemap tiles, the warning overlay — lives in plain JS in
//! `web/lite/app.js`; this crate is synchronous CPU work and nothing else.
//!
//! The view is fixed (a site, a zoom preset), which is what makes it cheap: the pixel → radar-bin
//! mapping is computed once in [`Viewer::set_view`] and every frame after that is a lookup per
//! pixel through a 256-entry color table.

use wasm_bindgen::prelude::*;
use wasm_bindgen::Clamped;
use web_sys::{CanvasRenderingContext2d, ImageData};

#[cfg(target_os = "android")]
mod android;
mod palette;
pub mod raster;
pub mod storms;

pub use raster::{Product, Raster, Reading};
#[cfg(test)]
use raster::{BIN_KM, SLOTS};

/// The browser page's handle on a [`Raster`]: the page fixes the view (a site, a zoom preset) and
/// paints frames into a 2D canvas.
#[wasm_bindgen]
pub struct Viewer {
    raster: Raster,
}

#[wasm_bindgen]
impl Viewer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Viewer {
        Viewer {
            raster: Raster::new(),
        }
    }

    /// Point the viewer at a radar and a canvas size, centred on the radar (see
    /// [`Raster::set_view`]).
    pub fn set_view(&mut self, lat: f64, lon: f64, width: usize, height: usize, zoom: f64) {
        self.raster
            .set_view(lat, lon, lat, lon, width, height, zoom);
    }

    /// `"vel"` selects velocity, `"cc"` correlation coefficient, anything else reflectivity.
    /// Changing product invalidates the frames (they are one product's data levels), so the
    /// caller refetches.
    pub fn set_product(&mut self, name: &str) {
        self.raster.set_product(match name {
            "vel" => Product::Velocity,
            "cc" => Product::Correlation,
            "hc" => Product::Hydrometeor,
            "et" => Product::EchoTops,
            "vil" => Product::Vil,
            "rain1h" => Product::RainHour,
            "raintotal" => Product::RainTotal,
            _ => Product::Reflectivity,
        });
    }

    /// Decode one Level 3 file and append it as the newest frame. Returns false if the bytes are
    /// not a digital radial product — a caller with a bad key should skip it, not blow up.
    pub fn add_frame(&mut self, bytes: &[u8]) -> bool {
        self.raster.add_frame(bytes)
    }

    pub fn frame_count(&self) -> usize {
        self.raster.frame_count()
    }

    pub fn clear_frames(&mut self) {
        self.raster.clear_frames();
    }

    /// Drop the oldest frames until at most `keep` remain, so a page left open overnight holds a
    /// loop rather than a night's worth of scans.
    pub fn trim_frames(&mut self, keep: usize) {
        self.raster.trim_frames(keep);
    }

    /// Paint frame `idx` over the whole canvas. Out-of-range indices and an unset view are a
    /// no-op — the JS side drives this from a timer and must not have to synchronize with it.
    pub fn render(&mut self, ctx: &CanvasRenderingContext2d, idx: usize) -> Result<(), JsValue> {
        let (w, h) = (self.raster.width as u32, self.raster.height as u32);
        let Some(rgba) = self.raster.render(idx) else {
            return Ok(());
        };
        let img = ImageData::new_with_u8_clamped_array_and_sh(Clamped(rgba), w, h)?;
        ctx.put_image_data(&img, 0.0, 0.0)
    }
}

/// The storm cells (NST) or rotation detections (NMD) of a product as [`storms::encode`]'s text (the watch's format), or
/// `undefined` for bytes that are not a Level 3 product.
#[wasm_bindgen]
pub fn storm_text(bytes: &[u8]) -> Option<String> {
    storms::detections(bytes).map(|d| storms::encode(&d))
}

impl Default for Viewer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_map_to_the_expected_azimuth_and_range() {
        let mut v = Viewer::new();
        // 201×201 at zoom 9 around KTLX: ~249 m per pixel at this latitude.
        v.set_view(35.333, -97.278, 201, 201, 9.0);
        let center = 100 * 201 + 100;
        assert_eq!(
            v.raster.bin[center], 0,
            "the radar sits at the center pixel"
        );

        // 50 px straight up is due north; straight right is due east.
        let north = 50 * 201 + 100;
        let east = 100 * 201 + 150;
        // One slot of slack: the projection round-trip leaves a pixel a hair off the axis.
        assert!(
            v.raster.slot[north] <= 1 || v.raster.slot[north] >= 719,
            "north is azimuth 0"
        );
        assert!(
            v.raster.slot[east].abs_diff((SLOTS / 4) as u16) <= 1,
            "east is 90 degrees, got slot {}",
            v.raster.slot[east]
        );
        // Mercator scale at 35.3 N, zoom 9: 156543 * cos(lat) / 2^9 ≈ 249 m/px, so 50 px is
        // ~12.5 km — fifty quarter-kilometer bins.
        let km = v.raster.bin[east] as f32 * BIN_KM;
        assert!((km - 12.5).abs() < 0.5, "50 px east is ~12.5 km, got {km}");
    }

    #[test]
    fn reflectivity_lut_colors_only_real_data_levels() {
        let mut thr = [0i16; 16];
        thr[0] = -320; // -32 dBZ
        thr[1] = 5; // 0.5 dB steps
        let lut = palette::reflectivity().bake(|l| nexrad_level3::n0b_value(l, &thr), false);
        assert_eq!(&lut[0..4], &[0, 0, 0, 0], "level 0 is transparent");
        assert_eq!(&lut[4..8], &[0, 0, 0, 0], "reflectivity never range-folds");
        // Level 86 is 10 dBZ, the table's lowest stop; below it stays transparent.
        assert_eq!(lut[85 * 4 + 3], 0, "below the display floor");
        assert!(lut[86 * 4 + 3] > 0, "the floor stop is painted");
    }

    #[test]
    fn velocity_lut_paints_the_range_folded_level() {
        let mut thr = [0i16; 16];
        thr[0] = -635;
        thr[1] = 5;
        let lut = palette::velocity().bake(|l| nexrad_level3::n0b_value(l, &thr), true);
        assert!(lut[7] > 0, "level 1 carries the RF color");
    }

    #[test]
    fn correlation_lut_decodes_the_real_scale_and_offset() {
        // N0C's thresholds: scale 300 and offset −60.5 as IEEE floats in HW31–34.
        let (sc, off) = (300f32.to_bits(), (-60.5f32).to_bits());
        let mut thr = [0i16; 16];
        thr[0] = (sc >> 16) as u16 as i16;
        thr[1] = sc as u16 as i16;
        thr[2] = (off >> 16) as u16 as i16;
        thr[3] = off as u16 as i16;
        let p = Product::Correlation;
        assert_eq!(p.code(), "N0C");
        assert_eq!(Product::from_index(2), p);
        // Level 239 is (239 + 60.5) / 300 ≈ 0.998, a pure-rain correlation.
        assert!((p.value(239, &thr).unwrap() - 0.9983).abs() < 1e-3);
        let lut = palette::correlation().bake(|l| p.value(l, &thr), false);
        assert_eq!(&lut[0..8], &[0; 8], "levels 0 and 1 are transparent");
        assert!(lut[239 * 4 + 3] > 0, "high correlation is painted");
        // Debris-like 0.80 (level 179.5) is painted too, in a different colour.
        assert_ne!(&lut[180 * 4..180 * 4 + 3], &lut[239 * 4..239 * 4 + 3]);
    }
}
