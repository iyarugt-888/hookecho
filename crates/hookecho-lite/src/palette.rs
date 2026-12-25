//! The built-in GRLevelX `.pal` tables, trimmed to what the lite viewer needs.
//!
//! This is a deliberate copy of the parts of `hookecho::colormap` that matter here — parsing a
//! `.pal` and sampling it. Linking the app crate would drag wgpu and egui into a bundle whose
//! whole point is being small; the `.pal` files themselves stay single-source (`include_str!`
//! from the app's data directory), so the colors can never drift.

/// One color stop, values already in the product's units (`Scale`/`Offset` applied at parse).
struct Stop {
    value: f32,
    rgb: [u8; 3],
    /// Second color of a two-color `Color:` line — a hard break reached at the next stop.
    end: Option<[u8; 3]>,
    /// `SolidColor:` line — flat across the band, no interpolation.
    solid: bool,
}

pub struct Table {
    /// Range-folded color (`RF:` line), used for velocity data level 1.
    pub rf: [u8; 3],
    stops: Vec<Stop>,
    /// Stops spaced on a log scale (rain totals): a legend samples it geometrically to match.
    log: bool,
}

impl Table {
    /// Color for a physical value, or `None` below the lowest stop (the display floor).
    fn sample(&self, v: f32) -> Option<[u8; 3]> {
        if self.stops.is_empty() || v < self.stops[0].value {
            return None;
        }
        let i = self.stops.partition_point(|s| s.value <= v) - 1;
        let s = &self.stops[i];
        if s.solid {
            return Some(s.rgb);
        }
        let next = self.stops.get(i + 1);
        let (hi_val, hi_col) = match (s.end, next) {
            (Some(e), Some(n)) => (n.value, e),
            (Some(e), None) => return Some(e),
            (None, Some(n)) => (n.value, n.rgb),
            (None, None) => return Some(s.rgb),
        };
        let span = (hi_val - s.value).abs().max(f32::EPSILON);
        let t = ((v - s.value) / span).clamp(0.0, 1.0);
        Some([
            lerp(s.rgb[0], hi_col[0], t),
            lerp(s.rgb[1], hi_col[1], t),
            lerp(s.rgb[2], hi_col[2], t),
        ])
    }

    /// Bake a 256-entry RGBA LUT indexed by the product's raw data level.
    ///
    /// Level 0 is below threshold (transparent) and level 1 is range-folded (the `RF` color for
    /// velocity, transparent for reflectivity, which never folds). Levels 2.. decode through
    /// `value` (the product's own threshold decoding), so the table is baked once per frame and
    /// the render loop is a pure lookup.
    pub fn bake(&self, value: impl Fn(u8) -> Option<f32>, folded: bool) -> [u8; 1024] {
        let mut lut = [0u8; 1024];
        if folded {
            lut[4..8].copy_from_slice(&[self.rf[0], self.rf[1], self.rf[2], 179]);
        }
        for level in 2u32..=255 {
            let Some(v) = value(level as u8) else {
                continue;
            };
            let Some(c) = self.sample(v) else { continue };
            let b = (level * 4) as usize;
            lut[b..b + 4].copy_from_slice(&[c[0], c[1], c[2], 217]);
        }
        lut
    }
}

impl Table {
    /// `n` colours evenly across `lo..=hi`, for a legend bar; a value below the table's floor
    /// comes back transparent (alpha 0).
    pub fn legend(&self, lo: f32, hi: f32, n: usize) -> Vec<[u8; 4]> {
        (0..n)
            .map(|i| {
                let t = i as f32 / (n.max(2) - 1) as f32;
                let v = if self.log && lo > 0.0 {
                    lo * (hi / lo).powf(t)
                } else {
                    lo + (hi - lo) * t
                };
                self.sample(v)
                    .map_or([0, 0, 0, 0], |c| [c[0], c[1], c[2], 255])
            })
            .collect()
    }
}

/// The hydrometeor classes of the Level 3 HC product (165, N0H), in the order a legend lists
/// them: the data level is the class code itself. Short names follow the ROC's abbreviations;
/// the colours are this app's, chosen to keep rain greens, snow blues and hail reds apart.
pub const HC_CLASSES: [(u8, &str, [u8; 3]); 13] = [
    (10, "BI", [156, 156, 156]),
    (20, "GC", [118, 118, 118]),
    (30, "IC", [255, 176, 176]),
    (40, "DS", [143, 208, 255]),
    (50, "WS", [45, 108, 255]),
    (60, "RA", [108, 242, 108]),
    (70, "HR", [16, 140, 16]),
    (80, "BD", [255, 255, 0]),
    (90, "GR", [230, 153, 0]),
    (100, "HA", [255, 0, 0]),
    (110, "LH", [176, 0, 0]),
    (120, "GH", [255, 0, 255]),
    (140, "UK", [110, 76, 160]),
];

/// The HC LUT by data level: each class its colour, everything else (no echo, range folded,
/// undefined codes) transparent.
pub fn hydrometeor_lut() -> [u8; 1024] {
    let mut lut = [0u8; 1024];
    for (code, _, c) in HC_CLASSES {
        let b = code as usize * 4;
        lut[b..b + 4].copy_from_slice(&[c[0], c[1], c[2], 217]);
    }
    lut
}

