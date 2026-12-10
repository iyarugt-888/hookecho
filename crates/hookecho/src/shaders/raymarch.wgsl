// Raymarch of a 3D radar volume: maximum-intensity projection, or translucent compositing.
//
// A fullscreen triangle casts one ray per pixel from an orbit camera, intersects the volume's
// axis-aligned box, and marches it. MIP keeps the max index along the ray and colors that via the
// LUT. Translucent mode (ROADMAP_PARITY M3.5) composites every kept sample front to back instead,
// each sample's opacity read as "opacity per kilometre of path" and corrected for the step's real
// length, so changing the step count (Quality) does not change how opaque the storm looks. Empty
// rays are transparent so the egui window background shows through.
//
// Phase H4: an optional vertical plane at any angle (not just the box's own axes) further clips
// what the march can see, per-sample rather than by tightening the box intersection above — one
// extra comparison per step, and it composes with the axis slab for free.

struct Uniforms {
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    box_min: vec4<f32>,
    box_max: vec4<f32>,
    dims: vec4<f32>, // nx, ny, nz, step_count
    // x: minimum reflectivity index to draw; y: layer opacity.
    ctl: vec4<f32>,
    // Slab bounds as fractions of the full box, so slicing narrows what is marched without
    // changing how a world position maps to a voxel.
    clip_min: vec4<f32>,
    clip_max: vec4<f32>,
    // An additional vertical clip at any angle rather than only the box's own axes: xy is a
    // world-space unit normal, z the signed distance from the origin along it, w whether this is
    // active at all (1.0) or ignored (0.0). With no slab (below), a sample is kept only on the
    // side the normal points toward — see `fs_main`.
    plane: vec4<f32>,
    // x: half-width (world units) of an optional slab straddling `plane`. 0.0 means no slab —
    // `plane` cuts the volume in half as before. > 0.0 keeps only a band of that half-width
    // centered on the plane instead of clipping one whole side away. y: depth cue, how much the
    // far side of the marched path is darkened (0 = off) — colour only, never what is kept.
    plane_slab: vec4<f32>,
    // CC-anomaly opacity ramp: x the index that draws faintest, y the index that draws solid,
    // z that faintest multiplier, w whether this is active at all. x and y are already in this
    // volume's own index space — for the inverted debris volume x > y — so one signed ratio
    // works without the shader knowing which volume it has.
    cc: vec4<f32>,
    // Phase H4's horizontal CAPPI-altitude reference plane: x the world-space z of the plane, y
    // the half-width (world units) of the thin band straddling it, w whether this is active at
    // all (1.0) or ignored (0.0). z spare. Drawn as a faint translucent band composited behind
    // whatever the volume itself draws, so it reads as "where this height sits" rather than
    // hiding the storm.
    cappi_marker: vec4<f32>,
    // Opacity transfer function: four control points, their volume indices ascending (tf_x) and
    // opacities 0..1 (tf_a), piecewise linear between and flat past the ends. tf_a.x < 0 is off.
    tf_x: vec4<f32>,
    tf_a: vec4<f32>,
    // Stops five to eight (unused ones repeat the last), and x = how many stops there are.
    tf_x2: vec4<f32>,
    tf_a2: vec4<f32>,
    tf_n: vec4<f32>,
    // Rendering mode: x 0 = MIP, 1 = translucent compositing; y and z the kilometres one world
    // unit spans horizontally and vertically (vertical exaggeration makes them differ), so a
    // step's path length is measured in real km; w 1 = gradient lighting (translucent only).
    render: vec4<f32>,
};

// The transfer function's opacity at volume index `i`: piecewise linear through up to eight
// stops, flat past the ends. Mirrored on the CPU by `render3d::TfStops::alpha`.
fn tf_alpha(i: f32) -> f32 {
    var xs = array<f32, 8>(u.tf_x.x, u.tf_x.y, u.tf_x.z, u.tf_x.w, u.tf_x2.x, u.tf_x2.y, u.tf_x2.z, u.tf_x2.w);
    var as_ = array<f32, 8>(u.tf_a.x, u.tf_a.y, u.tf_a.z, u.tf_a.w, u.tf_a2.x, u.tf_a2.y, u.tf_a2.z, u.tf_a2.w);
    // A curve written before the count existed has four stops.
    let n = clamp(select(4, i32(u.tf_n.x), u.tf_n.x >= 2.0), 2, 8);
    if (i <= xs[0]) {
        return as_[0];
    }
    for (var k = 1; k < n; k = k + 1) {
        if (i <= xs[k]) {
            return mix(as_[k - 1], as_[k], (i - xs[k - 1]) / max(xs[k] - xs[k - 1], 0.001));
        }
    }
    return as_[n - 1];
}

