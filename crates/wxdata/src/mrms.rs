//! MRMS (Multi-Radar Multi-Sensor) national reflectivity mosaic from the NOAA AWS PDS bucket.
//!
//! Fetches the latest `MergedReflectivityQCComposite` GRIB2 (gzipped), decodes it with
//! `gribberish`, and returns a plate-carrée dBZ grid + its lat/lon bounds. The renderer warps
//! the regular lat/lon grid onto web-mercator in a shader.

use gribberish::data_message::DataMessage;
pub mod catalog;
use chrono::{DateTime, Duration, Timelike, Utc};
use gribberish::message::read_message;

const BUCKET: &str = "https://noaa-mrms-pds.s3.amazonaws.com";

/// National composite reflectivity mosaic (dBZ).
pub const REFLECTIVITY: &str = "CONUS/MergedReflectivityQCComposite_00.50";
/// Reflectivity at whatever this point's lowest valid tilt/altitude actually is — distinct from
/// [`REFLECTIVITY`]'s column-max composite, which can show aloft-only echo (virga, elevated
/// convection) with nothing reaching the surface. Confirmed live at
/// `CONUS/ReflectivityAtLowestAltitude_00.50`.
pub const REFLECTIVITY_LOWEST_ALTITUDE: &str = "CONUS/ReflectivityAtLowestAltitude_00.50";
/// Column-max reflectivity restricted to a low-level layer, rather than the whole column —
/// distinct from both [`REFLECTIVITY`] (whole column) and [`REFLECTIVITY_LOWEST_ALTITUDE`] (one
/// specific altitude): this filters out high-altitude anvil/aloft echo while still taking the max
/// over some depth near the surface, not just one level. Confirmed live at
/// `CONUS/LowLevelCompositeReflectivity_00.50`.
pub const LOW_LEVEL_COMPOSITE_REFLECTIVITY: &str = "CONUS/LowLevelCompositeReflectivity_00.50";
/// Reflectivity interpolated to the environmental 0°C isotherm (dBZ).
pub const REFLECTIVITY_0C: &str = "CONUS/Reflectivity_0C_00.50";
/// Reflectivity interpolated to the environmental -5°C isotherm (dBZ).
pub const REFLECTIVITY_M5C: &str = "CONUS/Reflectivity_-5C_00.50";
/// Reflectivity interpolated to the environmental -10°C isotherm (dBZ).
pub const REFLECTIVITY_M10C: &str = "CONUS/Reflectivity_-10C_00.50";
/// Reflectivity interpolated to the environmental -15°C isotherm (dBZ).
pub const REFLECTIVITY_M15C: &str = "CONUS/Reflectivity_-15C_00.50";
/// Reflectivity interpolated to the environmental -20°C isotherm (dBZ).
pub const REFLECTIVITY_M20C: &str = "CONUS/Reflectivity_-20C_00.50";
/// Cloud-to-ground lightning strike density, 5-minute average (strikes/km²/min).
pub const LIGHTNING: &str = "CONUS/NLDN_CG_005min_AvgDensity_00.00";

/// NLDN cloud-to-ground strike-density product for an averaging window in minutes
/// (1/5/15/30 published; anything else falls back to 5).
pub fn lightning_density(minutes: u16) -> &'static str {
    match minutes {
        1 => "CONUS/NLDN_CG_001min_AvgDensity_00.00",
        15 => "CONUS/NLDN_CG_015min_AvgDensity_00.00",
        30 => "CONUS/NLDN_CG_030min_AvgDensity_00.00",
        _ => LIGHTNING,
    }
}
/// Max Estimated Size of Hail (mm).
pub const MESH: &str = "CONUS/MESH_00.50";
/// 24-hour running max of MESH (mm) — hail swaths / damage tracks.
pub const MESH_1440: &str = "CONUS/MESH_Max_1440min_00.50";

/// Running-max MESH (hail swath) product for an accumulation window in minutes.
///
/// MRMS publishes the accumulation itself, so the swath is a fetch rather than a grid the client
/// keeps a history of and maxes frame by frame. 30/60/120/240/360/1440 are published; 720 is not
/// (checked against the bucket listing), and anything else falls back to the 24-hour swath.
pub fn hail_swath(minutes: u16) -> &'static str {
    match minutes {
        30 => "CONUS/MESH_Max_30min_00.50",
        60 => "CONUS/MESH_Max_60min_00.50",
        120 => "CONUS/MESH_Max_120min_00.50",
        240 => "CONUS/MESH_Max_240min_00.50",
        360 => "CONUS/MESH_Max_360min_00.50",
        _ => MESH_1440,
    }
}
/// Instantaneous 0–2 km AGL azimuthal shear (s⁻¹).
pub const AZSHEAR: &str = "CONUS/MergedAzShear_0-2kmAGL_00.50";
/// Multi-sensor 1-hour QPE accumulation, Pass-2 gauge-corrected (mm).
pub const QPE_01H: &str = "CONUS/MultiSensor_QPE_01H_Pass2_00.00";
/// Multi-sensor 3-hour QPE accumulation, Pass-2 gauge-corrected (mm).
pub const QPE_03H: &str = "CONUS/MultiSensor_QPE_03H_Pass2_00.00";
/// Multi-sensor 6-hour QPE accumulation, Pass-2 gauge-corrected (mm).
pub const QPE_06H: &str = "CONUS/MultiSensor_QPE_06H_Pass2_00.00";
/// Multi-sensor 12-hour QPE accumulation, Pass-2 gauge-corrected (mm).
pub const QPE_12H: &str = "CONUS/MultiSensor_QPE_12H_Pass2_00.00";
/// Multi-sensor 24-hour QPE accumulation, Pass-2 gauge-corrected (mm; storm-total scale).
pub const QPE_24H: &str = "CONUS/MultiSensor_QPE_24H_Pass2_00.00";
/// Instantaneous surface precipitation rate (mm/hr), 2-minute cadence.
pub const PRECIP_RATE: &str = "CONUS/PrecipRate_00.00";
/// Surface precipitation type flag (categorical: rain/snow/hail/convective).
pub const PRECIP_TYPE: &str = "CONUS/PrecipFlag_00.00";
/// Every domain MRMS publishes PrecipFlag on, CONUS first. The boxes are the decoded grid edges
/// of each product as listed on 2026-12-09, except CONUS, which uses the shared CONUS box so the
/// Caribbean grid wins south of 20° N.
pub const PRECIP_TYPE_DOMAINS: [(&str, crate::field::GeographicBounds); 5] = {
    use crate::field::GeographicBounds as B;
    [
        (PRECIP_TYPE, B::CONUS),
        (
            "ALASKA/PrecipFlag_00.00",
            B {
                west: -176.0,
                south: 50.0,
                east: -126.0,
                north: 72.0,
            },
        ),
        (
            "HAWAII/PrecipFlag_00.00",
            B {
                west: -164.0,
                south: 15.0,
                east: -151.0,
                north: 26.0,
            },
        ),
        (
            "CARIB/PrecipFlag_00.00",
            B {
                west: -90.0,
                south: 10.0,
                east: -60.0,
                north: 25.0,
            },
        ),
        (
            "GUAM/PrecipFlag_00.00",
            B {
                west: 140.0,
                south: 9.0,
                east: 150.0,
                north: 18.0,
            },
        ),
    ]
};

