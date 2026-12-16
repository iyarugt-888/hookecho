//! The lite radar raster with nothing platform-specific in it: decode Level 3 super-res
//! reflectivity or velocity, map output pixels to radar bins in Web Mercator, and paint frames
//! through a baked colour table. The browser page wraps it in [`crate::Viewer`]; the watch app
//! calls it through JNI (`crate::android`). Both draw the same pixels from the same `.pal` files.

use crate::palette;

/// Azimuth slots, i.e. the resolution of the radial lookup. Super-res products report 720 radials
/// of 0.5°, so this is one slot per radial with no interpolation to do.
pub(crate) const SLOTS: usize = 720;

/// Range-bin size of the super-res digital products (N0B / N0G), in km.
pub(crate) const BIN_KM: f32 = 0.25;

/// One decoded scan: data levels laid out slot-major, plus the color table baked for its own
/// thresholds (they are per-product constants in practice, but they come off the wire, so the LUT
/// follows the frame rather than the product).
struct Frame {
    nbins: usize,
    /// Output bins (0.25 km) per product bin: 1 for the super-res products, 4 for the 1 km
    /// volume products (echo tops, VIL).
    bin_div: usize,
    /// The tilt's elevation angle, degrees; `None` for volume products.
    elevation: Option<f32>,
    levels: Vec<u8>,
    thresholds: [i16; 16],
    lut: [u8; 1024],
    /// The frame already rasterized for the current view. A loop plays the same frames over and
    /// over, so the second pass onward is a copy instead of a table lookup per pixel — which is
    /// the difference between smooth and stuttering on the hardware this is for.
    rgba: Option<Vec<u8>>,
}

/// The product being displayed. Both are super-res digital radial arrays with the same tenths
/// threshold layout; they differ in color table and in whether level 1 means anything.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Product {
    Reflectivity,
    Velocity,
    /// Correlation coefficient (N0C): dual-pol, 0..1, real-valued scale and offset.
    Correlation,
    /// Hydrometeor classification (N0H, product 165): categorical, the data level is the class
    /// code (10 biological … 140 unknown, 150 range folded; see [`palette::HC_CLASSES`]).
    Hydrometeor,
    /// Enhanced echo tops (EET, product 135): kft, 1 km bins.
    EchoTops,
    /// Digital VIL (DVL, product 134): kg/m², 1 km bins.
    Vil,
    /// Digital one-hour accumulation (DAA, product 170): inches.
    RainHour,
    /// Digital storm-total accumulation (DTA, product 172): inches.
    RainTotal,
}

impl Product {
    /// A data level in the product's units, or `None` for below threshold / range-folded.
    pub fn value(self, level: u8, thr: &[i16; 16]) -> Option<f32> {
        match self {
            Product::Reflectivity | Product::Velocity => nexrad_level3::n0b_value(level, thr),
            Product::Correlation => nexrad_level3::scaled_value(level, thr),
            Product::Hydrometeor => palette::HC_CLASSES
                .iter()
                .any(|(code, _, _)| *code == level)
                .then_some(level as f32),
            Product::EchoTops => nexrad_level3::eet_value(level, thr).map(|(kft, _)| kft),
            Product::Vil => nexrad_level3::dvl_value(level, thr),
            // Scale and offset as the dual-pol products, in hundredths of an inch.
            Product::RainHour | Product::RainTotal => {
                nexrad_level3::scaled_value(level, thr).map(|h| h / 100.0)
            }
        }
    }

    /// The range a legend bar spans, in the product's units; `None` for a categorical product.
    pub fn legend_range(self) -> Option<(f32, f32)> {
        match self {
            Product::Reflectivity => Some((-10.0, 75.0)),
            Product::Velocity => Some((-40.0, 40.0)),
            Product::Correlation => Some((0.2, 1.05)),
            Product::Hydrometeor => None,
            Product::EchoTops => Some((5.0, 70.0)),
            Product::Vil => Some((0.1, 80.0)),
            Product::RainHour => Some((0.01, 4.0)),
            Product::RainTotal => Some((0.01, 10.0)),
        }
    }

    /// Whether the product is one tilt (with an elevation angle) rather than a whole volume.
    pub fn tilted(self) -> bool {
        matches!(
            self,
            Product::Reflectivity | Product::Velocity | Product::Correlation | Product::Hydrometeor
        )
    }

