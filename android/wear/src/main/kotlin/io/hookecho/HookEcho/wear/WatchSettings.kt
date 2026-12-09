package io.hookecho.HookEcho.wear

import android.content.Context

/** Basemaps the watch can draw under the radar. */
enum class Basemap(val label: String) {
    /** USGS topo, dimmed for an OLED face at night. */
    Topo("Topo (dimmed)"),
    /** USGS shaded relief only: lighter on the eye and on the link. */
    Relief("Shaded relief"),
    /** No basemap: radar on black, the cheapest on battery and data. */
    None("None"),
}

/** Velocity units shown in a gate reading. */
enum class SpeedUnit(val label: String) { Knots("kt"), MetresPerSecond("m/s"), MilesPerHour("mph") }

/**
 * The watch's radar settings, kept in plain SharedPreferences: there is no account and nothing
 * leaves the watch but the data requests themselves.
 */
data class WatchSettings(
    /** A NEXRAD id, or "" to follow the nearest site to the watch's own position. */
    val site: String = "",
    val velocity: Boolean = false,
    val loop: Boolean = true,
    val frames: Int = 6,
    /** Milliseconds a loop frame stays up (the last one is held three times as long). */
    val frameMs: Int = 500,
    /** Radar opacity, 0.4–1. */
    val opacity: Float = 0.85f,
    val basemap: Basemap = Basemap.Topo,
    val speedUnit: SpeedUnit = SpeedUnit.Knots,
    /** Minutes between background refreshes of the tile and complication. */
    val refreshMin: Int = 15,
    /** Whether the watch may use its own (coarse) position for nearest site and "near me". */
    val useLocation: Boolean = true,
    /** The last map view, restored on open. */
    val lat: Double = Double.NaN,
    val lon: Double = Double.NaN,
    val zoom: Double = 7.0,
) {
    companion object {
        val FRAME_CHOICES = listOf(4, 6, 10)
        val SPEED_CHOICES = listOf(300, 500, 800)
        val OPACITY_CHOICES = listOf(0.6f, 0.85f, 1.0f)
        val REFRESH_CHOICES = listOf(15, 30, 60)

        private const val PREFS = "watch_settings"

        fun load(context: Context): WatchSettings {
            val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val d = WatchSettings()
            return WatchSettings(
                site = p.getString("site", d.site) ?: d.site,
                velocity = p.getBoolean("velocity", d.velocity),
                loop = p.getBoolean("loop", d.loop),
                frames = p.getInt("frames", d.frames).coerceIn(1, 10),
                frameMs = p.getInt("frameMs", d.frameMs).coerceIn(100, 2000),
                opacity = p.getFloat("opacity", d.opacity).coerceIn(0.4f, 1f),
                basemap = runCatching { Basemap.valueOf(p.getString("basemap", null)!!) }.getOrDefault(d.basemap),
                speedUnit = runCatching { SpeedUnit.valueOf(p.getString("speedUnit", null)!!) }
                    .getOrDefault(d.speedUnit),
                refreshMin = p.getInt("refreshMin", d.refreshMin).coerceIn(15, 240),
                useLocation = p.getBoolean("useLocation", d.useLocation),
                lat = p.getFloat("lat", Float.NaN).toDouble(),
                lon = p.getFloat("lon", Float.NaN).toDouble(),
                zoom = p.getFloat("zoom", d.zoom.toFloat()).toDouble()
                    .coerceIn(MapMath.MIN_ZOOM, MapMath.MAX_ZOOM),
            )
        }

        fun save(context: Context, s: WatchSettings) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                .putString("site", s.site)
                .putBoolean("velocity", s.velocity)
                .putBoolean("loop", s.loop)
                .putInt("frames", s.frames)
                .putInt("frameMs", s.frameMs)
                .putFloat("opacity", s.opacity)
                .putString("basemap", s.basemap.name)
                .putString("speedUnit", s.speedUnit.name)
                .putInt("refreshMin", s.refreshMin)
                .putBoolean("useLocation", s.useLocation)
                .putFloat("lat", s.lat.toFloat())
                .putFloat("lon", s.lon.toFloat())
                .putFloat("zoom", s.zoom.toFloat())
                .apply()
        }
    }
}

/**
 * A gate reading as the watch shows it: `42.5 dBZ`, `-31 kt` (negative is toward the radar),
 * or why there is no value. [raw] follows the JNI encoding in `hookecho-lite/src/android.rs`:
 * the value; −∞ below threshold; +∞ range-folded; NaN no data.
 */
fun formatReading(raw: Float, velocity: Boolean, unit: SpeedUnit): String = when {
    raw.isNaN() -> "No data"
    raw == Float.NEGATIVE_INFINITY -> "Below threshold"
    raw == Float.POSITIVE_INFINITY -> "Range folded"
    !velocity -> "%.1f dBZ".format(raw)
    else -> {
        val v = when (unit) {
            SpeedUnit.Knots -> raw * 1.943844f
            SpeedUnit.MetresPerSecond -> raw
            SpeedUnit.MilesPerHour -> raw * 2.236936f
        }
        val dir = if (raw < 0) "inbound" else if (raw > 0) "outbound" else ""
        "%.0f %s %s".format(v, unit.label, dir).trim()
    }
}
