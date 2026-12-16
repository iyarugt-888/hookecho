package io.hookecho.HookEcho.wear

import kotlin.math.PI
import kotlin.math.atan
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.ln
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sinh
import kotlin.math.sqrt

/**
 * Web Mercator in the slippy-map frame, the same one the Rust raster uses
 * (`hookecho-lite/src/raster.rs`): at zoom `z` the world is `256 * 2^z` pixels wide, so a
 * basemap tile pixel and a radar pixel line up without either side knowing about the other.
 */
object MapMath {
    const val MIN_ZOOM = 5.0
    const val MAX_ZOOM = 12.0

    fun world(zoom: Double): Double = 256.0 * 2.0.pow(zoom)

    /** World pixel x, y of a point at [zoom]. */
    fun project(lat: Double, lon: Double, zoom: Double): DoubleArray {
        val w = world(zoom)
        val s = sin(Math.toRadians(lat)).coerceIn(-0.9999, 0.9999)
        return doubleArrayOf(
            (lon + 180.0) / 360.0 * w,
            (0.5 - ln((1 + s) / (1 - s)) / (4 * PI)) * w,
        )
    }

    /** The point at world pixel x, y at [zoom]: `[lat, lon]`. */
    fun unproject(x: Double, y: Double, zoom: Double): DoubleArray {
        val w = world(zoom)
        val n = PI * (1 - 2 * y / w)
        return doubleArrayOf(Math.toDegrees(atan(sinh(n))), x / w * 360.0 - 180.0)
    }

    /** The centre after dragging the map by [dx], [dy] screen pixels (content follows the finger). */
    fun pan(view: View, dx: Double, dy: Double): View {
        val c = project(view.lat, view.lon, view.zoom)
        val ll = unproject(c[0] - dx, c[1] - dy, view.zoom)
        return view.copy(lat = ll[0].coerceIn(-80.0, 80.0), lon = wrap(ll[1]))
    }

    fun zoomBy(view: View, delta: Double): View =
        view.copy(zoom = (view.zoom + delta).coerceIn(MIN_ZOOM, MAX_ZOOM))

    /** Screen x, y of a point on a [width] × [height] screen showing [view]. */
    fun toScreen(view: View, lat: Double, lon: Double, width: Int, height: Int): DoubleArray {
        val c = project(view.lat, view.lon, view.zoom)
        val p = project(lat, lon, view.zoom)
        return doubleArrayOf(p[0] - c[0] + width / 2.0, p[1] - c[1] + height / 2.0)
    }

    /** The point under screen x, y: `[lat, lon]`. */
    fun fromScreen(view: View, x: Double, y: Double, width: Int, height: Int): DoubleArray {
        val c = project(view.lat, view.lon, view.zoom)
        return unproject(c[0] + x - width / 2.0, c[1] + y - height / 2.0, view.zoom)
    }

    /** A basemap tile and where it goes on screen. */
    data class TilePlacement(val z: Int, val x: Int, val y: Int, val left: Double, val top: Double, val size: Double)

    /**
     * The tiles covering a [width] × [height] screen at [view]: whole-number tile zoom, each
     * tile scaled by the fractional part so a fractional zoom from the crown stays sharp-ish and
     * lined up.
     */
    fun tiles(view: View, width: Int, height: Int, maxLevel: Int = 20): List<TilePlacement> {
        val z = floor(view.zoom).toInt().coerceAtMost(maxLevel)
        val scale = 2.0.pow(view.zoom - z)
        val size = 256.0 * scale
        val c = project(view.lat, view.lon, view.zoom)
        val left = c[0] - width / 2.0
        val top = c[1] - height / 2.0
        val n = 1 shl z
        val x0 = floor(left / size).toInt()
        val x1 = floor((left + width) / size).toInt()
        val y0 = floor(top / size).toInt().coerceAtLeast(0)
        val y1 = floor((top + height) / size).toInt().coerceAtMost(n - 1)
        val out = ArrayList<TilePlacement>()
        for (ty in y0..y1) for (tx in x0..x1) {
            out += TilePlacement(z, Math.floorMod(tx, n), ty, tx * size - left, ty * size - top, size)
        }
        return out
    }

    /** Which part of an ancestor tile covers a tile: a [span] × [span] grid, cell [col], [row]. */
    data class Part(val span: Int, val col: Int, val row: Int)

    /**
     * The nearest of up to [levels] coarser tiles that [have] returns, with the part of it that
     * covers tile [z]/[x]/[y]; null when none is held.
     */
    fun <T> ancestor(z: Int, x: Int, y: Int, levels: Int, have: (Int, Int, Int) -> T?): Pair<T, Part>? {
        for (up in 1..minOf(levels, z)) {
            val span = 1 shl up
            val got = have(z - up, x shr up, y shr up) ?: continue
            return got to Part(span, x and (span - 1), y and (span - 1))
        }
        return null
    }

    /** Great-circle distance in km. */
    fun km(lat1: Double, lon1: Double, lat2: Double, lon2: Double): Double {
        val p1 = Math.toRadians(lat1)
        val p2 = Math.toRadians(lat2)
        val dp = p2 - p1
        val dl = Math.toRadians(lon2 - lon1)
        val a = sin(dp / 2).pow(2) + cos(p1) * cos(p2) * sin(dl / 2).pow(2)
        return 6371.0 * 2 * kotlin.math.atan2(sqrt(a), sqrt(1 - a))
    }

    /** Metres per screen pixel at [lat] and [zoom]. */
    fun metresPerPixel(lat: Double, zoom: Double): Double =
        156543.03392 * cos(Math.toRadians(lat)) / 2.0.pow(zoom)

    private fun wrap(lon: Double): Double = ((lon + 540.0) % 360.0) - 180.0
}

/** What the map shows: its centre and zoom (slippy-map zoom, fractional). */
data class View(val lat: Double, val lon: Double, val zoom: Double)