    /// Product bins are this many 0.25 km output bins: the 1 km volume products are 4.
    fn bin_div(code: i16) -> usize {
        if matches!(code, 134 | 135) {
            4
        } else {
            1
        }
    }

    /// The Level 3 product code the lite viewers fetch.
    pub fn code(self) -> &'static str {
        match self {
            Product::Reflectivity => "N0B",
            Product::Velocity => "N0G",
            Product::Correlation => "N0C",
            Product::Hydrometeor => "N0H",
            Product::EchoTops => "EET",
            Product::Vil => "DVL",
            Product::RainHour => "DAA",
            Product::RainTotal => "DTA",
        }
    }

    /// From the small integer the JNI and web wrappers pass: 0 reflectivity, 1 velocity,
    /// 2 correlation coefficient, 3 hydrometeor classification, 4 echo tops, 5 VIL, 6 one-hour
    /// rain, 7 storm-total rain.
    pub fn from_index(i: i32) -> Product {
        match i {
            1 => Product::Velocity,
            2 => Product::Correlation,
            3 => Product::Hydrometeor,
            4 => Product::EchoTops,
            5 => Product::Vil,
            6 => Product::RainHour,
            7 => Product::RainTotal,
            _ => Product::Reflectivity,
        }
    }
}

/// What a pixel reads: the value in the product's units, or why there is none.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reading {
    /// dBZ for reflectivity, m/s for velocity (negative is toward the radar).
    Value(f32),
    /// Below the product's threshold (level 0).
    BelowThreshold,
    /// Range-folded (level 1, velocity).
    RangeFolded,
    /// Beyond the product's range, or no frame / no view.
    NoData,
}

pub struct Raster {
    product: Product,
    ref_table: palette::Table,
    vel_table: palette::Table,
    cc_table: palette::Table,
    /// The table of a product built on demand (echo tops, VIL, rain), rebuilt on a product change.
    other_table: Option<palette::Table>,
    frames: Vec<Frame>,
    // Per-output-pixel lookup, rebuilt only when the view changes.
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) slot: Vec<u16>,
    /// Range bin index for the pixel, or `u16::MAX` when the pixel is beyond any product's range.
    pub(crate) bin: Vec<u16>,
    /// Reused RGBA scratch so a redraw allocates nothing.
    rgba: Vec<u8>,
}

impl Default for Raster {
    fn default() -> Self {
        Self::new()
    }
}

impl Raster {
    pub fn new() -> Raster {
        Raster {
            product: Product::Reflectivity,
            ref_table: palette::reflectivity(),
            vel_table: palette::velocity(),
            cc_table: palette::correlation(),
            other_table: None,
            frames: Vec::new(),
            width: 0,
            height: 0,
            slot: Vec::new(),
            bin: Vec::new(),
            rgba: Vec::new(),
        }
    }

    pub fn product(&self) -> Product {
        self.product
    }

    /// The current product's legend: `n` colours across its range, or one colour per class
    /// (in [`palette::HC_CLASSES`] order) for hydrometeor classification.
    pub fn legend(&self, n: usize) -> Vec<[u8; 4]> {
        let Some(table) = self.table() else {
            return palette::HC_CLASSES
                .iter()
                .map(|(_, _, c)| [c[0], c[1], c[2], 255])
                .collect();
        };
        let (lo, hi) = self.product.legend_range().unwrap_or((0.0, 1.0));
        table.legend(lo, hi, n)
    }

    /// The current product's colour table; `None` for the categorical HC product.
    fn table(&self) -> Option<&palette::Table> {
        match self.product {
            Product::Reflectivity => Some(&self.ref_table),
            Product::Velocity => Some(&self.vel_table),
            Product::Correlation => Some(&self.cc_table),
            Product::Hydrometeor => None,
            _ => self.other_table.as_ref(),
        }
    }

    /// The elevation angle of frame `idx`, degrees; `None` for a volume product or no frame.
    pub fn elevation(&self, idx: usize) -> Option<f32> {
        self.frames.get(idx).and_then(|f| f.elevation)
    }