// A kept voxel's opacity: the CC-anomaly ramp, the fixed ramp from the floor, or a drawn
// transfer function, all times the layer opacity `ctl.y`. Shared by MIP (one value per ray) and
// translucent compositing (where it is the opacity of one kilometre of that value).
fn voxel_alpha(idx: u32, floor_idx: u32, ceil_idx: u32) -> f32 {
    var alpha: f32;
    if (u.cc.w > 0.5) {
        // CC anomaly: opacity is a function of how far this voxel's correlation coefficient
        // sits below ordinary meteorological scatter, so the background storm fades out and
        // the low-CC pocket inside it is what stays solid. This *replaces* the generic ramp
        // below rather than scaling it — the two are competing opacity models, and
        // multiplying them drove background CC to invisible instead of to the faint trace
        // that keeps a debris ball legibly embedded in the storm around it.
        let t = clamp((f32(idx) - u.cc.x) / (u.cc.y - u.cc.x), 0.0, 1.0);
        // Smoothstep, not a linear ramp: it flattens at both ends, which is what makes the
        // progression read as the intended tiers without banding the volume into hard shells.
        let shaped = t * t * (3.0 - 2.0 * t);
        alpha = u.cc.z + (1.0 - u.cc.z) * shaped;
    } else {
        // With a ceiling the ramp spans the kept band, so a narrow window still reads solid.
        let head = max(f32(ceil_idx) - f32(floor_idx), 1.0);
        let t = clamp((f32(idx) - f32(floor_idx)) / head, 0.0, 1.0);
        if (u.render.x > 0.5) {
            // Translucent default: a cubic per-km ramp, so the weak echo a ray crosses for tens
            // of kilometres stays a haze and the cores it reaches stay the solid part.
            alpha = 0.02 + 0.9 * t * t * t;
        } else {
            // Opacity ramps from the threshold, not from zero: with a 45 dBZ floor the
            // surviving cores read solid instead of uniformly hazy.
            alpha = clamp(t * 1.6 + 0.15, 0.0, 1.0);
        }
    }
    // A drawn transfer function replaces either ramp above.
    if (u.tf_a.x >= 0.0) {
        alpha = tf_alpha(f32(idx));
    }
    return alpha * u.ctl.y;
}

// Opacity of a step `dt_km` long through a medium whose opacity over one kilometre is `a_km`:
// 1 - (1 - a)^dt. Splitting a path into more, shorter steps composes to the same total, which is
// what keeps translucent rendering stable when the step count changes. Mirrored on the CPU by
// `render3d::step_alpha` for the tests.
fn step_alpha(a_km: f32, dt_km: f32) -> f32 {
    let clear = clamp(1.0 - a_km, 1e-4, 1.0);
    return 1.0 - pow(clear, dt_km);
}

@group(0) @binding(0) var<uniform> u: Uniforms;
// Rg8Unorm: R = value index (0 where empty), G = 1.0 where a real value exists. Filtering both at
// once lets the value be divided by its own coverage, so interpolation only ever blends real
// voxels and empty space never drags an echo edge toward a fake weak value.
@group(0) @binding(1) var vol: texture_3d<f32>;
@group(0) @binding(3) var vol_samp: sampler;
@group(0) @binding(2) var lut: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var p = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    var o: VsOut;
    o.pos = vec4<f32>(p[vid], 0.0, 1.0);
    o.ndc = p[vid];
    return o;
}