/// The PrecipFlag product covering a point, or CONUS when none does.
pub fn precip_type_at(lon: f64, lat: f64) -> &'static str {
    PRECIP_TYPE_DOMAINS
        .iter()
        .find(|(_, b)| b.contains(lon, lat))
        .map_or(PRECIP_TYPE, |(path, _)| path)
}
/// FLASH QPE average recurrence interval over the 30-minute window (years).
pub const FLASH_ARI30: &str = "CONUS/FLASH_QPE_ARI30M_00.00";
/// FLASH QPE average recurrence interval over the 1-hour window (years).
pub const FLASH_ARI01H: &str = "CONUS/FLASH_QPE_ARI01H_00.00";
/// FLASH QPE average recurrence interval over the 3-hour window (years).
pub const FLASH_ARI03H: &str = "CONUS/FLASH_QPE_ARI03H_00.00";
/// FLASH QPE average recurrence interval over the 6-hour window (years).
pub const FLASH_ARI06H: &str = "CONUS/FLASH_QPE_ARI06H_00.00";
/// FLASH QPE average recurrence interval over the 12-hour window (years).
pub const FLASH_ARI12H: &str = "CONUS/FLASH_QPE_ARI12H_00.00";
/// FLASH QPE average recurrence interval over the 24-hour window (years).
pub const FLASH_ARI24H: &str = "CONUS/FLASH_QPE_ARI24H_00.00";
/// Maximum FLASH QPE average recurrence interval across the accumulation windows (years).
pub const FLASH_ARI_MAX: &str = "CONUS/FLASH_QPE_ARIMAX_00.00";
/// Probability of Severe Hail (%) — confirmed live on the bucket at `CONUS/POSH_00.50`.
pub const POSH: &str = "CONUS/POSH_00.50";
/// Severe Hail Index (dimensionless) — the raw index MESH/POSH are derived from, confirmed live
/// at `CONUS/SHI_00.50`.
pub const SHI: &str = "CONUS/SHI_00.50";
/// National Vertically Integrated Liquid (kg/m²) — confirmed live at `CONUS/VIL_00.50`; distinct
/// from the locally-derived `FieldLayer::VilLocal`, computed from this pane's own Level II
/// volume rather than fetched from MRMS.
pub const VIL: &str = "CONUS/VIL_00.50";
/// Height of the 18-dBZ echo top (km MSL), a national MRMS grid distinct from local and Level III
/// echo-top estimates. The product is published at `CONUS/EchoTop_18_00.50`.
pub const ECHO_TOP_18: &str = "CONUS/EchoTop_18_00.50";
/// Height of the 30-dBZ echo top (km MSL).
pub const ECHO_TOP_30: &str = "CONUS/EchoTop_30_00.50";
/// Height of the 50-dBZ echo top (km MSL).
pub const ECHO_TOP_50: &str = "CONUS/EchoTop_50_00.50";
/// Height of the 60-dBZ echo top (km MSL).
pub const ECHO_TOP_60: &str = "CONUS/EchoTop_60_00.50";

/// Published low- and mid-level rotation-track accumulation windows, in minutes.
pub const ROTATION_WINDOWS: [u16; 6] = [30, 60, 120, 240, 360, 1440];

/// Low-level (0–2 km AGL) rotation-track product path for `minutes`.
/// Unsupported values fall back to 30 minutes.
pub fn rotation_track(minutes: u16) -> &'static str {
    match minutes {
        60 => "CONUS/RotationTrack60min_00.50",
        120 => "CONUS/RotationTrack120min_00.50",
        240 => "CONUS/RotationTrack240min_00.50",
        360 => "CONUS/RotationTrack360min_00.50",
        1440 => "CONUS/RotationTrack1440min_00.50",
        _ => "CONUS/RotationTrack30min_00.50",
    }
}

/// Mid-level (3–6 km AGL) rotation-track product path for `minutes`.
/// Unsupported values fall back to 30 minutes.
pub fn rotation_track_midlevel(minutes: u16) -> &'static str {
    match minutes {
        60 => "CONUS/RotationTrackML60min_00.50",
        120 => "CONUS/RotationTrackML120min_00.50",
        240 => "CONUS/RotationTrackML240min_00.50",
        360 => "CONUS/RotationTrackML360min_00.50",
        1440 => "CONUS/RotationTrackML1440min_00.50",
        _ => "CONUS/RotationTrackML30min_00.50",
    }
}

/// A decoded MRMS reflectivity field: a regular lat/lon grid of dBZ (`NaN` = no data).
#[derive(Clone)]
pub struct MrmsField {
    /// Row-major `ny × nx` dBZ values; row 0 is the northernmost latitude.
    pub values: Vec<f32>,
    pub nx: usize,
    pub ny: usize,
    /// Grid corner longitudes/latitudes (degrees, lon in −180..180).
    pub lon_west: f64,
    pub lon_east: f64,
    pub lat_north: f64,
    pub lat_south: f64,
    pub time: chrono::DateTime<chrono::Utc>,
}

/// Great-circle distance in km between two lat/lon points (haversine).
fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let (dp, dl) = ((lat2 - lat1).to_radians(), (lon2 - lon1).to_radians());
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    6371.0 * 2.0 * a.sqrt().asin()
}

impl MrmsField {
    /// Largest non-NaN grid value within `radius_km` of `(lon, lat)`, or 0.0 if none. Scans a
    /// lat/lon window sized to the radius and haversine-filters. Used for point proximity checks
    /// (e.g. lightning density near a saved location) against a density/intensity grid.
    pub fn max_within_km(&self, lon: f64, lat: f64, radius_km: f64) -> f32 {
        if self.nx == 0 || self.ny == 0 {
            return 0.0;
        }
        let dlon = (self.lon_east - self.lon_west) / self.nx as f64;
        let dlat = (self.lat_north - self.lat_south) / self.ny as f64; // rows go north→south
                                                                       // Degrees covering the radius (latitude ~111 km/deg; widen longitude by 1/cos lat).
        let dlat_deg = radius_km / 111.0;
        let dlon_deg = radius_km / (111.0 * lat.to_radians().cos().abs().max(0.05));
        let cx = ((lon - self.lon_west) / dlon).round() as isize;
        let cy = ((self.lat_north - lat) / dlat).round() as isize;
        let wx = (dlon_deg / dlon.abs()).ceil() as isize + 1;
        let wy = (dlat_deg / dlat.abs()).ceil() as isize + 1;
        let mut best = f32::NEG_INFINITY;
        for iy in (cy - wy).max(0)..=(cy + wy).min(self.ny as isize - 1) {
            for ix in (cx - wx).max(0)..=(cx + wx).min(self.nx as isize - 1) {
                let v = self.values[iy as usize * self.nx + ix as usize];
                if v.is_nan() || v <= best {
                    continue;
                }
                let clon = self.lon_west + (ix as f64 + 0.5) * dlon;
                let clat = self.lat_north - (iy as f64 + 0.5) * dlat;
                if haversine_km(lat, lon, clat, clon) <= radius_km {
                    best = v;
                }
            }
        }
        if best.is_finite() {
            best
        } else {
            0.0
        }
    }

    /// Preserve sparse nonnegative storm signals while reducing resolution. Take the
    /// peak among cell centres in the pixel. At finer resolution (including a point
    /// probe) read only the containing cell, never interpolate across empty cells.
    pub fn storm_peak(&self, lon: f64, lat: f64, half_lon: f64, half_lat: f64) -> Option<f32> {
        fn axis(x: f64, half: f64, width: f64, n: usize) -> Option<std::ops::Range<usize>> {
            if n == 0 || !(0.0..width).contains(&x) {
                return None;
            }
            let scale = n as f64 / width;
            if half * scale <= 0.5 {
                let i = ((x * scale) as usize).min(n - 1);
                return Some(i..i + 1);
            }
            let edge = |v: f64| (((v * scale - 0.5).ceil()) as usize).min(n);
            Some(edge(x - half)..edge(x + half))
        }
        let xs = axis(
            lon - self.lon_west,
            half_lon,
            self.lon_east - self.lon_west,
            self.nx,
        )?;
        let ys = axis(
            self.lat_north - lat,
            half_lat,
            self.lat_north - self.lat_south,
            self.ny,
        )?;
        let mut peak = None;
        for y in ys {
            for x in xs.clone() {
                let v = self.values[y * self.nx + x];
                if v.is_finite() && v >= 0.0 {
                    peak = Some(peak.map_or(v, |p: f32| p.max(v)));
                }
            }
        }
        peak
    }