fn lerp(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Parse a GRLevelX `.pal` v2 file. Only the keys the two built-in tables use are recognized;
/// anything else is skipped, same as the app's parser.
fn parse(text: &str) -> Table {
    let mut rf = [128u8, 128, 128];
    let (mut scale, mut offset) = (1.0f32, 0.0f32);
    let mut stops: Vec<Stop> = Vec::new();

    for raw in text.lines() {
        let line = raw.split(';').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut toks = line.split([' ', '\t', ',']).filter(|t| !t.is_empty());
        let Some(key) = toks.next() else { continue };
        let key = key.trim_end_matches(':').to_ascii_lowercase();
        let n: Vec<f32> = toks.filter_map(nexrad_level3::decimal::parse).collect();
        let byte = |f: f32| f.round().clamp(0.0, 255.0) as u8;
        match key.as_str() {
            "scale" => scale = n.first().copied().filter(|s| *s != 0.0).unwrap_or(1.0),
            "offset" => offset = n.first().copied().unwrap_or(0.0),
            "rf" if n.len() >= 3 => rf = [byte(n[0]), byte(n[1]), byte(n[2])],
            "color" | "solidcolor" | "color4" | "solidcolor4" => {
                let solid = key.starts_with("solid");
                let w = if key.ends_with('4') { 4 } else { 3 }; // color width (alpha ignored)
                if n.len() < 1 + w {
                    continue;
                }
                let read = |o: usize| -> Option<[u8; 3]> {
                    (n.len() >= o + w).then(|| [byte(n[o]), byte(n[o + 1]), byte(n[o + 2])])
                };
                stops.push(Stop {
                    value: n[0],
                    rgb: read(1).unwrap(),
                    end: if solid { None } else { read(1 + w) },
                    solid,
                });
            }
            _ => {}
        }
    }
    for s in &mut stops {
        s.value = (s.value - offset) / scale;
    }
    stops.sort_by(|a, b| a.value.total_cmp(&b.value));
    Table {
        rf,
        stops,
        log: false,
    }
}

/// A table from the full app's field ramps (`hookecho::render::field_ramps`): `stops` at
/// fractions 0..1 of `lo..=hi`, spaced linearly or (for `log`) geometrically. Values below `lo`
/// draw nothing, so the floor is the display threshold.
fn ramp(stops: &[(f32, [u8; 3])], lo: f32, hi: f32, log: bool) -> Table {
    let at = |t: f32| {
        if log {
            lo * (hi / lo).powf(t)
        } else {
            lo + (hi - lo) * t
        }
    };
    // A log ramp is sampled linearly between its stops, so add points between them to keep the
    // colour following the log scale rather than bunching toward the top.
    let k = if log { 8 } else { 1 };
    let mut out = Vec::new();
    for w in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (w[0], w[1]);
        for j in 0..k {
            let f = j as f32 / k as f32;
            out.push(Stop {
                value: at(t0 + (t1 - t0) * f),
                rgb: [
                    lerp(c0[0], c1[0], f),
                    lerp(c0[1], c1[1], f),
                    lerp(c0[2], c1[2], f),
                ],
                end: None,
                solid: false,
            });
        }
    }
    if let Some(&(t, c)) = stops.last() {
        out.push(Stop {
            value: at(t),
            rgb: c,
            end: None,
            solid: false,
        });
    }
    Table {
        rf: [128, 128, 128],
        stops: out,
        log,
    }
}

/// Storm tops (EET, kft): the full app's `ECHO_TOPS` ramp, 5–70 kft.
pub fn echo_tops() -> Table {
    ramp(
        &[
            (0.0, [40, 90, 200]),
            (0.4, [40, 200, 90]),
            (0.75, [240, 230, 60]),
            (1.0, [240, 240, 240]),
        ],
        5.0,
        70.0,
        false,
    )
}

/// Water aloft (DVL, kg/m²): the full app's `VIL` ramp, 0.1–80.
pub fn vil() -> Table {
    ramp(
        &[
            (0.0, [60, 200, 90]),
            (0.35, [240, 230, 60]),
            (0.6, [240, 150, 30]),
            (0.85, [230, 60, 200]),
            (1.0, [240, 240, 240]),
        ],
        0.1,
        80.0,
        false,
    )
}

/// The full app's `QPE_STOPS` colours.
const QPE_STOPS: [(f32, [u8; 3]); 5] = [
    (0.0, [40, 180, 90]),
    (0.3, [230, 220, 60]),
    (0.55, [230, 110, 40]),
    (0.8, [220, 40, 60]),
    (1.0, [230, 220, 240]),
];

/// Rain over the last hour (DAA, inches): the QPE colours on a log scale, 0.01–4 in.
pub fn rain_hour() -> Table {
    ramp(&QPE_STOPS, 0.01, 4.0, true)
}

/// Storm-total rain (DTA, inches): the QPE colours on a log scale, 0.01–10 in.
pub fn rain_total() -> Table {
    ramp(&QPE_STOPS, 0.01, 10.0, true)
}

pub fn reflectivity() -> Table {
    parse(include_str!("../../hookecho/data/colortables/REF.pal"))
}

pub fn velocity() -> Table {
    parse(include_str!("../../hookecho/data/colortables/VEL.pal"))
}

/// Correlation coefficient, 0..1 (the `.pal` is in percent with `Scale: 100`).
pub fn correlation() -> Table {
    parse(include_str!("../../hookecho/data/colortables/RHO.pal"))
}
