//! Web-mercator projection and a slippy-map camera.
//!
//! World coordinates are normalized mercator in `[0,1]`: `(0,0)` at 180°W / ~85.05°N,
//! `(1,1)` at 180°E / ~85.05°S. This matches the XYZ tile scheme so tile `(z,x,y)`
//! covers the world rect `[x/2^z, (x+1)/2^z] × [y/2^z, (y+1)/2^z]`.

use glam::{Mat4, Vec3, Vec4};
use std::f64::consts::PI;

/// How far past the map's centre, in multiples of the camera's distance to it, a point may be in a
/// pitched view before overlays stop drawing it (`f32` bits; 0 means never). Process-wide because the
/// camera is a plain value passed everywhere and the setting is the user's, not the pane's; the app
/// sets it once a frame from settings.
static FAR_CULL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Hide overlay items (markers, labels, reports) beyond `factor` times the camera's distance to the
/// map centre in a pitched view, or `None` to draw them all. Near the horizon the ground is
/// compressed into a sliver, so every far marker piles onto it and reads as clutter floating in the
/// sky. The map itself, radar and tiles are untouched: they are drawn by the GPU, not through
/// [`Camera::world_to_screen`].
pub fn set_far_cull(factor: Option<f32>) {
    let bits = factor
        .filter(|f| f.is_finite() && *f > 0.0)
        .unwrap_or(0.0)
        .to_bits();
    FAR_CULL.store(bits, std::sync::atomic::Ordering::Relaxed);
}

fn far_cull() -> f32 {
    f32::from_bits(FAR_CULL.load(std::sync::atomic::Ordering::Relaxed))
}