    /// Value at `(lon, lat)` by bilinear interpolation of the four surrounding cell centres, or
    /// `None` outside the grid. Point sampling for things that walk the field continuously rather
    /// than drawing it as pixels (wind advection); [`max_within_km`](Self::max_within_km) answers a
    /// different question and answers it over a radius.
    ///
    /// NaN-aware: HRRR's scatter regrid leaves holes, so the weights of whichever corners are
    /// finite are renormalised over the corners that survive. That makes an isolated empty cell
    /// invisible and softens the domain edge by half a cell, instead of punching a hole through
    /// every sample that touches one. All four NaN → `None`, same as being off the grid.
    pub fn sample_bilinear(&self, lon: f64, lat: f64) -> Option<f32> {
        if self.nx == 0 || self.ny == 0 {
            return None;
        }
        if lon < self.lon_west
            || lon > self.lon_east
            || lat < self.lat_south
            || lat > self.lat_north
        {
            return None;
        }
        let dlon = (self.lon_east - self.lon_west) / self.nx as f64;
        let dlat = (self.lat_north - self.lat_south) / self.ny as f64; // rows go north→south
                                                                       // Cell *centres* sit half a cell in from the corners, as max_within_km also assumes.
        let fx = (lon - self.lon_west) / dlon - 0.5;
        let fy = (self.lat_north - lat) / dlat - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = ((fx - x0) as f32, (fy - y0) as f32);
        let (x0, y0) = (x0 as isize, y0 as isize);
        let mut acc = 0.0f32;
        let mut wsum = 0.0f32;
        for (dx, dy, w) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            let (x, y) = (x0 + dx, y0 + dy);
            if x < 0 || y < 0 || x >= self.nx as isize || y >= self.ny as isize {
                continue;
            }
            let v = self.values[y as usize * self.nx + x as usize];
            if !v.is_finite() {
                continue;
            }
            acc += v * w;
            wsum += w;
        }
        (wsum > 0.0).then(|| acc / wsum)
    }

    /// Max-pool the grid down so both dimensions are `<= max_dim` (GPU texture limits). Some MRMS
    /// products (rotation tracks, AzShear) are 14000×7000 — larger than the 8192 texture cap.
    /// Max-pooling keeps the strongest signal in each block (right for shear/reflectivity).
    /// Every `n`-th cell, so the result is the largest grid no wider or taller than `max_dim`.
    ///
    /// Unlike [`decimated`](Self::decimated), which max-pools, this keeps whole grid points. A
    /// profile has to stay a profile: the max dewpoint of a block, over the max wind of the same
    /// block, is a column that exists nowhere.
    pub fn subsampled(&self, max_dim: usize) -> MrmsField {
        let factor = self.nx.max(self.ny).div_ceil(max_dim).max(1);
        if factor <= 1 {
            return self.clone();
        }
        let nx = self.nx.div_ceil(factor);
        let ny = self.ny.div_ceil(factor);
        let mut values = Vec::with_capacity(nx * ny);
        for oy in 0..ny {
            for ox in 0..nx {
                values.push(self.values[(oy * factor) * self.nx + ox * factor]);
            }
        }
        MrmsField {
            values,
            nx,
            ny,
            // The kept cells span the same corners minus whatever the last step overshoots.
            lon_west: self.lon_west,
            lon_east: self.lon_west
                + (nx - 1) as f64 * (self.lon_east - self.lon_west) / (self.nx - 1).max(1) as f64
                    * factor as f64,
            lat_north: self.lat_north,
            lat_south: self.lat_north
                - (ny - 1) as f64 * (self.lat_north - self.lat_south) / (self.ny - 1).max(1) as f64
                    * factor as f64,
            time: self.time,
        }
    }

    /// The part of the grid inside `[west, south, east, north]` (degrees), in whole cells so every
    /// value keeps its own place (cells are `(east - west) / nx` wide, as [`crate::route::grid_value`]
    /// reads them). `None` when the box misses the grid.
    pub fn cropped(&self, west: f64, south: f64, east: f64, north: f64) -> Option<MrmsField> {
        if self.nx == 0 || self.ny == 0 || self.values.len() != self.nx * self.ny {
            return None;
        }
        let dx = (self.lon_east - self.lon_west) / self.nx as f64;
        let dy = (self.lat_north - self.lat_south) / self.ny as f64;
        if dx <= 0.0 || dy <= 0.0 {
            return None;
        }
        // Negative bounds saturate to 0 in the casts, so a box wholly off one side comes out empty.
        let c0 = ((west - self.lon_west) / dx).floor().max(0.0) as usize;
        let c1 = ((east - self.lon_west) / dx).ceil().min(self.nx as f64) as usize;
        let r0 = ((self.lat_north - north) / dy).floor().max(0.0) as usize;
        let r1 = ((self.lat_north - south) / dy).ceil().min(self.ny as f64) as usize;
        if c0 >= c1 || r0 >= r1 {
            return None;
        }
        let mut values = Vec::with_capacity((c1 - c0) * (r1 - r0));
        for r in r0..r1 {
            values.extend_from_slice(&self.values[r * self.nx + c0..r * self.nx + c1]);
        }
        Some(MrmsField {
            values,
            nx: c1 - c0,
            ny: r1 - r0,
            lon_west: self.lon_west + c0 as f64 * dx,
            lon_east: self.lon_west + c1 as f64 * dx,
            lat_north: self.lat_north - r0 as f64 * dy,
            lat_south: self.lat_north - r1 as f64 * dy,
            time: self.time,
        })
    }

    pub fn decimated(self, max_dim: usize) -> MrmsField {
        let factor = self.nx.max(self.ny).div_ceil(max_dim);
        if factor <= 1 {
            return self; // already fits — hand the grid straight back, no copy
        }
        let nx = self.nx.div_ceil(factor);
        let ny = self.ny.div_ceil(factor);
        let mut values = vec![f32::NAN; nx * ny];
        // One output row per task: rows are disjoint slices of `values`, so the result is
        // identical to the serial scan.
        let pool_row = |oy: usize, row: &mut [f32]| {
            for (ox, out) in row.iter_mut().enumerate() {
                let mut best = f32::NAN;
                for dy in 0..factor {
                    let sy = oy * factor + dy;
                    if sy >= self.ny {
                        break;
                    }
                    for dx in 0..factor {
                        let sx = ox * factor + dx;
                        if sx >= self.nx {
                            break;
                        }
                        let v = self.values[sy * self.nx + sx];
                        if v.is_finite() && (best.is_nan() || v > best) {
                            best = v;
                        }
                    }
                }
                *out = best;
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            values
                .par_chunks_mut(nx)
                .enumerate()
                .for_each(|(oy, row)| pool_row(oy, row));
        }
        #[cfg(target_arch = "wasm32")]
        for (oy, row) in values.chunks_mut(nx).enumerate() {
            pool_row(oy, row);
        }
        MrmsField {
            values,
            nx,
            ny,
            lon_west: self.lon_west,
            lon_east: self.lon_east,
            lat_north: self.lat_north,
            lat_south: self.lat_south,
            time: self.time,
        }
    }
}

/// Fetch + decode the latest CONUS mosaic for `product` (see [`REFLECTIVITY`], [`LIGHTNING`]).
pub async fn fetch_latest(http: &reqwest::Client, product: &str) -> anyhow::Result<MrmsField> {
    Ok(fetch_latest_stamped(http, product).await?.data)
}

/// Fetch an existing MRMS product with exact valid and local receipt times.
pub async fn fetch_latest_stamped(
    http: &reqwest::Client,
    product: &str,
) -> anyhow::Result<crate::field::Stamped<MrmsField>> {
    let key = latest_key(http, product).await?;
    fetch_key_stamped(http, product, &key, None).await
}