    /// Point the raster at a radar (`radar_lat`, `radar_lon`) and an output of `width` ×
    /// `height` pixels centred on (`lat`, `lon`), in the Web Mercator frame slippy-map tiles use:
    /// `zoom` is the tile zoom (fractional allowed), so an output pixel is a tile pixel and a
    /// basemap drawn with the same centre and zoom lines up with the radar.
    ///
    /// One inverse projection per pixel. On a watch face (~450 px square) that is a couple of
    /// hundred thousand cheap operations, so it is redone on every pan and zoom.
    #[allow(clippy::too_many_arguments)]
    pub fn set_view(
        &mut self,
        radar_lat: f64,
        radar_lon: f64,
        lat: f64,
        lon: f64,
        width: usize,
        height: usize,
        zoom: f64,
    ) {
        self.width = width;
        self.height = height;
        self.slot = vec![0; width * height];
        self.bin = vec![u16::MAX; width * height];
        self.rgba = vec![0; width * height * 4];
        for f in &mut self.frames {
            f.rgba = None; // a cached raster belongs to the view it was drawn for
        }

        let world = 256.0 * 2f64.powf(zoom);
        let (cx, cy) = merc(lat, lon, world);
        // Equirectangular km per degree at the radar. Good to a fraction of a percent inside a
        // 300 km radius, which is the whole product.
        let km_per_lat = 110.574;
        let km_per_lon = 111.320 * radar_lat.to_radians().cos();

        // Pixel centers, not corners, so the centre lands exactly on the middle pixel.
        for py in 0..height {
            let wy = cy + py as f64 + 0.5 - height as f64 / 2.0;
            let plat = inv_merc_lat(wy, world);
            let dy = (plat - radar_lat) * km_per_lat;
            for px in 0..width {
                let wx = cx + px as f64 + 0.5 - width as f64 / 2.0;
                let plon = wx / world * 360.0 - 180.0;
                let dx = (plon - radar_lon) * km_per_lon;
                let r = (dx * dx + dy * dy).sqrt();
                let b = (r / BIN_KM as f64).round();
                let i = py * width + px;
                if b >= u16::MAX as f64 {
                    continue;
                }
                // Compass azimuth: 0 = north, increasing clockwise, same as the product's.
                let az = dx.atan2(dy).to_degrees().rem_euclid(360.0);
                self.slot[i] = ((az / 360.0 * SLOTS as f64) as usize % SLOTS) as u16;
                self.bin[i] = b as u16;
            }
        }
    }

    /// Changing product drops the frames (they are one product's data levels); the caller
    /// fetches the other product's files.
    pub fn set_product(&mut self, product: Product) {
        if product != self.product {
            self.product = product;
            self.frames.clear();
            self.other_table = match product {
                Product::EchoTops => Some(palette::echo_tops()),
                Product::Vil => Some(palette::vil()),
                Product::RainHour => Some(palette::rain_hour()),
                Product::RainTotal => Some(palette::rain_total()),
                _ => None,
            };
        }
    }