/// Globe projection (the user's setting, process-wide like [`FAR_CULL`]): zoomed out, the map
/// is drawn on a sphere instead of the flat mercator plane.
static GLOBE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn the globe projection on or off.
pub fn set_globe(on: bool) {
    GLOBE.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
thread_local! {
    /// A test's own globe switch: tests run in parallel, and the process-wide one would leak.
    static GLOBE_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// This thread's globe switch for a test (`None` falls back to the process-wide one).
#[cfg(test)]
pub(crate) fn set_globe_for_test(on: Option<bool>) {
    GLOBE_TEST.with(|g| g.set(on));
}

fn globe_on() -> bool {
    #[cfg(test)]
    if let Some(on) = GLOBE_TEST.with(|g| g.get()) {
        return on;
    }
    GLOBE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Fully a globe at or below this zoom...
pub const GLOBE_FULL_ZOOM: f64 = 4.0;
/// ...and fully flat at or above this one, blending between: near the centre the two agree
/// (same scale, same place), so the sphere unrolls into the flat map as you zoom in.
pub const GLOBE_FLAT_ZOOM: f64 = 5.5;

/// How far a camera at `zoom` is toward the globe, 0 (flat) to 1, when the globe is on.
pub fn globe_blend_at(zoom: f64) -> f32 {
    let t = ((GLOBE_FLAT_ZOOM - zoom) / (GLOBE_FLAT_ZOOM - GLOBE_FULL_ZOOM)).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// Latitude (radians) of a mercator world y.
fn world_lat(y: f64) -> f64 {
    (PI * (1.0 - 2.0 * y)).sinh().atan()
}

/// Whether a point at view depth `depth` is too far to draw, for a camera `distance` from the map
/// centre and a cull `factor` (0 = off).
fn is_too_far(depth: f32, distance: f32, factor: f32) -> bool {
    factor > 0.0 && depth > distance * factor
}

/// Max latitude representable in web mercator (where y would go to infinity).
pub const MAX_LAT: f64 = 85.05112878;

/// Equatorial circumference of the spherical Earth used by Web Mercator.
pub const EARTH_CIRCUMFERENCE_M: f64 = 2.0 * PI * 6_371_000.0;

/// Steepest camera pitch the map-pitch view allows. `view_projection`'s "up" vector is the
/// bearing's own ground direction rather than world-up (needed so a flat, pitch-zero camera —
/// looking straight down — has a well-defined up at all), which only stays distinct from the
/// view direction below 90°; 75° leaves a comfortable margin while still reading as a real
/// oblique, near-horizon view rather than the old capped-at-60° tilt.
pub const MAX_PITCH_DEG: f32 = 75.0;

/// Longitude/latitude (degrees) -> normalized mercator world coord.
pub fn lonlat_to_world(lon: f64, lat: f64) -> (f64, f64) {
    let x = (lon + 180.0) / 360.0;
    let lat = lat.clamp(-MAX_LAT, MAX_LAT);
    let sin = (lat * PI / 180.0).sin();
    let y = 0.5 - (((1.0 + sin) / (1.0 - sin)).ln()) / (4.0 * PI);
    (x, y)
}

/// Normalized mercator world coord -> longitude/latitude (degrees).
/// CPU mirror of the radar shader's inverse projection; used in tests and map picking.
#[allow(dead_code)]
pub fn world_to_lonlat(x: f64, y: f64) -> (f64, f64) {
    let lon = x * 360.0 - 180.0;
    let n = PI * (1.0 - 2.0 * y);
    let lat = n.sinh().atan() * 180.0 / PI;
    (lon, lat)
}

/// Slippy-map camera: a world-space center and a fractional zoom.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    /// World-space center in `[0,1]²`.
    pub center: (f64, f64),
    /// Fractional zoom; `2^zoom` tiles span the world per axis.
    pub zoom: f64,
    /// Degrees away from the overhead view. Zero preserves the classic 2D map exactly.
    pub pitch: f32,
    /// Clockwise map bearing in degrees. Zero is north-up.
    pub bearing: f32,
}

impl Camera {
    /// What a view of `size` shows, as `(west, south, east, north)` degrees of its corners.
    pub(crate) fn bounds(&self, size: (f32, f32)) -> (f64, f64, f64, f64) {
        let corner = |at| {
            let w = self.screen_to_world(at, size);
            world_to_lonlat(w.0, w.1)
        };
        let (a, b) = (corner((0.0, 0.0)), corner(size));
        (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }

    pub fn at_lonlat(lon: f64, lat: f64, zoom: f64) -> Self {
        Self {
            center: lonlat_to_world(lon, lat),
            zoom,
            pitch: 0.0,
            bearing: 0.0,
        }
    }

    /// Whether this camera needs the geographic perspective transform.
    pub fn is_3d(&self) -> bool {
        self.pitch.abs() > 0.01 || self.bearing.abs() > 0.01 || self.globe_blend() > 0.0
    }

    /// 0 for the flat map, 1 for the full globe, between while zooming across the change.
    pub fn globe_blend(&self) -> f32 {
        if globe_on() {
            globe_blend_at(self.zoom)
        } else {
            0.0
        }
    }

    /// The shaders' globe uniform: `[blend, eye.x, eye.y, eye.z]`, the eye in the local pixel
    /// frame [`Self::view_projection`] uses.
    pub fn globe_uniform(&self, viewport_px: (f32, f32)) -> [f32; 4] {
        let eye = self.eye_position(viewport_px);
        [self.globe_blend(), eye.x, eye.y, eye.z]
    }

    /// The globe's radius in local pixels: the sphere's scale at the centre matches the flat
    /// map's there (mercator stretches by `1/cos(lat)`, so a high-latitude view gets a bigger
    /// globe, as it must for the two to line up).
    fn globe_radius(&self) -> f64 {
        let lat0 = world_lat(self.center.1);
        1.0 / (2.0 * PI * self.world_per_pixel() * lat0.cos().max(0.01))
    }

    /// Where a ground point is in the local pixel frame (+X east, +Y north, +Z up), with the
    /// globe blended in, and whether it faces the camera (always, on the flat map). The CPU
    /// mirror of `map_clip` in `shaders/globe.wgsl`.
    pub fn ground_local(&self, world: (f64, f64), viewport_px: (f32, f32)) -> (Vec3, bool) {
        let wpp = self.world_per_pixel();
        let dxw = wrapped_delta(world.0, self.center.0);
        let flat = Vec3::new(
            (dxw / wpp) as f32,
            ((self.center.1 - world.1) / wpp) as f32,
            0.0,
        );
        let t = self.globe_blend();
        if t <= 0.0 {
            return (flat, true);
        }
        let (lat0, lat) = (world_lat(self.center.1), world_lat(world.1));
        let dl = dxw * 2.0 * PI;
        let n = glam::DVec3::new(
            lat.cos() * dl.sin(),
            lat.sin() * lat0.cos() - lat.cos() * lat0.sin() * dl.cos(),
            lat.sin() * lat0.sin() + lat.cos() * lat0.cos() * dl.cos(),
        );
        let r = self.globe_radius();
        let on_sphere = n * r - glam::DVec3::new(0.0, 0.0, r);
        let eye = self.eye_position(viewport_px).as_dvec3();
        let facing = n.dot(eye - on_sphere) > 0.0;
        (flat.lerp(on_sphere.as_vec3(), t), facing)
    }

    /// The world point under a screen pixel on the globe (or the blend toward it), found by
    /// Newton's method on the projection from where the ray meets the sphere. `None` off the
    /// edge of the globe.
    fn globe_pick(&self, px: (f32, f32), viewport_px: (f32, f32)) -> Option<(f64, f64)> {
        let (near, ray) = self.screen_ray(px, viewport_px)?;
        // A first guess from the pure sphere: centre (0, 0, -r) in the local frame.
        let r = self.globe_radius();
        let (o, d) = (near.as_dvec3(), ray.as_dvec3().normalize());
        let oc = o + glam::DVec3::new(0.0, 0.0, r);
        let b = oc.dot(d);
        let disc = b * b - (oc.length_squared() - r * r);
        let mut w = if disc >= 0.0 {
            let hit = oc + d * (-b - disc.sqrt());
            let n = hit / r;
            let lat0 = world_lat(self.center.1);
            let lat = (n.y * lat0.cos() + n.z * lat0.sin())
                .clamp(-1.0, 1.0)
                .asin();
            let dl = n.x.atan2(n.z * lat0.cos() - n.y * lat0.sin());
            let (_, y) = lonlat_to_world(0.0, lat.to_degrees());
            (self.center.0 + dl / (2.0 * PI), y)
        } else if self.globe_blend() >= 1.0 {
            return None;
        } else {
            self.center
        };
        let vp = self.view_projection(viewport_px);
        let screen = |w: (f64, f64)| -> Option<(f64, f64)> {
            let (p, facing) = self.ground_local(w, viewport_px);
            let c = vp * p.extend(1.0);
            if c.w <= f32::EPSILON || !facing {
                return None;
            }
            Some((
                ((c.x / c.w + 1.0) * viewport_px.0 * 0.5) as f64,
                ((1.0 - c.y / c.w) * viewport_px.1 * 0.5) as f64,
            ))
        };
        let h = self.world_per_pixel() * 0.5;
        for _ in 0..24 {
            let s = screen(w)?;
            let (ex, ey) = (px.0 as f64 - s.0, px.1 as f64 - s.1);
            if ex * ex + ey * ey < 0.01 {
                return Some((w.0, w.1.clamp(0.0, 1.0)));
            }
            let sx = screen((w.0 + h, w.1))?;
            let sy = screen((w.0, w.1 + h))?;
            let (a, c) = ((sx.0 - s.0) / h, (sx.1 - s.1) / h);
            let (b, d) = ((sy.0 - s.0) / h, (sy.1 - s.1) / h);
            let det = a * d - b * c;
            if det.abs() < 1e-12 {
                return None;
            }
            let dx = (d * ex - b * ey) / det;
            let dy = (a * ey - c * ex) / det;
            w = (w.0 + dx, (w.1 + dy).clamp(0.0, 1.0));
        }
        None
    }

    /// One physical metre expressed in normalized Web-Mercator world units at `lat_deg`.
    pub fn world_units_per_metre(lat_deg: f64) -> f64 {
        1.0 / (EARTH_CIRCUMFERENCE_M * lat_deg.to_radians().cos().abs().max(0.01))
    }

    /// Perspective view-projection for local coordinates expressed in screen pixels at ground
    /// level: +X east, +Y north, +Z up. At pitch/bearing zero the ground plane matches the old
    /// slippy-map projection pixel-for-pixel.
    pub fn view_projection(&self, viewport_px: (f32, f32)) -> Mat4 {
        let (width, height) = (viewport_px.0.max(1.0), viewport_px.1.max(1.0));
        let fov = 45f32.to_radians();
        let distance = height * 0.5 / (fov * 0.5).tan();
        let bearing = self.bearing.to_radians();
        let forward_ground = Vec3::new(bearing.sin(), bearing.cos(), 0.0);
        let eye = self.eye_position(viewport_px);
        let view = Mat4::look_at_rh(eye, Vec3::ZERO, forward_ground);
        let proj = Mat4::perspective_rh(fov, width / height, 1.0, distance * 40.0);
        proj * view
    }

    /// Camera position in the local pixel/metre-preserving coordinate system used by 3D radar.
    pub fn eye_position(&self, viewport_px: (f32, f32)) -> Vec3 {
        let height = viewport_px.1.max(1.0);
        let fov = 45f32.to_radians();
        let distance = height * 0.5 / (fov * 0.5).tan();
        let pitch = self.pitch.clamp(0.0, MAX_PITCH_DEG).to_radians();
        let bearing = self.bearing.to_radians();
        let forward_ground = Vec3::new(bearing.sin(), bearing.cos(), 0.0);
        -forward_ground * (distance * pitch.sin()) + Vec3::Z * (distance * pitch.cos())
    }

    pub fn view_projection_uniform(&self, viewport_px: (f32, f32)) -> [[f32; 4]; 4] {
        self.view_projection(viewport_px).to_cols_array_2d()
    }

    /// World units covered by one screen pixel.
    pub fn world_per_pixel(&self) -> f64 {
        1.0 / (256.0 * 2f64.powf(self.zoom))
    }

    /// Pan by a screen-pixel delta (drag). Positive dx/dy move content right/down.
    pub fn pan_pixels(&mut self, dx: f32, dy: f32, viewport_px: (f32, f32)) {
        if self.is_3d() {
            let screen_center = (viewport_px.0 * 0.5, viewport_px.1 * 0.5);
            if let (Some(a), Some(b)) = (
                self.screen_to_ground(screen_center, viewport_px),
                self.screen_to_ground((screen_center.0 - dx, screen_center.1 - dy), viewport_px),
            ) {
                self.center.0 += b.0 - a.0;
                self.center.1 += b.1 - a.1;
            }
        } else {
            let wpp = self.world_per_pixel();
            self.center.0 -= dx as f64 * wpp;
            self.center.1 -= dy as f64 * wpp;
        }
        self.settle(viewport_px);
    }

    /// Put the camera back somewhere legal after a pan or a zoom.
    ///
    /// The two axes are not symmetric, because the world is not. Longitude wraps: pan east past
    /// the antimeridian and you arrive from the west, so `center.0` is taken modulo one world.
    /// Latitude does not — mercator stops at about 85 degrees and there is nothing beyond it — so
    /// `center.1` is clamped, and clamped by *half a viewport* rather than to the world's edge.
    /// Clamping the center to `0..=1` let the top or bottom half of the screen fill with nothing
    /// at low zoom, which is where "the map slid off the screen" came from.
    ///
    /// Zoomed far enough out that the whole world is shorter than the viewport, there is no
    /// legal range left and the world is simply centered.
    fn settle(&mut self, viewport_px: (f32, f32)) {
        self.center.0 = self.center.0.rem_euclid(1.0);
        if self.globe_blend() > 0.0 {
            // A globe has no edge to keep on screen: turn it to any latitude short of the pole.
            let (_, north) = lonlat_to_world(0.0, 80.0);
            self.center.1 = self.center.1.clamp(north, 1.0 - north);
            return;
        }
        let half = viewport_px.1 as f64 / 2.0 * self.world_per_pixel();
        self.center.1 = if half >= 0.5 {
            0.5
        } else {
            self.center.1.clamp(half, 1.0 - half)
        };
    }

    /// Zoom toward a screen point (cursor) so that world point stays under the cursor.
    pub fn zoom_at(&mut self, delta: f64, cursor_px: (f32, f32), viewport_px: (f32, f32)) {
        let before = self.screen_to_world(cursor_px, viewport_px);
        // 20 rather than the tile providers' 18: `tile_cover` clamps the tile z on its own, so the
        // last two levels overzoom the resident tiles instead of turning a spread-pinch into a
        // silent no-op — which is what it felt like at the old ceiling.
        self.zoom = (self.zoom + delta).clamp(2.0, 20.0);
        let after = self.screen_to_world(cursor_px, viewport_px);
        self.center.0 += before.0 - after.0;
        self.center.1 += before.1 - after.1;
        // The same settling a pan gets. Zooming used to clamp latitude and leave longitude alone,
        // so a zoom near the antimeridian walked `center.0` outside `0..1` and left it there until
        // the next drag happened to wrap it.
        self.settle(viewport_px);
    }

    /// Screen pixel (origin top-left) -> world coord.
    pub fn screen_to_world(&self, px: (f32, f32), viewport_px: (f32, f32)) -> (f64, f64) {
        if self.is_3d() {
            return self
                .screen_to_ground(px, viewport_px)
                .unwrap_or(self.center);
        }
        let wpp = self.world_per_pixel();
        let wx = self.center.0 + (px.0 as f64 - viewport_px.0 as f64 / 2.0) * wpp;
        let wy = self.center.1 + (px.1 as f64 - viewport_px.1 as f64 / 2.0) * wpp;
        (wx, wy)
    }

    /// World coord -> screen pixel (origin top-left); inverse of [`Self::screen_to_world`].
    pub fn world_to_screen(&self, world: (f64, f64), viewport_px: (f32, f32)) -> (f32, f32) {
        if self.is_3d() {
            let (local, facing) = self.ground_local(world, viewport_px);
            if !facing {
                return (-1.0e6, -1.0e6); // round the back of the globe
            }
            let p = self.view_projection(viewport_px) * local.extend(1.0);
            // `w <= 0` means the point is on or behind the camera plane — genuinely off screen.
            // Push it far outside the viewport so `rect.contains` culls it; dividing by a
            // non-positive `w` (the old `w.abs()` test) mirrored those points back onto the map,
            // and falling through to the orthographic branch below placed every overlay marker
            // (storm cells, warnings, place labels) at a 2D position the pitched map no longer
            // uses — which read as the whole overlay layer vanishing the moment the camera tilted.
            if p.w <= f32::EPSILON {
                return (-1.0e6, -1.0e6);
            }
            let factor = far_cull();
            if factor > 0.0 {
                let distance = viewport_px.1.max(1.0) * 0.5 / (45f32.to_radians() * 0.5).tan();
                if is_too_far(p.w, distance, factor) {
                    return (-1.0e6, -1.0e6);
                }
            }
            let ndc = p.truncate() / p.w;
            return (
                (ndc.x + 1.0) * viewport_px.0 * 0.5,
                (1.0 - ndc.y) * viewport_px.1 * 0.5,
            );
        }
        let ppw = 256.0 * 2f64.powf(self.zoom); // pixels per world unit
        let px = (world.0 - self.center.0) * ppw + viewport_px.0 as f64 / 2.0;
        let py = (world.1 - self.center.1) * ppw + viewport_px.1 as f64 / 2.0;
        (px as f32, py as f32)
    }

    /// The `(center, scale)` uniform mapping a world point to clip space:
    /// `clip = (world - center) * scale`, with `scale.y` negated for screen-down Y.
    pub fn world_to_clip_uniform(&self, viewport_px: (f32, f32)) -> ([f32; 2], [f32; 2]) {
        let ppw = 256.0 * 2f64.powf(self.zoom); // pixels per world unit
        let sx = ppw * 2.0 / viewport_px.0 as f64;
        let sy = ppw * 2.0 / viewport_px.1 as f64;
        (
            [self.center.0 as f32, self.center.1 as f32],
            [sx as f32, -sy as f32],
        )
    }

    /// The click ray in the local pixel/metre-preserving coordinate system 3D radar geometry
    /// uses — the same one [`Self::view_projection`]'s own doc comment describes, and the one
    /// `radar_observed.wgsl`'s `beam_world` places gates in. A point on the ray (`near`, at the
    /// near clip plane) plus its direction (`far - near`); `None` when the screen point is
    /// degenerate (behind the camera, or the matrix isn't invertible there).
    ///
    /// Split out of [`Self::screen_to_ground`] so a caller that needs more than "where does this
    /// ray cross the ground" — [`crate::render3d::pick_observed_tilt`] crosses it against each
    /// tilt's own beam-height surface instead — doesn't have to re-derive the unprojection.
    pub fn screen_ray(&self, px: (f32, f32), viewport_px: (f32, f32)) -> Option<(Vec3, Vec3)> {
        let x = px.0 / viewport_px.0.max(1.0) * 2.0 - 1.0;
        let y = 1.0 - px.1 / viewport_px.1.max(1.0) * 2.0;
        let inv = self.view_projection(viewport_px).inverse();
        let near4 = inv * Vec4::new(x, y, -1.0, 1.0);
        let far4 = inv * Vec4::new(x, y, 1.0, 1.0);
        if near4.w.abs() <= f32::EPSILON || far4.w.abs() <= f32::EPSILON {
            return None;
        }
        let near = near4.truncate() / near4.w;
        let far = far4.truncate() / far4.w;
        Some((near, far - near))
    }

    /// Where a screen pixel's ray crosses the ground plane, as a world-unit delta *relative to
    /// `self.center`* — unwrapped (not reduced into `[0, 1)`), the same continuous coordinate
    /// frame [`tiles::tile_cover`] already works in for its own flat-camera bounding box (so a
    /// caller combining the two doesn't need to reconcile a wrapped and an unwrapped frame).
    /// `None` when the ray doesn't hit the ground ahead of the camera (looking above the
    /// horizon — only reachable at a steep pitch).
    pub fn ground_delta(&self, px: (f32, f32), viewport_px: (f32, f32)) -> Option<(f64, f64)> {
        if self.globe_blend() > 0.0 {
            let w = self.globe_pick(px, viewport_px)?;
            return Some((wrapped_delta(w.0, self.center.0), w.1 - self.center.1));
        }
        let (near, ray) = self.screen_ray(px, viewport_px)?;
        if ray.z.abs() <= 1e-6 {
            return None;
        }
        let t = -near.z / ray.z;
        if t < 0.0 {
            return None;
        }
        let ground = near + ray * t;
        let wpp = self.world_per_pixel();
        Some((ground.x as f64 * wpp, -(ground.y as f64) * wpp))
    }

    fn screen_to_ground(&self, px: (f32, f32), viewport_px: (f32, f32)) -> Option<(f64, f64)> {
        let (dx, dy) = self.ground_delta(px, viewport_px)?;
        Some(((self.center.0 + dx).rem_euclid(1.0), self.center.1 + dy))
    }
}

fn wrapped_delta(x: f64, center: f64) -> f64 {
    (x - center + 0.5).rem_euclid(1.0) - 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_items_are_hidden_only_past_the_factor_and_never_when_off() {
        let distance = 1000.0;
        assert!(
            !is_too_far(1000.0, distance, 2.5),
            "the map centre is never far"
        );
        assert!(
            !is_too_far(2500.0, distance, 2.5),
            "exactly at the limit still draws"
        );
        assert!(is_too_far(2501.0, distance, 2.5));
        assert!(
            !is_too_far(1.0e9, distance, 0.0),
            "a factor of zero turns it off"
        );
        // A tighter setting hides what a looser one keeps.
        assert!(is_too_far(2000.0, distance, 1.5));
        assert!(!is_too_far(2000.0, distance, 2.5));
    }

    #[test]
    fn the_map_cannot_be_pushed_off_the_top_of_the_screen() {
        // Zoom 3, 800 px tall: half a viewport is 400 px, and one world is 256 * 2^3 = 2048 px,
        // so the legal band for the center is 0.195..=0.805.
        let vp = (800.0, 800.0);
        let mut c = Camera {
            center: (0.5, 0.5),
            zoom: 3.0,
            pitch: 0.0,
            bearing: 0.0,
        };
        c.pan_pixels(0.0, 100_000.0, vp);
        let half = 400.0 / (256.0 * 8.0);
        assert!(
            (c.center.1 - half).abs() < 1e-9,
            "dragged to the top edge and stopped there, got {}",
            c.center.1
        );
        c.pan_pixels(0.0, -100_000.0, vp);
        assert!((c.center.1 - (1.0 - half)).abs() < 1e-9);
    }

    #[test]
    fn zoomed_out_past_the_whole_world_the_world_is_centered() {
        // At zoom 2 a world is 1024 px and the viewport is 2000: there is no legal band left, so
        // there is nothing to choose but the middle.
        let mut c = Camera {
            center: (0.5, 0.1),
            zoom: 2.0,
            pitch: 0.0,
            bearing: 0.0,
        };
        c.pan_pixels(0.0, 300.0, (2000.0, 2000.0));
        assert_eq!(c.center.1, 0.5);
    }

    #[test]
    fn zooming_near_the_antimeridian_wraps_like_panning_does() {
        // Longitude is a cylinder and both gestures have to agree about that. Zooming only ever
        // clamped latitude, so a zoom out here left `center.0` above 1.0 until the next drag.
        let vp = (800.0, 800.0);
        let mut c = Camera {
            center: (0.999, 0.5),
            zoom: 8.0,
            pitch: 0.0,
            bearing: 0.0,
        };
        c.zoom_at(-1.0, (799.0, 400.0), vp);
        assert!(
            (0.0..1.0).contains(&c.center.0),
            "center.0 left the world: {}",
            c.center.0
        );
    }

    #[test]
    fn lonlat_world_roundtrip() {
        for &(lon, lat) in &[(-97.28, 35.33), (0.0, 0.0), (139.7, 35.68), (-122.4, 47.6)] {
            let (x, y) = lonlat_to_world(lon, lat);
            let (lon2, lat2) = world_to_lonlat(x, y);
            assert!((lon - lon2).abs() < 1e-9, "lon {lon} -> {lon2}");
            assert!((lat - lat2).abs() < 1e-6, "lat {lat} -> {lat2}");
        }
    }

    #[test]
    fn world_origin_and_center() {
        let (x, y) = lonlat_to_world(-180.0, MAX_LAT);
        assert!(
            x.abs() < 1e-9 && y.abs() < 1e-6,
            "top-left is (0,0), got ({x},{y})"
        );
        let (x, y) = lonlat_to_world(0.0, 0.0);
        assert!(
            (x - 0.5).abs() < 1e-9 && (y - 0.5).abs() < 1e-9,
            "equator/prime meridian is center"
        );
    }

    #[test]
    fn zoom_at_keeps_cursor_fixed() {
        let mut cam = Camera::at_lonlat(-97.28, 35.33, 7.0);
        let vp = (800.0, 600.0);
        let cursor = (600.0, 200.0);
        let world_before = cam.screen_to_world(cursor, vp);
        cam.zoom_at(1.0, cursor, vp);
        let world_after = cam.screen_to_world(cursor, vp);
        assert!((world_before.0 - world_after.0).abs() < 1e-9);
        assert!((world_before.1 - world_after.1).abs() < 1e-9);
    }

    #[test]
    fn pitched_camera_roundtrips_ground_points() {
        let mut cam = Camera::at_lonlat(-97.28, 35.33, 8.0);
        cam.pitch = 55.0;
        cam.bearing = 32.0;
        let vp = (1000.0, 700.0);
        for px in [(500.0, 350.0), (300.0, 450.0), (700.0, 480.0)] {
            let world = cam.screen_to_world(px, vp);
            let got = cam.world_to_screen(world, vp);
            assert!((got.0 - px.0).abs() < 0.05, "x: {px:?} -> {got:?}");
            assert!((got.1 - px.1).abs() < 0.05, "y: {px:?} -> {got:?}");
        }
    }

    fn with_globe<R>(on: bool, f: impl FnOnce() -> R) -> R {
        GLOBE_TEST.with(|g| g.set(Some(on)));
        let r = f();
        GLOBE_TEST.with(|g| g.set(None));
        r
    }

    #[test]
    fn the_globe_roundtrips_points_and_hides_its_far_side() {
        with_globe(true, || {
            let cam = Camera::at_lonlat(-95.0, 38.0, 3.0);
            assert_eq!(cam.globe_blend(), 1.0);
            let vp = (1200.0, 800.0);
            let c = cam.world_to_screen(cam.center, vp);
            assert!(
                (c.0 - 600.0).abs() < 0.5 && (c.1 - 400.0).abs() < 0.5,
                "{c:?}"
            );
            for (lon, lat) in [(-120.0, 45.0), (-75.0, 20.0), (-60.0, 60.0), (-140.0, 10.0)] {
                let w = lonlat_to_world(lon, lat);
                let s = cam.world_to_screen(w, vp);
                assert!(s.0 > 0.0 && s.0 < 1200.0, "{lon},{lat} on screen: {s:?}");
                let back = cam.screen_to_world(s, vp);
                let (lon2, lat2) = world_to_lonlat(back.0, back.1);
                assert!(
                    (lon2 - lon).abs() < 0.05 && (lat2 - lat).abs() < 0.05,
                    "{lon},{lat} -> {s:?} -> {lon2},{lat2}"
                );
            }
            // The far side of the planet is round the back.
            let s = cam.world_to_screen(lonlat_to_world(85.0, -38.0), vp);
            assert_eq!(s, (-1.0e6, -1.0e6));
            // And a pixel in the space beside the globe is nowhere.
            assert!(cam.ground_delta((2.0, 2.0), vp).is_none());
        });
    }

    #[test]
    fn the_globe_matches_the_flat_map_near_the_centre_and_goes_flat_zoomed_in() {
        let vp = (1200.0, 800.0);
        let cam = Camera::at_lonlat(-97.0, 35.0, 4.0);
        let near = lonlat_to_world(-96.5, 35.3);
        let flat = with_globe(false, || cam.world_to_screen(near, vp));
        let globe = with_globe(true, || cam.world_to_screen(near, vp));
        assert!(
            (flat.0 - globe.0).abs() < 1.0 && (flat.1 - globe.1).abs() < 1.0,
            "flat {flat:?} globe {globe:?}"
        );
        with_globe(true, || {
            assert_eq!(Camera::at_lonlat(-97.0, 35.0, 6.0).globe_blend(), 0.0);
            assert!(!Camera::at_lonlat(-97.0, 35.0, 6.0).is_3d());
            let mid = Camera::at_lonlat(-97.0, 35.0, 4.75).globe_blend();
            assert!(mid > 0.0 && mid < 1.0);
        });
    }

    #[test]
    fn the_globe_turns_to_high_latitudes() {
        with_globe(true, || {
            let mut cam = Camera::at_lonlat(0.0, 0.0, 3.0);
            // A drag arrives as many small moves.
            for _ in 0..100 {
                cam.pan_pixels(0.0, 20.0, (1200.0, 800.0));
            }
            let (_, lat) = world_to_lonlat(cam.center.0, cam.center.1);
            assert!(lat > 30.0, "dragged north to {lat}");
        });
    }

    #[test]
    fn physical_altitude_scale_is_latitude_aware() {
        let equator = Camera::world_units_per_metre(0.0);
        let at_sixty = Camera::world_units_per_metre(60.0);
        assert!((at_sixty / equator - 2.0).abs() < 1e-9);
    }
}