/// Fetch the nearest archived MRMS object within a strict valid-time tolerance.
/// An unavailable hour is an error; it must never silently become the current live field.
pub async fn fetch_nearest_stamped(
    http: &reqwest::Client,
    product: &str,
    target: DateTime<Utc>,
    tolerance: Duration,
) -> anyhow::Result<crate::field::Stamped<MrmsField>> {
    fetch_nearest(http, product, target, tolerance, None).await
}

/// [`fetch_nearest_stamped`] for scoring a forecast against: a cell inside radar coverage with
/// no echo (MRMS's −99) reads `no_echo` instead of missing, so "nothing there" counts against a
/// forecast echo. Outside coverage (−999) stays missing.
pub async fn fetch_nearest_for_scoring(
    http: &reqwest::Client,
    product: &str,
    target: DateTime<Utc>,
    tolerance: Duration,
    no_echo: f32,
) -> anyhow::Result<crate::field::Stamped<MrmsField>> {
    fetch_nearest(http, product, target, tolerance, Some(no_echo)).await
}

async fn fetch_nearest(
    http: &reqwest::Client,
    product: &str,
    target: DateTime<Utc>,
    tolerance: Duration,
    no_echo: Option<f32>,
) -> anyhow::Result<crate::field::Stamped<MrmsField>> {
    anyhow::ensure!(
        tolerance >= Duration::zero() && tolerance <= Duration::minutes(120),
        "MRMS archive tolerance must be between 0 and 120 minutes"
    );
    let candidates = archive_candidates(http, product, target, tolerance).await?;
    let key = nearest_archive_key(&candidates, target, tolerance)
        .ok_or_else(|| anyhow::anyhow!("no {product} MRMS frame within {tolerance} of {target}"))?;
    let field = fetch_key_stamped(http, product, key, no_echo).await?;
    anyhow::ensure!(
        !crate::time_align::TimeOffset::between(field.stamp.valid_time, target, tolerance)
            .outside_tolerance,
        "{product} decoded valid time {} differs from requested {target} by more than {tolerance}",
        field.stamp.valid_time
    );
    Ok(field)
}

/// Every archived key of `product` in the hours `target ± tolerance` touches, with its time.
async fn archive_candidates(
    http: &reqwest::Client,
    product: &str,
    target: DateTime<Utc>,
    tolerance: Duration,
) -> anyhow::Result<Vec<(String, DateTime<Utc>)>> {
    let first = hour_start(target - tolerance)?;
    let last = hour_start(target + tolerance)?;
    let mut hours = Vec::new();
    let mut hour = first;
    loop {
        hours.push(hour);
        if hour == last {
            break;
        }
        hour = hour
            .checked_add_signed(Duration::hours(1))
            .ok_or_else(|| anyhow::anyhow!("MRMS archive hour overflow"))?;
    }
    let lists = futures_util::future::try_join_all(hours.into_iter().map(|hour| async move {
        let prefix = archive_hour_prefix(product, hour);
        let listed = async {
            Ok::<_, anyhow::Error>(
                http.get(format!(
                    "{BUCKET}/?list-type=2&prefix={prefix}&max-keys=1000"
                ))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?,
            )
        }
        .await;
        let store = crate::objcache::store().map(|s| s.as_ref());
        let record = format!("list:{prefix}");
        let xml = match listed {
            Ok(xml) => {
                remember_in(store, &record, &xml).await;
                xml
            }
            // No signal: the hour as it was last listed here, so frames already kept still play.
            Err(e) => recall_in(store, &record).await.ok_or(e)?,
        };
        anyhow::ensure!(
            !xml.contains("<IsTruncated>true</IsTruncated>"),
            "MRMS archive listing was truncated for {prefix}"
        );
        Ok::<_, anyhow::Error>(keys_in_listing(&xml, product))
    }))
    .await?;
    Ok(lists.into_iter().flatten().collect())
}

/// The analysis at `target` for a product of value kind `kind` (1008.md E2): the archived frame
/// at exactly that time when there is one, else the two frames either side within `tolerance`
/// blended in time ([`crate::field::blend_frames`]). Falls back to the nearest single frame when
/// blending does not apply: a categorical or accumulated product, no frame on one side (the
/// newest end of a live day), or frames on different grids.
pub async fn fetch_blended_stamped(
    http: &reqwest::Client,
    product: &str,
    target: DateTime<Utc>,
    tolerance: Duration,
    kind: crate::field::ValueKind,
) -> anyhow::Result<crate::field::Stamped<MrmsField>> {
    anyhow::ensure!(
        tolerance >= Duration::zero() && tolerance <= Duration::minutes(120),
        "MRMS archive tolerance must be between 0 and 120 minutes"
    );
    let candidates = archive_candidates(http, product, target, tolerance).await?;
    if let Some((before, after)) = bracketing_keys(&candidates, target, tolerance, kind) {
        let (a, b) = futures_util::future::try_join(
            fetch_key_stamped(http, product, before, None),
            fetch_key_stamped(http, product, after, None),
        )
        .await?;
        if let Ok(blended) = crate::field::blend_frames(&a, &b, target, kind) {
            return Ok(blended);
        }
    }
    fetch_nearest(http, product, target, tolerance, None).await
}

/// The keys either side of `target` to blend, when `kind` may be blended and both exist within
/// `tolerance`; `None` for an exact frame (read as it is) or no bracket.
fn bracketing_keys(
    candidates: &[(String, DateTime<Utc>)],
    target: DateTime<Utc>,
    tolerance: Duration,
    kind: crate::field::ValueKind,
) -> Option<(&str, &str)> {
    let frames: Vec<_> = candidates
        .iter()
        .map(|(_, valid)| crate::time_align::FrameTime {
            valid: *valid,
            run: None,
        })
        .collect();
    match crate::time_align::select(
        &frames,
        target,
        crate::time_align::TimePolicy::InterpolateLinear,
        Some(tolerance),
        kind,
    )? {
        crate::time_align::FrameSelection::Blend { before, after, .. } => {
            Some((candidates[before].0.as_str(), candidates[after].0.as_str()))
        }
        crate::time_align::FrameSelection::Single { .. } => None,
    }
}

fn nearest_archive_key(
    candidates: &[(String, DateTime<Utc>)],
    target: DateTime<Utc>,
    tolerance: Duration,
) -> Option<&str> {
    let frames: Vec<_> = candidates
        .iter()
        .map(|(_, valid)| crate::time_align::FrameTime {
            valid: *valid,
            run: None,
        })
        .collect();
    let index = crate::time_align::select(
        &frames,
        target,
        crate::time_align::TimePolicy::Nearest,
        Some(tolerance),
        crate::field::ValueKind::Scalar,
    )
    .and_then(crate::time_align::FrameSelection::single_index)?;
    Some(candidates[index].0.as_str())
}

fn hour_start(time: DateTime<Utc>) -> anyhow::Result<DateTime<Utc>> {
    time.with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .ok_or_else(|| anyhow::anyhow!("invalid MRMS archive hour"))
}

fn archive_hour_prefix(product: &str, hour: DateTime<Utc>) -> String {
    let day = hour.format("%Y%m%d");
    let filename = product.rsplit('/').next().unwrap_or_default();
    format!("{product}/{day}/MRMS_{filename}_{day}-{:02}", hour.hour())
}

fn keys_in_listing(xml: &str, product: &str) -> Vec<(String, DateTime<Utc>)> {
    let filename = product.rsplit('/').next().unwrap_or_default();
    let filename_prefix = format!("MRMS_{filename}_");
    xml.match_indices("<Key>")
        .filter_map(|(start, _)| {
            let rest = &xml[start + 5..];
            let end = rest.find("</Key>")?;
            let key = &rest[..end];
            let basename = key.strip_prefix(product)?.strip_prefix('/')?;
            let (day, name) = basename.split_once('/')?;
            let timestamp = name
                .strip_prefix(&filename_prefix)?
                .strip_suffix(".grib2.gz")?;
            if !timestamp.starts_with(day) {
                return None;
            }
            let naive = chrono::NaiveDateTime::parse_from_str(timestamp, "%Y%m%d-%H%M%S").ok()?;
            Some((key.to_string(), naive.and_utc()))
        })
        .collect()
}