// The depth cue's colour factor at ray parameter `t` of a march from `t0` to `t1`: 1 at the near
// side, 1 - cue at the far side. The GPU twin of `render3d::depth_shade`.
fn depth_shade(cue: f32, t: f32, t0: f32, t1: f32) -> f32 {
    let f = clamp((t - t0) / max(t1 - t0, 1e-6), 0.0, 1.0);
    return 1.0 - cue * f;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Reconstruct the world-space ray from the inverse view-projection.
    let far4 = u.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let far = far4.xyz / far4.w;
    let ro = u.cam_pos.xyz;
    let rd = normalize(far - ro);

    // Slab intersection with the (possibly sliced) volume box.
    let full_span = u.box_max.xyz - u.box_min.xyz;
    let cmin = u.box_min.xyz + u.clip_min.xyz * full_span;
    let cmax = u.box_min.xyz + u.clip_max.xyz * full_span;
    let inv = 1.0 / rd;
    let t0s = (cmin - ro) * inv;
    let t1s = (cmax - ro) * inv;
    let tsmall = min(t0s, t1s);
    let tbig = max(t0s, t1s);
    let tmin = max(max(tsmall.x, tsmall.y), max(tsmall.z, 0.0));
    let tmax = min(min(tbig.x, tbig.y), tbig.z);
    if (tmax <= tmin) {
        discard;
    }

    // CAPPI reference plane: an analytic ray/slab test against the thin horizontal band
    // (mirrors the box slab test above, but for one axis-aligned pair of planes rather than
    // three), bounded to the same [tmin, tmax] range so a plane outside the sliced box — or
    // behind a closer clip face — never shows through.
    var marker_hit = false;
    if (u.cappi_marker.w > 0.5) {
        let near_z = u.cappi_marker.x - u.cappi_marker.y;
        let far_z = u.cappi_marker.x + u.cappi_marker.y;
        if (abs(rd.z) < 1e-6) {
            marker_hit = ro.z >= near_z && ro.z <= far_z;
        } else {
            let ta = (near_z - ro.z) / rd.z;
            let tb = (far_z - ro.z) / rd.z;
            let band_min = max(min(ta, tb), tmin);
            let band_max = min(max(ta, tb), tmax);
            marker_hit = band_max > band_min;
        }
    }

    let steps_cap = i32(u.dims.w);
    // ctl.z is the world-space cell size when the caller wants one sample per cell (the map's
    // high-res volume); 0.0 keeps the fixed count. Either way `steps_cap` bounds the cost.
    var steps = steps_cap;
    if (u.ctl.z > 0.0) {
        steps = clamp(i32(ceil((tmax - tmin) / u.ctl.z)), 1, steps_cap);
    }
    // Voxel lookup always uses the full box: slicing must not restretch the texture.
    let span = full_span;
    let dims = vec3<f32>(u.dims.x, u.dims.y, u.dims.z);
    // Below the threshold a voxel is treated as empty, so raising it carves the weak echo away
    // and leaves the cores standing on their own.
    let floor_idx = u32(max(u.ctl.x, 2.0));
    // ctl.w is an optional ceiling (Phase H2's value window): above it a voxel is empty too, so
    // floor and ceiling together keep one band of values. 0 means none.
    let ceil_idx = select(255u, u32(u.ctl.w), u.ctl.w >= 2.0);
    let translucent = u.render.x > 0.5;
    let lit = translucent && u.render.w > 0.5;
    // One step's real path length in km: the step in world units, with the ray direction's
    // horizontal and vertical parts each converted by their own scale.
    let dt_world = (tmax - tmin) / f32(steps);
    let km_dir = vec3<f32>(rd.x * u.render.y, rd.y * u.render.y, rd.z * u.render.z);
    let dt_km = dt_world * length(km_dir);
    // Gradient lighting's neighbour offset: one texel along each axis.
    let texel = 1.0 / dims;
    // Headlight from just above the camera: surfaces facing the viewer read bright and the far
    // side of a core falls into shade, which is what shows its shape.
    let light = normalize(-rd + vec3<f32>(0.0, 0.0, 0.6));
    var max_idx: u32 = 0u;
    var max_t = tmin;
    let depth_cue = clamp(u.plane_slab.y, 0.0, 0.8);
    var acc_rgb = vec3<f32>(0.0);
    var acc_a = 0.0;
    for (var s = 0; s < steps; s = s + 1) {
        let t = tmin + (tmax - tmin) * (f32(s) + 0.5) / f32(steps);
        let pos = ro + rd * t;
        // A sample outside the plane's kept region is treated as empty for this ray, same as a
        // sample outside the axis-aligned slab above. With no slab thickness that region is a
        // half-space (the side the normal points toward); with one, it's a band of that
        // half-width straddling the plane instead.
        let n_dot = pos.x * u.plane.x + pos.y * u.plane.y;
        // Parenthesized: WGSL's parser treats a bare `<`/`>` in call-argument position as the
        // start of a template-argument list (as in `vec3<f32>`) unless it's wrapped.
        let clipped_by_plane = u.plane.w > 0.5 && select(
            (n_dot < u.plane.z),
            (abs(n_dot - u.plane.z) > u.plane_slab.x),
            u.plane_slab.x > 0.0,
        );
        if (!clipped_by_plane) {
            // Texel centres sit at (i + 0.5) / n, while the CPU grid puts sample i at i / (n - 1)
            // across the box, so remap before filtering.
            let uvw = ((pos - u.box_min.xyz) / span * (dims - 1.0) + 0.5) / dims;
            let samp = textureSampleLevel(vol, vol_samp, uvw, 0.0);
            var idx = 0u;
            if (samp.g > 0.5) {
                idx = u32(round(samp.r * 255.0 / samp.g));
            }
            let kept = idx >= floor_idx && idx <= ceil_idx;
            if (kept && idx > max_idx) {
                max_idx = idx;
                max_t = t;
            }
            if (translucent && kept) {
                let a = step_alpha(voxel_alpha(idx, floor_idx, ceil_idx), dt_km);
                if (a > 0.0) {
                    var rgb = textureLoad(lut, vec2<i32>(i32(idx), 0), 0).rgb;
                    if (lit) {
                        // Normal from the coverage-weighted value's central differences: the
                        // echo's own boundary, not the palette, decides which way it faces.
                        let gx = textureSampleLevel(vol, vol_samp, uvw + vec3<f32>(texel.x, 0.0, 0.0), 0.0).r
                            - textureSampleLevel(vol, vol_samp, uvw - vec3<f32>(texel.x, 0.0, 0.0), 0.0).r;
                        let gy = textureSampleLevel(vol, vol_samp, uvw + vec3<f32>(0.0, texel.y, 0.0), 0.0).r
                            - textureSampleLevel(vol, vol_samp, uvw - vec3<f32>(0.0, texel.y, 0.0), 0.0).r;
                        let gz = textureSampleLevel(vol, vol_samp, uvw + vec3<f32>(0.0, 0.0, texel.z), 0.0).r
                            - textureSampleLevel(vol, vol_samp, uvw - vec3<f32>(0.0, 0.0, texel.z), 0.0).r;
                        let g = vec3<f32>(gx, gy, gz);
                        // Lighting changes the colour drawn, never which voxels are kept or the
                        // value they hold: inside a uniform core there is no gradient and it
                        // keeps its palette colour unshaded.
                        if (length(g) > 1e-3) {
                            let nrm = -normalize(g);
                            rgb = rgb * (0.45 + 0.55 * abs(dot(nrm, light)));
                        }
                    }
                    rgb = rgb * depth_shade(depth_cue, t, tmin, tmax);
                    acc_rgb = acc_rgb + (1.0 - acc_a) * a * rgb;
                    acc_a = acc_a + (1.0 - acc_a) * a;
                    // Early ray termination: nothing behind this point can still show.
                    if (acc_a > 0.995) {
                        break;
                    }
                }
            }
        }
    }

    let has_volume = select(max_idx >= floor_idx, acc_a > 0.0, translucent);
    if (!has_volume && !marker_hit) {
        discard;
    }

    // The CAPPI marker composites first, as a faint backdrop the volume then draws over — real
    // echo always wins where a ray hits both, so the plane reads as "where this height sits"
    // rather than a haze sitting on top of the storm.
    var out_rgb = vec3<f32>(0.0);
    var out_a = 0.0;
    if (marker_hit) {
        // Pale cyan: a hue that rarely turns up in a reflectivity ramp, at low enough alpha to
        // read as a measurement overlay rather than data.
        let marker_rgb = vec3<f32>(0.65, 0.92, 1.0);
        let marker_a = 0.22;
        out_rgb = marker_rgb * marker_a;
        out_a = marker_a;
    }
    if (has_volume && translucent) {
        // Already premultiplied by the march.
        out_rgb = acc_rgb + out_rgb * (1.0 - acc_a);
        out_a = acc_a + out_a * (1.0 - acc_a);
    } else if (has_volume) {
        let color = textureLoad(lut, vec2<i32>(i32(max_idx), 0), 0);
        let alpha = voxel_alpha(max_idx, floor_idx, ceil_idx);
        if (alpha > 0.0) {
            let shaded = color.rgb * depth_shade(depth_cue, max_t, tmin, tmax);
            out_rgb = shaded * alpha + out_rgb * (1.0 - alpha);
            out_a = alpha + out_a * (1.0 - alpha);
        }
    }
    if (out_a <= 0.0) { discard; }
    return vec4<f32>(out_rgb, out_a);
}
