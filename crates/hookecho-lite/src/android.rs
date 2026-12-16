//! JNI for the Wear OS app (`android/wear`): `io.hookecho.HookEcho.wear.LiteRaster` holds a
//! [`Raster`] behind an opaque handle. The watch does its fetching in Kotlin, as the lite page
//! does in JS; this side decodes and paints, so the watch map shows the same colours from the
//! same `.pal` files as the browser and the app.
//!
//! Every entry point takes the handle `nativeNew` returned. A zero handle, a closed one or a bad
//! argument is a no-op or an empty answer, never a crash on someone's wrist.

use crate::raster::{Product, Raster, Reading};
use jni::objects::{JByteArray, JClass, JIntArray, JObject, JString};
use jni::sys::{jboolean, jdouble, jfloat, jint, jlong, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;

fn raster<'a>(handle: jlong) -> Option<&'a mut Raster> {
    // SAFETY: the handle is a `Box<Raster>` leaked by `nativeNew` and only freed by
    // `nativeFree`; the Kotlin owner serialises every call on one thread and drops the handle
    // after freeing it.
    (handle != 0).then(|| unsafe { &mut *(handle as *mut Raster) })
}

#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeNew(
    _env: JNIEnv,
    _class: JClass,
) -> jlong {
    Box::into_raw(Box::new(Raster::new())) as jlong
}

#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeFree(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle != 0 {
        // SAFETY: see `raster`; this is the one place the box is reclaimed.
        drop(unsafe { Box::from_raw(handle as *mut Raster) });
    }
}

/// The product by index: 0 reflectivity (N0B), 1 velocity (N0G), 2 correlation coefficient
/// (N0C), 3 hydrometeor classification (N0H); anything else is reflectivity.
#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeSetProduct(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    product: jint,
) {
    if let Some(r) = raster(handle) {
        r.set_product(Product::from_index(product));
    }
}

#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeSetView(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    radar_lat: jdouble,
    radar_lon: jdouble,
    lat: jdouble,
    lon: jdouble,
    width: jint,
    height: jint,
    zoom: jdouble,
) {
    if let Some(r) = raster(handle) {
        if (1..=4096).contains(&width) && (1..=4096).contains(&height) && zoom.is_finite() {
            r.set_view(
                radar_lat,
                radar_lon,
                lat,
                lon,
                width as usize,
                height as usize,
                zoom.clamp(3.0, 17.0),
            );
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeAddFrame(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    bytes: JByteArray,
) -> jboolean {
    let Some(r) = raster(handle) else {
        return JNI_FALSE;
    };
    match env.convert_byte_array(&bytes) {
        Ok(b) if r.add_frame(&b) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeFrameCount(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    raster(handle).map_or(0, |r| r.frame_count() as jint)
}

#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeClear(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if let Some(r) = raster(handle) {
        r.clear_frames();
    }
}

#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeTrim(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    keep: jint,
) {
    if let Some(r) = raster(handle) {
        r.trim_frames(keep.max(0) as usize);
    }
}

/// Frame `idx` into `out` as ARGB ints (what `Bitmap.setPixels` takes). False, and `out`
/// untouched, for a bad index, an unset view or an `out` of the wrong length.
#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeRender(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    idx: jint,
    out: JIntArray,
) -> jboolean {
    let Some(r) = raster(handle) else {
        return JNI_FALSE;
    };
    let Ok(len) = env.get_array_length(&out) else {
        return JNI_FALSE;
    };
    if idx < 0 || len as usize != r.width * r.height {
        return JNI_FALSE;
    }
    let Some(rgba) = r.render(idx as usize) else {
        return JNI_FALSE;
    };
    let argb = argb(rgba);
    if env.set_int_array_region(&out, 0, &argb).is_err() {
        return JNI_FALSE;
    }
    JNI_TRUE
}

/// What output pixel (`x`, `y`) of frame `idx` reads: the value in dBZ or m/s; `-Inf` below
/// threshold; `+Inf` range-folded; `NaN` for no data.
#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeReading(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    idx: jint,
    x: jint,
    y: jint,
) -> jfloat {
    let Some(r) = raster(handle) else {
        return f32::NAN;
    };
    if idx < 0 || x < 0 || y < 0 {
        return f32::NAN;
    }
    encode(r.reading(idx as usize, x as usize, y as usize))
}

/// Frame `idx`'s elevation angle in degrees, or `NaN` for a volume product (echo tops, VIL,
/// rain) or no such frame.
#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeElevation(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    idx: jint,
) -> jfloat {
    let Some(r) = raster(handle) else {
        return f32::NAN;
    };
    if idx < 0 {
        return f32::NAN;
    }
    r.elevation(idx as usize).unwrap_or(f32::NAN)
}

fn encode(reading: Reading) -> f32 {
    match reading {
        Reading::Value(v) => v,
        Reading::BelowThreshold => f32::NEG_INFINITY,
        Reading::RangeFolded => f32::INFINITY,
        Reading::NoData => f32::NAN,
    }
}

fn argb(rgba: &[u8]) -> Vec<i32> {
    rgba.chunks_exact(4)
        .map(|p| i32::from_be_bytes([p[3], p[0], p[1], p[2]]))
        .collect()
}

/// The storm cells (NST) or rotation detections (NMD) of a product as [`crate::storms::encode`]'s text, or null for bytes
/// that are not a Level 3 product. Needs no raster handle.
#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeStorms<'l>(
    env: JNIEnv<'l>,
    _class: JClass,
    bytes: JByteArray,
) -> JString<'l> {
    let text = env
        .convert_byte_array(&bytes)
        .ok()
        .and_then(|b| crate::storms::detections(&b))
        .map(|d| crate::storms::encode(&d));
    match text.and_then(|t| env.new_string(t).ok()) {
        Some(s) => s,
        None => JString::from(JObject::null()),
    }
}

/// The current product's legend as ARGB ints into `out` (as many as fit): `out.len()` colours
/// across a continuous product's range, or one per class for hydrometeor classification.
/// Returns how many were written.
#[no_mangle]
pub extern "system" fn Java_io_hookecho_HookEcho_wear_LiteRaster_nativeLegend(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    out: JIntArray,
) -> jint {
    let Some(r) = raster(handle) else { return 0 };
    let Ok(cap) = env.get_array_length(&out) else {
        return 0;
    };
    let colours: Vec<i32> = r
        .legend(cap.max(0) as usize)
        .into_iter()
        .take(cap.max(0) as usize)
        .map(|c| i32::from_be_bytes([c[3], c[0], c[1], c[2]]))
        .collect();
    if env.set_int_array_region(&out, 0, &colours).is_err() {
        return 0;
    }
    colours.len() as jint
}