async fn fetch_key_stamped(
    http: &reqwest::Client,
    product: &str,
    key: &str,
    no_echo: Option<f32>,
) -> anyhow::Result<crate::field::Stamped<MrmsField>> {
    let url = format!("{BUCKET}/{key}");
    // A key names one minute's file for good, so it is kept (`objcache`) and a re-read — scrubbing
    // back, a reload — costs nothing.
    let gz = crate::objcache::cached(
        &crate::objcache::MRMS,
        &url,
        crate::objcache::is_whole_gzip,
        async {
            Ok(http
                .get(&url)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec())
        },
    )
    .await?;
    let received_time = chrono::Utc::now();
    let raw = gunzip(&gz)?;
    // gribberish can panic on some MRMS product packings (a slice off-by-one on rotation-track /
    // AzShear grids). Contain it so a bad product surfaces as an error, never a process abort.
    let mut data = crate::task::guarded(|| match no_echo {
        None => decode_grib2(&raw),
        Some(floor) => decode_grib2_scoring(&raw, floor),
    })
    .unwrap_or_else(|_| anyhow::bail!("grib decode panicked for {product}"))?;
    if let Some(descriptor) = catalog::find_by_path(product) {
        descriptor.field.normalize_missing(&mut data.values);
    }
    let stamp = crate::field::DataStamp {
        source_id: BUCKET.into(),
        product_id: product.into(),
        issue_time: None,
        run_time: None,
        valid_time: data.time,
        received_time,
        source_latency: None,
        is_forecast: false,
        is_derived: true,
        quality: crate::field::QualitySummary::Unknown,
        grid: Some(crate::field::GridProvenance::native(&data)),
    };
    Ok(crate::field::Stamped { data, stamp })
}

/// Newest key seen per product, so refreshes can ask S3 only for what came after it.
static LAST_SEEN: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> =
    std::sync::Mutex::new(None);

/// Forget the newest keys seen this run, as a new process starts: for a test of what a start
/// with no signal can read.
#[doc(hidden)]
pub fn forget_newest_keys() {
    if let Ok(mut g) = LAST_SEEN.lock() {
        *g = None;
    }
}

/// Find the newest object key (list today's UTC folder, with a yesterday fallback).
///
/// MRMS writes a file every couple of minutes, so a day folder holds hundreds of keys and the
/// first listing of a product is a few hundred kilobytes of XML — once every refresh, per layer.
/// After that first call we remember the newest key and pass it as `start-after`, which is
/// lexicographically ordered the same way the timestamps in the names are: the refresh listing
/// then contains only the handful of files written since. An empty result means nothing new, and
/// the remembered key is still the answer.
async fn latest_key(http: &reqwest::Client, product: &str) -> anyhow::Result<String> {
    let known = LAST_SEEN
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|m| m.get(product).cloned()));
    let today = chrono::Utc::now().date_naive();
    for day in [today, today.pred_opt().unwrap_or(today)] {
        let prefix = format!("{product}/{}/", day.format("%Y%m%d"));
        // `start-after` only helps within the folder the known key belongs to.
        let after = match &known {
            Some(k) if k.starts_with(&prefix) => format!("&start-after={k}"),
            _ => String::new(),
        };
        let url = format!("{BUCKET}/?list-type=2&prefix={prefix}&max-keys=2000{after}");
        let Ok(resp) = http.get(&url).send().await else {
            continue;
        };
        let Ok(xml) = resp.text().await else { continue };
        if let Some(key) = last_key(&xml) {
            if let Ok(mut g) = LAST_SEEN.lock() {
                g.get_or_insert_with(Default::default)
                    .insert(product.to_string(), key.clone());
            }
            remember_in(
                crate::objcache::store().map(|s| s.as_ref()),
                &format!("latest:{product}"),
                &key,
            )
            .await;
            return Ok(key);
        }
        // Nothing newer than what we already have.
        if !after.is_empty() {
            if let Some(k) = known {
                return Ok(k);
            }
        }
    }
    // No signal at all (a start with none, say): the newest key listed here before, whose file
    // the cache most likely holds. Its own valid time travels with the field, so it is shown
    // as old as it is.
    if let Some(key) = known.or(recall_in(
        crate::objcache::store().map(|s| s.as_ref()),
        &format!("latest:{product}"),
    )
    .await)
    {
        return Ok(key);
    }
    anyhow::bail!("no MRMS objects found for today or yesterday")
}

/// Keep `text` under `record` in the MRMS space (a listing, or a product's newest key), for a
/// later request that gets no answer. Best effort, like the cache itself.
async fn remember_in(store: Option<&dyn crate::objcache::ObjectStore>, record: &str, text: &str) {
    if let Some(store) = store {
        store
            .put(&crate::objcache::MRMS, record, text.as_bytes().to_vec())
            .await;
    }
}

/// What [`remember_in`] kept under `record`, if anything.
async fn recall_in(
    store: Option<&dyn crate::objcache::ObjectStore>,
    record: &str,
) -> Option<String> {
    let bytes = store?.get(&crate::objcache::MRMS, record).await?;
    String::from_utf8(bytes).ok().filter(|t| !t.is_empty())
}

fn gunzip(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}

/// Decode a single-message GRIB2 into a [`MrmsField`].
///
/// Shared with [`crate::nohrsc`]: NOHRSC's snowfall analysis is the same plate-carrée single
/// message with the same very-negative missing convention, so it decodes the same way.
// `pub` for the fuzz target only (fuzz/fuzz_targets/grib_decode.rs), which calls it without the
// production `catch_unwind` — hidden from the docs because it is not part of the API.
#[doc(hidden)]
pub fn decode_grib2(raw: &[u8]) -> anyhow::Result<MrmsField> {
    // Neither sentinel draws: very negative is NaN.
    decode_grib2_mapped(raw, |v| if v < -90.0 { f32::NAN } else { v as f32 })
}

/// [`decode_grib2`] keeping the difference between no echo and no coverage: MRMS's −99 (inside
/// radar coverage, nothing above its floor) reads `no_echo`; −999 (outside coverage) stays NaN.
pub fn decode_grib2_scoring(raw: &[u8], no_echo: f32) -> anyhow::Result<MrmsField> {
    decode_grib2_mapped(raw, move |v| {
        if v < -500.0 {
            f32::NAN
        } else if v < -90.0 {
            no_echo
        } else {
            v as f32
        }
    })
}