    /// Decode one Level 3 file and append it as the newest frame. Returns false if the bytes are
    /// not a digital radial product — a caller with a bad key should skip it, not blow up.
    pub fn add_frame(&mut self, bytes: &[u8]) -> bool {
        let Ok(p) = nexrad_level3::decode(bytes) else {
            return false;
        };
        let Some(ra) = p.radial.as_ref() else {
            return false;
        };
        if ra.radials.is_empty() || ra.nbins == 0 {
            return false;
        }
        let nbins = ra.nbins as usize;
        let mut levels = vec![0u8; SLOTS * nbins];
        let mut filled = [false; SLOTS];
        for radial in &ra.radials {
            // A radial covers the wedge [start, start + delta). Fill every slot whose *center*
            // falls inside it: radials start on arbitrary fractions of a degree, and rounding the
            // edges instead of the centers leaves unpainted spokes between them.
            let to_slot = |deg: f32| (deg / 360.0 * SLOTS as f32 - 0.5).ceil() as i32;
            let first = to_slot(radial.start_deg);
            let last = to_slot(radial.start_deg + radial.delta_deg.max(f32::EPSILON));
            for k in 0..(last - first).max(1) {
                let slot = (first + k).rem_euclid(SLOTS as i32) as usize;
                let n = radial.levels.len().min(nbins);
                levels[slot * nbins..slot * nbins + n].copy_from_slice(&radial.levels[..n]);
                filled[slot] = true;
            }
        }
        // Radial start angles carry jitter, so two neighbours occasionally land in the same slot
        // and leave the next one empty — which reads as a thin wedge of nothing, most visible when
        // zoomed in. Backfill an empty slot from the one before it: the wedge is half a degree
        // wide, and the honest alternative (interpolating) would invent data.
        let mut last_filled: Option<usize> = (0..SLOTS).rev().find(|&s| filled[s]);
        for (slot, has_data) in filled.iter().enumerate() {
            if *has_data {
                last_filled = Some(slot);
            } else if let Some(src) = last_filled {
                levels.copy_within(src * nbins..src * nbins + nbins, slot * nbins);
            }
        }

        let product = self.product;
        let thr = p.thresholds;
        let lut = match self.table() {
            None => palette::hydrometeor_lut(),
            Some(t) => t.bake(|l| product.value(l, &thr), product == Product::Velocity),
        };
        self.frames.push(Frame {
            nbins,
            bin_div: Product::bin_div(p.code),
            // Only the tilt products have one; the volume products' halfword there is other data.
            elevation: if product.tilted() {
                p.elevation_deg
            } else {
                None
            },
            levels,
            thresholds: p.thresholds,
            lut,
            rgba: None,
        });
        true
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn clear_frames(&mut self) {
        self.frames.clear();
    }

    /// Drop the oldest frames until at most `keep` remain, so a loop stays a loop.
    pub fn trim_frames(&mut self, keep: usize) {
        if self.frames.len() > keep {
            self.frames.drain(..self.frames.len() - keep);
        }
    }

    /// Frame `idx` as RGBA rows over the whole output, or `None` for an index out of range or
    /// an unset view.
    pub fn render(&mut self, idx: usize) -> Option<&[u8]> {
        if self.width == 0 || self.height == 0 || idx >= self.frames.len() {
            return None;
        }
        let px = self.width * self.height;
        if self.frames[idx].rgba.is_none() {
            let frame = &self.frames[idx];
            let nbins = frame.nbins;
            let div = frame.bin_div;
            for i in 0..px {
                let out = i * 4;
                let bin = self.bin[i] as usize / div;
                let level = if bin < nbins {
                    frame.levels[self.slot[i] as usize * nbins + bin]
                } else {
                    0
                };
                let c = level as usize * 4;
                self.rgba[out..out + 4].copy_from_slice(&frame.lut[c..c + 4]);
            }
            self.frames[idx].rgba = Some(self.rgba.clone());
        }
        self.frames[idx].rgba.as_deref()
    }

    /// What output pixel (`x`, `y`) of frame `idx` reads, in the product's own units.
    pub fn reading(&self, idx: usize, x: usize, y: usize) -> Reading {
        let Some(frame) = self.frames.get(idx) else {
            return Reading::NoData;
        };
        if x >= self.width || y >= self.height {
            return Reading::NoData;
        }
        let i = y * self.width + x;
        let bin = self.bin[i] as usize / frame.bin_div;
        if bin >= frame.nbins {
            return Reading::NoData;
        }
        match frame.levels[self.slot[i] as usize * frame.nbins + bin] {
            0 => Reading::BelowThreshold,
            1 if self.product == Product::Velocity => Reading::RangeFolded,
            150 if self.product == Product::Hydrometeor => Reading::RangeFolded,
            1 => Reading::BelowThreshold,
            level => self
                .product
                .value(level, &frame.thresholds)
                .map_or(Reading::NoData, Reading::Value),
        }
    }
}

/// Web Mercator: lat/lon to pixel coordinates on a `world`-pixel-wide square world.
pub(crate) fn merc(lat: f64, lon: f64, world: f64) -> (f64, f64) {
    let x = (lon + 180.0) / 360.0 * world;
    let s = lat.to_radians().sin().clamp(-0.9999, 0.9999);
    let y = (0.5 - ((1.0 + s) / (1.0 - s)).ln() / (4.0 * std::f64::consts::PI)) * world;
    (x, y)
}

pub(crate) fn inv_merc_lat(y: f64, world: f64) -> f64 {
    let n = std::f64::consts::PI * (1.0 - 2.0 * y / world);
    n.sinh().atan().to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n0g() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/n0g_tlx.l3"
        ))
        .unwrap()
    }

    #[test]
    fn an_off_centre_view_keeps_the_radar_where_it_is_on_the_map() {
        // KTLX, viewed from a centre 0.2° east: the radar is left of the middle by the Mercator
        // distance, and the middle pixel is ~18 km east of the radar.
        let mut r = Raster::new();
        r.set_view(35.333, -97.278, 35.333, -97.078, 201, 201, 9.0);
        let world = 256.0 * 2f64.powi(9);
        let dx = (merc(35.333, -97.078, world).0 - merc(35.333, -97.278, world).0).round();
        let radar = 100 * 201 + (100 - dx as usize);
        assert_eq!(r.bin[radar], 0, "radar pixel");
        let km = r.bin[100 * 201 + 100] as f32 * BIN_KM;
        assert!((km - 18.1).abs() < 0.6, "centre is ~18 km east, got {km}");
        assert!(r.slot[100 * 201 + 100].abs_diff(180) <= 1, "and due east");
    }

    #[test]
    fn watch_street_zoom_preserves_gate_alignment() {
        // The watch renders at half resolution. At display zoom 17, 100 raster
        // pixels east of KTLX should be ~195 m away, one 250 m range bin.
        let mut r = Raster::new();
        r.set_view(35.333, -97.278, 35.333, -97.278, 201, 1, 16.0);
        assert_eq!(r.bin[100], 0);
        assert_eq!(r.bin[200], 1);
        assert!(r.slot[200].abs_diff(180) <= 1);
        r.set_view(35.333, -97.278, 35.333, -97.278, 201, 1, 15.0);
        assert_eq!(r.bin[200], 2);
    }

    #[test]
    fn a_real_velocity_product_renders_and_reads_values_folds_and_gaps() {
        let mut r = Raster::new();
        r.set_product(Product::Velocity);
        assert!(r.add_frame(&n0g()));
        assert!(
            !r.add_frame(b"not a product"),
            "junk is refused, not a crash"
        );
        assert_eq!(r.frame_count(), 1);
        r.set_view(35.333, -97.278, 35.333, -97.278, 240, 240, 8.0);
        let painted = r.render(0).unwrap().chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 1000, "the scan paints pixels: {painted}");
        let mut seen = (0, 0, 0);
        for y in 0..240 {
            for x in 0..240 {
                match r.reading(0, x, y) {
                    Reading::Value(v) => {
                        assert!((-64.0..=64.0).contains(&v), "m/s in range: {v}");
                        seen.0 += 1;
                    }
                    Reading::BelowThreshold | Reading::RangeFolded => seen.1 += 1,
                    Reading::NoData => seen.2 += 1,
                }
            }
        }
        assert!(seen.0 > 0 && seen.1 > 0, "values and empty gates: {seen:?}");
        assert_eq!(r.reading(1, 0, 0), Reading::NoData, "no such frame");
        r.set_product(Product::Reflectivity);
        assert_eq!(r.frame_count(), 0, "a product change drops its frames");
    }

    #[test]
    fn a_real_hydrometeor_product_reads_class_codes_and_paints_them() {
        // KTLX N0H, 2026-12-10 19:16:50Z: mostly biological and clutter, a little rain.
        let n0h = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/n0h_tlx.l3"
        ))
        .unwrap();
        let mut r = Raster::new();
        r.set_product(Product::Hydrometeor);
        assert!(r.add_frame(&n0h));
        r.set_view(35.333, -97.278, 35.333, -97.278, 240, 240, 7.0);
        let painted = r.render(0).unwrap().chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 1000, "the scan paints pixels: {painted}");
        let mut classes = std::collections::BTreeSet::new();
        for y in 0..240 {
            for x in 0..240 {
                if let Reading::Value(v) = r.reading(0, x, y) {
                    let code = v as u8;
                    assert!(
                        palette::HC_CLASSES.iter().any(|(c, _, _)| *c == code),
                        "a known class: {v}"
                    );
                    classes.insert(code);
                }
            }
        }
        assert!(
            classes.contains(&10),
            "biological scatter near the radar: {classes:?}"
        );
        assert_eq!(r.legend(32).len(), palette::HC_CLASSES.len());
        assert_eq!(Product::from_index(3), Product::Hydrometeor);
        assert_eq!(Product::Hydrometeor.code(), "N0H");
    }

    #[test]
    fn real_tops_vil_and_rain_products_paint_read_and_reach_their_own_range() {
        // KTLX 2026-12-13 23:08:11Z, all four volume products of the same volume.
        let read = |f: &str| {
            std::fs::read(format!(
                "{}/../nexrad-level3/tests/data/{f}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        };
        let world = 256.0 * 2f64.powi(6);
        let km_per_px = 40_075.0 * 35.333f64.to_radians().cos() / world;
        for (product, file, lo, hi, far) in [
            (Product::EchoTops, "eet_tlx.l3", 0.0, 75.0, true),
            (Product::Vil, "dvl_tlx.l3", 0.0, 90.0, true),
            (Product::RainHour, "daa_tlx.l3", 0.0, 0.81, false),
            (Product::RainTotal, "dta_tlx.l3", 0.0, 1.60, false),
        ] {
            let mut r = Raster::new();
            r.set_product(product);
            assert!(r.add_frame(&read(file)), "{file} decodes");
            assert_eq!(r.elevation(0), None, "{file} is a volume product");
            r.set_view(35.333, -97.278, 35.333, -97.278, 400, 400, 6.0);
            let rgba = r.render(0).unwrap().to_vec();
            let (mut max, mut painted, mut farthest) = (f32::MIN, 0, 0.0f64);
            for y in 0..400 {
                for x in 0..400 {
                    let i = y * 400 + x;
                    if rgba[i * 4 + 3] > 0 {
                        painted += 1;
                        let dx = x as f64 + 0.5 - 200.0;
                        let dy = y as f64 + 0.5 - 200.0;
                        farthest = farthest.max(dx.hypot(dy) * km_per_px);
                    }
                    if let Reading::Value(v) = r.reading(0, x, y) {
                        max = max.max(v);
                    }
                }
            }
            assert!(painted > 200, "{file} paints: {painted}");
            assert!(max > lo && max <= hi, "{file} max {max} in ({lo}, {hi}]");
            if far {
                // 1 km bins: echoes reach past 150 km (a 0.25 km reading would stop at 86–115).
                assert!(farthest > 150.0, "{file} reaches {farthest:.0} km");
            } else {
                assert!(
                    farthest < 240.0,
                    "{file} stays inside 230 km (a pixel is ~2 km): {farthest:.0}"
                );
            }
            assert_eq!(r.legend(16).len(), 16);
        }
        let mut r = Raster::new();
        r.set_product(Product::Velocity);
        assert!(r.add_frame(&read("n0g_tlx.l3")));
        assert!(
            r.elevation(0).is_some_and(|e| e > 0.0 && e < 1.0),
            "N0G is the 0.5° tilt"
        );
        assert_eq!(Product::from_index(7), Product::RainTotal);
        assert_eq!(Product::RainHour.code(), "DAA");
    }

    #[test]
    fn a_legend_spans_the_products_range() {
        let mut r = Raster::new();
        let l = r.legend(32);
        assert_eq!(l.len(), 32);
        assert_eq!(
            l[0][3], 0,
            "-10 dBZ is below the reflectivity table's floor"
        );
        assert_eq!(l[31][3], 255);
        r.set_product(Product::Velocity);
        assert!(r.legend(16).iter().all(|c| c[3] == 255));
    }

    #[test]
    fn a_real_correlation_product_reads_values_in_the_physical_range() {
        // KTLX N0C, 2026-12-10 07:30:23Z, clear air: low, noisy CC around the radar.
        let n0c = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/n0c_tlx.l3"
        ))
        .unwrap();
        let mut r = Raster::new();
        r.set_product(Product::Correlation);
        assert!(r.add_frame(&n0c));
        r.set_view(35.333, -97.278, 35.333, -97.278, 240, 240, 7.5);
        let painted = r.render(0).unwrap().chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 1000, "the scan paints pixels: {painted}");
        let (mut values, mut low) = (0, 0);
        for y in 0..240 {
            for x in 0..240 {
                if let Reading::Value(v) = r.reading(0, x, y) {
                    assert!((0.2..=1.06).contains(&v), "CC in range: {v}");
                    values += 1;
                    low += usize::from(v < 0.8);
                }
            }
        }
        assert!(values > 1000, "gates read as values: {values}");
        assert!(
            low > values / 4,
            "clear-air echo has plenty of low CC: {low} of {values}"
        );
    }
}