fn decode_grib2_mapped(
    raw: &[u8],
    mask: impl Fn(f64) -> f32 + Sync + Send,
) -> anyhow::Result<MrmsField> {
    // Section 0 is 16 bytes: "GRIB", two reserved, discipline, edition, then the total message
    // length. A length that disagrees with what we hold means the message is truncated or forged,
    // and the decoder grinds through the whole claimed length looking for sections that are not
    // there — a 28-byte input took minutes (fuzz/fuzz_targets/grib_decode.rs).
    const SECTION_0_LEN: u64 = 16;
    if raw.len() < SECTION_0_LEN as usize || !raw.starts_with(b"GRIB") {
        anyhow::bail!("not a GRIB2 message");
    }
    let declared = u64::from_be_bytes(raw[8..16].try_into().unwrap_or_default());
    if declared < SECTION_0_LEN || declared > raw.len() as u64 {
        anyhow::bail!(
            "GRIB2 message claims {declared} bytes; {} are present",
            raw.len()
        );
    }
    let msg = read_message(raw, 0).ok_or_else(|| anyhow::anyhow!("no GRIB2 message"))?;
    let time = msg
        .forecast_date()
        .map_err(|e| anyhow::anyhow!("invalid GRIB valid time: {e:?}"))?;
    let dm = DataMessage::try_from(&msg).map_err(|e| anyhow::anyhow!("grib decode: {e:?}"))?;
    let (ny, nx) = dm.metadata.grid_shape;
    let (lat0, lon0) = dm.metadata.projector.latlng_start();
    let (lat1, lon1) = dm.metadata.projector.latlng_end();

    // MRMS encodes outside radar coverage as -999 and, inside it, no echo as -99 (checked on a
    // live composite: -99 fills the interior of the US, -999 the oceans and beyond).
    let mask = |v: &f64| mask(*v);
    // 7000x3500 elements on the CONUS mosaics — worth the split. `map` is order-preserving in
    // rayon, so the output is identical to the serial version.
    #[cfg(not(target_arch = "wasm32"))]
    let values: Vec<f32> = {
        use rayon::prelude::*;
        dm.data.par_iter().map(mask).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let values: Vec<f32> = dm.data.iter().map(mask).collect();
    anyhow::ensure!(
        values.len() == nx * ny,
        "grid size {}x{} != {} values",
        nx,
        ny,
        values.len()
    );

    // GRIB gives the first and last grid *points*, which are cell centres, while `MrmsField`'s
    // corners are the grid's outer edges (`sample_bilinear`, `max_within_km` and the renderer all
    // put centres half a cell in from them). Taking the points as the edges drew and probed every
    // MRMS layer half a cell (~0.5 km) north-west of where it is, at a cell size of 0.0099986°
    // instead of 0.01°; widening by half a cell each way puts it back.
    let (half_lon, half_lat) = edge_margins(lon0, lon1, nx, lat0, lat1, ny);
    Ok(MrmsField {
        values,
        nx,
        ny,
        lon_west: wrap_lon(lon0.min(lon1)) - half_lon,
        lon_east: wrap_lon(lon0.max(lon1)) + half_lon,
        lat_north: lat0.max(lat1) + half_lat,
        lat_south: lat0.min(lat1) - half_lat,
        time,
    })
}

/// Half a cell in longitude and latitude, from the first and last grid-point centres and the
/// point counts; zero along an axis with a single point, which has no spacing to go by.
fn edge_margins(lon0: f64, lon1: f64, nx: usize, lat0: f64, lat1: f64, ny: usize) -> (f64, f64) {
    let half = |a: f64, b: f64, n: usize| {
        if n > 1 {
            (b - a).abs() / (n - 1) as f64 / 2.0
        } else {
            0.0
        }
    };
    (half(lon0, lon1, nx), half(lat0, lat1, ny))
}

/// Wrap a 0..360 longitude into −180..180.
fn wrap_lon(lon: f64) -> f64 {
    if lon > 180.0 {
        lon - 360.0
    } else {
        lon
    }
}

/// The last `<Key>` in an S3 list-objects-v2 XML response (ascending sort → newest last).
fn last_key(xml: &str) -> Option<String> {
    xml.rmatch_indices("<Key>").next().and_then(|(i, _)| {
        let rest = &xml[i + 5..];
        rest.find("</Key>").map(|e| rest[..e].to_string())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn watch_rain_products_preserve_zero_and_mask_both_missing_codes() {
        for (slug, path) in [
            ("preciprate", PRECIP_RATE),
            ("qpe1h", QPE_01H),
            ("qpe3h", QPE_03H),
            ("qpe6h", QPE_06H),
            ("qpe12h", QPE_12H),
            ("qpe24h", QPE_24H),
        ] {
            let product = catalog::find(slug).unwrap();
            assert_eq!(product.path(0, 0, 0), path);
            let mut values = [-1., -3., 0., 0.1, 42.];
            product.field.normalize_missing(&mut values);
            assert!(values[0].is_nan() && values[1].is_nan());
            assert_eq!(&values[2..], &[0., 0.1, 42.]);
        }
    }

    #[test]
    fn precip_type_follows_the_mrms_domain() {
        for (lon, lat, want) in [
            (-97.5, 35.4, "CONUS/"),   // Oklahoma City
            (-149.9, 61.2, "ALASKA/"), // Anchorage
            (-157.9, 21.3, "HAWAII/"), // Honolulu
            (-66.1, 18.4, "CARIB/"),   // San Juan
            (144.8, 13.4, "GUAM/"),    // Hagatna
            (-0.1, 51.5, "CONUS/"),    // London: no domain, CONUS by default
            (-80.2, 25.8, "CONUS/"),   // Miami sits in both; CONUS wins
        ] {
            let path = precip_type_at(lon, lat);
            assert!(path.starts_with(want), "{lon},{lat} -> {path}");
            assert_eq!(
                catalog::find_by_path(path).unwrap().field.id.0,
                "preciptype",
                "{path}"
            );
        }
        assert!(catalog::find_by_path("ALASKA/PrecipRate_00.00").is_none());
    }

    /// Every PrecipFlag domain decodes and its grid sits inside the box used to choose it.
    #[test]
    #[ignore = "network"]
    fn precip_type_domains_live() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let http = reqwest::Client::new();
        for (path, b) in PRECIP_TYPE_DOMAINS {
            let f = rt.block_on(fetch_latest_stamped(&http, path)).unwrap();
            let g = &f.data;
            println!(
                "{path}: {}x{} lon {:.2}..{:.2} lat {:.2}..{:.2} valid {}",
                g.nx, g.ny, g.lon_west, g.lon_east, g.lat_south, g.lat_north, f.stamp.valid_time
            );
            let mid = ((b.west + b.east) / 2.0, (b.south + b.north) / 2.0);
            assert!(g.lon_west <= mid.0 && mid.0 <= g.lon_east, "{path}");
            assert!(g.lat_south <= mid.1 && mid.1 <= g.lat_north, "{path}");
            assert_eq!(f.stamp.product_id, path);
        }
    }

    use super::*;

    /// A listing and a newest key kept for no signal read back as kept, and nothing is
    /// invented where nothing was kept (or there is no store).
    #[tokio::test]
    async fn listings_kept_for_no_signal_read_back() {
        let store = crate::objcache::testing::MemStore::default();
        let s: Option<&dyn crate::objcache::ObjectStore> = Some(&store);
        assert_eq!(
            recall_in(s, "latest:CONUS/MergedReflectivityQCComposite_00.50").await,
            None
        );
        let key = "CONUS/MergedReflectivityQCComposite_00.50/20261012/MRMS_MergedReflectivityQCComposite_00.50_20261012-181040.grib2.gz";
        remember_in(s, "latest:CONUS/MergedReflectivityQCComposite_00.50", key).await;
        assert_eq!(
            recall_in(s, "latest:CONUS/MergedReflectivityQCComposite_00.50")
                .await
                .as_deref(),
            Some(key)
        );
        remember_in(s, "list:x", "<Key>a</Key>").await;
        assert_eq!(
            recall_in(s, "list:x").await.as_deref(),
            Some("<Key>a</Key>")
        );
        assert_eq!(recall_in(None, "list:x").await, None);
    }

    /// The CONUS mosaic's GRIB grid: first point (54.995 N, 129.995 W), last (20.005 N, 60.005 W),
    /// 7000 x 3500 at 0.01°. Its edges are the round numbers, half a cell out from those points.
    #[test]
    fn grid_edges_sit_half_a_cell_out_from_the_first_and_last_points() {
        let (hlon, hlat) = edge_margins(-129.995, -60.005, 7000, 54.995, 20.005, 3500);
        assert!((hlon - 0.005).abs() < 1e-9 && (hlat - 0.005).abs() < 1e-9);
        assert!((-129.995 - hlon - -130.0f64).abs() < 1e-9);
        // So one cell is exactly the product's 0.01°, which it was not before.
        let width = (-60.005 + hlon) - (-129.995 - hlon);
        assert!((width / 7000.0 - 0.01).abs() < 1e-12, "{}", width / 7000.0);
        assert_eq!(edge_margins(-98.0, -98.0, 1, 35.0, 35.0, 1), (0.0, 0.0));
    }

    #[test]
    fn archive_keys_select_nearest_across_utc_midnight_without_live_fallback() {
        let product = REFLECTIVITY;
        let xml = format!(
            "<ListBucketResult><Contents><Key>{product}/20260717/MRMS_MergedReflectivityQCComposite_00.50_20260717-235800.grib2.gz</Key></Contents>\
             <Contents><Key>{product}/20260718/MRMS_MergedReflectivityQCComposite_00.50_20260718-000200.grib2.gz</Key></Contents>\
             <Contents><Key>{product}/20260718/latest.grib2.gz</Key></Contents>\
             <Contents><Key>CONUS/Other/20260718/20260718-000000.grib2.gz</Key></Contents></ListBucketResult>"
        );
        let candidates = keys_in_listing(&xml, product);
        assert_eq!(candidates.len(), 2);
        let target = DateTime::parse_from_rfc3339("2026-07-18T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            archive_hour_prefix(product, hour_start(target).unwrap()),
            format!("{product}/20260718/MRMS_MergedReflectivityQCComposite_00.50_20260718-00")
        );
        assert!(nearest_archive_key(&candidates, target, Duration::minutes(1)).is_none());
        let earlier = format!(
            "{product}/20260717/MRMS_MergedReflectivityQCComposite_00.50_20260717-235800.grib2.gz"
        );
        assert_eq!(
            nearest_archive_key(&candidates, target, Duration::minutes(2)),
            Some(earlier.as_str())
        );
    }

    /// Live (network): two consecutive archived reflectivity frames from about 90 minutes ago,
    /// blended at a quarter of the way between them, checked cell by cell against the two frames.
    /// Writes `target/parity-review/m5.4/mrms-blend-live.txt`.
    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    #[ignore = "network: MRMS archive"]
    async fn mrms_blend_live() {
        use crate::field::ValueKind;
        let http = reqwest::Client::new();
        let around = Utc::now() - Duration::minutes(90);
        let mut keys = archive_candidates(&http, REFLECTIVITY, around, Duration::minutes(10))
            .await
            .unwrap();
        keys.sort_by_key(|(_, t)| *t);
        let pair = keys
            .windows(2)
            .find(|w| (w[0].1 - around).abs() < Duration::minutes(10) && w[1].1 > w[0].1)
            .expect("two consecutive frames");
        let (t0, t1) = (pair[0].1, pair[1].1);
        let at = t0 + (t1 - t0) / 4;
        let blended = fetch_blended_stamped(
            &http,
            REFLECTIVITY,
            at,
            Duration::minutes(5),
            ValueKind::Scalar,
        )
        .await
        .unwrap();
        // A fresh client for the reference frames: the decode above leaves the pooled
        // connections idle long enough that the bucket has closed them.
        let http = reqwest::Client::new();
        let a = fetch_key_stamped(&http, REFLECTIVITY, &pair[0].0, None)
            .await
            .unwrap();
        let b = fetch_key_stamped(&http, REFLECTIVITY, &pair[1].0, None)
            .await
            .unwrap();
        let blend = blended.stamp.grid.as_ref().unwrap().blend.expect("blended");
        assert_eq!((blend.before, blend.after), (t0, t1));
        assert_eq!(blended.stamp.valid_time, at);
        let (mut both, mut checked, mut worst) = (0usize, 0usize, 0f32);
        for ((x, y), m) in a
            .data
            .values
            .iter()
            .zip(&b.data.values)
            .zip(&blended.data.values)
        {
            if x.is_finite() && y.is_finite() {
                both += 1;
                let want = x + (y - x) * blend.weight_after as f32;
                worst = worst.max((m - want).abs());
                checked += 1;
            } else {
                assert!(
                    m.is_nan(),
                    "a cell missing in either frame is missing in the blend"
                );
            }
        }
        let report = format!(
            "MRMS {REFLECTIVITY}\nframes {t0} and {t1}\nblended at {at} (weight_after {:.3})\n\
             cells {}; finite in both frames {both}; checked {checked}; worst |blend - lerp| {worst:e} dBZ\n",
            blend.weight_after,
            blended.data.values.len()
        );
        print!("{report}");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/parity-review/m5.4");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mrms-blend-live.txt"), report).unwrap();
        assert!(both > 0 && worst < 1e-3);
    }

    #[test]
    fn a_blend_takes_the_frames_either_side_and_never_for_categories() {
        use crate::field::ValueKind;
        let product = REFLECTIVITY;
        let key = |hms: &str| {
            format!("{product}/20260718/MRMS_MergedReflectivityQCComposite_00.50_20260718-{hms}.grib2.gz")
        };
        let xml = format!(
            "<ListBucketResult><Contents><Key>{}</Key></Contents><Contents><Key>{}</Key></Contents>\
             <Contents><Key>{}</Key></Contents></ListBucketResult>",
            key("000000"),
            key("000200"),
            key("000400")
        );
        let candidates = keys_in_listing(&xml, product);
        let at = |m: u32, s: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 7, 18)
                .unwrap()
                .and_hms_opt(0, m, s)
                .unwrap()
                .and_utc()
        };
        let tol = Duration::minutes(5);
        let (a, b) = (key("000200"), key("000400"));
        assert_eq!(
            bracketing_keys(&candidates, at(3, 0), tol, ValueKind::Scalar),
            Some((a.as_str(), b.as_str()))
        );
        assert_eq!(
            bracketing_keys(&candidates, at(2, 0), tol, ValueKind::Scalar),
            None,
            "an exact frame is read as it is"
        );
        assert_eq!(
            bracketing_keys(&candidates, at(5, 0), tol, ValueKind::Scalar),
            None,
            "nothing after the newest frame: the nearest is used"
        );
        assert_eq!(
            bracketing_keys(&candidates, at(3, 0), tol, ValueKind::Categorical),
            None
        );
        assert_eq!(
            bracketing_keys(&candidates, at(3, 0), tol, ValueKind::Accumulation),
            None
        );
        assert_eq!(
            bracketing_keys(
                &candidates,
                at(3, 0),
                Duration::seconds(30),
                ValueKind::Scalar
            ),
            None,
            "frames beyond the tolerance are not blended"
        );
    }

    #[test]
    fn display_decimation_retains_source_provenance() {
        use crate::field::{DataStamp, QualitySummary, Stamped};
        let mut grid = linear_field();
        grid.time = chrono::DateTime::from_timestamp(1_000, 0).unwrap();
        let stamp = DataStamp {
            source_id: BUCKET.into(),
            product_id: REFLECTIVITY.into(),
            issue_time: None,
            run_time: None,
            valid_time: grid.time,
            received_time: grid.time + chrono::Duration::seconds(42),
            source_latency: None,
            is_forecast: false,
            is_derived: true,
            quality: QualitySummary::Unknown,
            grid: None,
        };
        let result = Stamped {
            data: grid,
            stamp: stamp.clone(),
        }
        .map(|grid| grid.decimated(2));
        assert_eq!((result.data.nx, result.data.ny), (2, 2));
        assert_eq!(result.data.time, stamp.valid_time);
        assert_eq!(result.stamp, stamp);
        assert_eq!(result.stamp.age_at(stamp.received_time).num_seconds(), 42);
    }

    #[test]
    fn display_reduction_records_native_geometry_and_keeps_categories_discrete() {
        use crate::field::{DataStamp, DisplayTransform, QualitySummary, Stamped, ValueKind};
        let mut grid = linear_field();
        grid.values = (0..16).map(|v| (v % 2) as f32).collect();
        let stamp = DataStamp {
            source_id: BUCKET.into(),
            product_id: PRECIP_TYPE.into(),
            issue_time: None,
            run_time: None,
            valid_time: grid.time,
            received_time: grid.time,
            source_latency: None,
            is_forecast: false,
            is_derived: true,
            quality: QualitySummary::Unknown,
            grid: Some(crate::field::GridProvenance::native(&grid)),
        };
        let categorical = Stamped {
            data: grid.clone(),
            stamp: stamp.clone(),
        }
        .for_display(2, ValueKind::Categorical);
        assert_eq!(categorical.data.values.len(), 4);
        assert!(categorical
            .data
            .values
            .iter()
            .all(|v| *v == 0.0 || *v == 1.0));
        let geometry = categorical.stamp.grid.unwrap();
        assert_eq!((geometry.native.nx, geometry.native.ny), (4, 4));
        assert_eq!((geometry.displayed.nx, geometry.displayed.ny), (2, 2));
        assert_eq!(geometry.transform, DisplayTransform::NearestCell);

        let scalar = Stamped { data: grid, stamp }.for_display(2, ValueKind::Scalar);
        let geometry = scalar.stamp.grid.unwrap();
        assert_eq!(
            geometry.transform,
            DisplayTransform::MaximumPool { factor: 2 }
        );
        assert_eq!(scalar.data.values, vec![1.0; 4]);
    }

    /// A message that declares more bytes than it carries used to send the decoder scanning for
    /// sections that were never there — minutes of CPU on 28 bytes (found by fuzzing).
    #[test]
    fn a_grib_message_that_lies_about_its_length_is_refused_immediately() {
        let mut raw = b"GRIB\0\0\0\x02".to_vec();
        raw.extend_from_slice(&1_000_000u64.to_be_bytes());
        raw.extend_from_slice(&[0u8; 8]);
        assert!(decode_grib2(&raw).is_err());
        // Neither is a buffer too short to hold section 0, or one that isn't GRIB at all.
        assert!(decode_grib2(b"GRIB").is_err());
        assert!(decode_grib2(&[0u8; 64]).is_err());
    }

    #[test]
    fn wrap_and_last_key() {
        assert!((wrap_lon(230.005) - -129.995).abs() < 1e-6);
        assert!((wrap_lon(-60.0) - -60.0).abs() < 1e-6);
        let xml =
            "<x><Key>a/20260717-000000.grib2.gz</Key><Key>a/20260717-000200.grib2.gz</Key></x>";
        assert_eq!(last_key(xml).unwrap(), "a/20260717-000200.grib2.gz");
    }

    #[test]
    fn max_within_km_haversine_filters() {
        // 3×3 grid over a 2°×2° box centered near 35N; ~0.67° cells (~74 km lat).
        // Values: center cell high, a far corner higher — the corner is outside 30 km.
        let mut vals = vec![0.0f32; 9];
        vals[4] = 5.0; // center cell
        vals[0] = 9.0; // NW corner (far)
        let f = MrmsField {
            values: vals,
            nx: 3,
            ny: 3,
            lon_west: -98.0,
            lon_east: -96.0,
            lat_north: 36.0,
            lat_south: 34.0,
            time: chrono::Utc::now(),
        };
        // Query the center: only the center cell is within 30 km → 5.0, not the far 9.0 corner.
        assert_eq!(f.max_within_km(-97.0, 35.0, 30.0), 5.0);
        // A wide radius reaches the 9.0 corner.
        assert_eq!(f.max_within_km(-97.0, 35.0, 500.0), 9.0);
        // A point far from the grid sees nothing.
        assert_eq!(f.max_within_km(-80.0, 40.0, 20.0), 0.0);
    }

    /// 4×4 grid of 1° cells; each cell holds its own centre longitude, so the field is exactly
    /// linear and bilinear interpolation has an analytic answer everywhere.
    fn linear_field() -> MrmsField {
        let mut values = vec![0.0f32; 16];
        for j in 0..4 {
            for i in 0..4 {
                values[j * 4 + i] = -100.0 + i as f32 + 0.5;
            }
        }
        MrmsField {
            values,
            nx: 4,
            ny: 4,
            lon_west: -100.0,
            lon_east: -96.0,
            lat_north: 40.0,
            lat_south: 36.0,
            time: chrono::Utc::now(),
        }
    }

    #[test]
    fn storm_peak_preserves_isolated_cells_without_spreading_into_probes() {
        let mut f = linear_field();
        f.values[0] = f32::NAN;
        f.values[5] = 32.;
        f.values[6] = 64.;
        assert_eq!(f.storm_peak(-99., 39., 1., 1.), Some(32.));
        assert_eq!(f.storm_peak(-98., 38., 2., 2.), Some(64.));
        assert_eq!(f.storm_peak(-99.01, 39., 0., 0.), None);
        assert_eq!(f.storm_peak(-98.99, 39., 0., 0.), Some(32.));
        assert_eq!(f.storm_peak(-100.1, 39., 1., 1.), None);
        f.values[0] = 0.;
        assert_eq!(f.storm_peak(-100., 40., 0., 0.), Some(0.));
    }

    #[test]
    fn sample_bilinear_is_exact_on_a_linear_field() {
        let f = linear_field();
        // On a cell centre, and halfway between two — both reproduce the underlying line.
        assert!((f.sample_bilinear(-98.5, 38.5).unwrap() - -98.5).abs() < 1e-4);
        assert!((f.sample_bilinear(-98.0, 38.0).unwrap() - -98.0).abs() < 1e-4);
        // Outside the box in either axis is None, not a clamped edge value.
        assert_eq!(f.sample_bilinear(-90.0, 38.0), None);
        assert_eq!(f.sample_bilinear(-98.0, 10.0), None);
    }

    #[test]
    fn sample_bilinear_renormalises_over_nan_corners() {
        let mut f = linear_field();
        // Midpoint of the four centres around (-98.0, 38.0): all corners weigh 0.25.
        f.values[5] = f32::NAN; // row 1, col 1 — one of the four; the other three carry the sample
        let v = f.sample_bilinear(-98.0, 38.0).unwrap();
        // Surviving corners are -97.5 (twice, at x=2) and -98.5 (once), weights 0.25 each.
        assert!((v - (-97.5 * 2.0 + -98.5) / 3.0).abs() < 1e-4, "got {v}");
        // Every corner gone → None, indistinguishable from off-grid, which is what callers want.
        for v in f.values.iter_mut() {
            *v = f32::NAN;
        }
        assert_eq!(f.sample_bilinear(-98.0, 38.0), None);
    }

    #[test]
    fn decimate_maxpools_to_fit() {
        // 4×4 grid, cap 2 → factor 2 → 2×2 grid, each cell = max of its 2×2 block.
        let f = MrmsField {
            values: (0..16).map(|i| i as f32).collect(),
            nx: 4,
            ny: 4,
            lon_west: -100.0,
            lon_east: -96.0,
            lat_north: 40.0,
            lat_south: 36.0,
            time: chrono::Utc::now(),
        };
        let d = f.clone().decimated(2);
        assert_eq!((d.nx, d.ny), (2, 2));
        // Top-left block {0,1,4,5} → max 5; bottom-right {10,11,14,15} → max 15.
        assert_eq!(d.values[0], 5.0);
        assert_eq!(d.values[3], 15.0);
        // Corners preserved (no reprojection).
        assert_eq!(d.lon_west, -100.0);
        // Already-small grids pass straight back with no copy: same allocation, same values.
        let ptr = f.values.as_ptr();
        let passthrough = f.decimated(8192);
        assert_eq!(passthrough.nx, 4);
        assert_eq!(passthrough.values.as_ptr(), ptr);
    }

    #[test]
    fn hail_swath_windows_map_to_published_products_and_fall_back_to_the_day() {
        assert_eq!(hail_swath(60), "CONUS/MESH_Max_60min_00.50");
        assert_eq!(hail_swath(360), "CONUS/MESH_Max_360min_00.50");
        // 720 is not published, so it lands on the 24-hour swath rather than a 404.
        assert_eq!(hail_swath(720), MESH_1440);
        assert_eq!(hail_swath(1440), MESH_1440);
    }
}
