package io.hookecho.HookEcho.wear

import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.location.LocationManager
import java.time.Instant

/** One loop, rendered for one view: a bitmap per frame plus when each frame was scanned. */
class Loop(
    val site: Site,
    val velocity: Boolean,
    val view: View,
    val width: Int,
    val height: Int,
    val frames: List<Bitmap>,
    val times: List<Instant>,
)

/**
 * The watch's radar loop: fetches the newest scans for a site, keeps their bytes (a loop is a
 * few MB at most) so a pan or zoom re-rasterises without refetching, and renders a [Loop] for the
 * view on screen. Every call is serialised on this object's lock; callers run it off the main
 * thread.
 */
class Radar : AutoCloseable {
    private val raster = LiteRaster()
    private var site: Site? = null
    private var velocity = false
    private var keys: List<String> = emptyList()
    private val held = LinkedHashMap<String, ByteArray>()

    /** Why the last load came back empty, for the screen; null when it worked. */
    @Volatile var problem: String? = null
        private set

    /**
     * Bring the held scans up to date for [site] and product. Keeps scans already held, so a
     * refresh fetches only what is new. Returns whether anything changed.
     */
    @Synchronized
    fun load(site: Site, velocity: Boolean, frames: Int): Boolean {
        if (site != this.site || velocity != this.velocity) {
            held.clear()
            keys = emptyList()
        }
        this.site = site
        this.velocity = velocity
        val latest = Level3.latestKeys(site.id, velocity, frames)
        if (latest.isEmpty()) {
            problem = if (held.isEmpty()) "No recent scans for ${site.id} (offline, or the site is down)" else null
            return false
        }
        if (latest == keys && latest.all { it in held }) return false
        for (k in latest) if (k !in held) Level3.fetch(k)?.let { held[k] = it }
        held.keys.retainAll(latest.toSet())
        keys = latest.filter { it in held }
        problem = if (keys.isEmpty()) "Could not download ${site.id} scans" else null
        return true
    }

    /**
     * Render the held scans for [view] on a [w] × [h] screen, at 1/[scale] of its resolution
     * (the raster's zoom drops by log2([scale]) so it still covers the whole screen; the screen
     * draws it [scale] times larger). Scans that fail to decode are skipped.
     */
    @Synchronized
    fun render(view: View, w: Int, h: Int, scale: Int = 1): Loop? {
        val s = site ?: return null
        raster.clear()
        raster.setVelocity(velocity)
        val times = ArrayList<Instant>()
        for (k in keys) {
            val bytes = held[k] ?: continue
            val t = Level3.timeOf(k) ?: continue
            if (raster.addFrame(bytes)) times += t
        }
        if (raster.frameCount == 0) return null
        val zoom = view.zoom - Math.log(scale.toDouble()) / Math.log(2.0)
        raster.setView(s, view.copy(zoom = zoom), w / scale, h / scale)
        val bitmaps = (0 until raster.frameCount).mapNotNull { raster.render(it) }
        return Loop(s, velocity, view, w, h, bitmaps, times)
    }

    /** The raw reading of frame [idx] at pixel x, y of the last rendered view. */
    @Synchronized
    fun reading(idx: Int, x: Int, y: Int): Float = raster.reading(idx, x, y)

    /**
     * The strongest echo within [radiusKm] of a point in the newest frame, for the
     * complication: dBZ (or |m/s| for velocity), or null when there is nothing there.
     */
    @Synchronized
    fun strongestNear(lat: Double, lon: Double, radiusKm: Double): Float? {
        val s = site ?: return null
        val n = 64
        // Zoom so the 64-pixel box spans the circle's diameter.
        val mpp = radiusKm * 2000.0 / n
        val zoom = Math.log(156543.03392 * Math.cos(Math.toRadians(lat)) / mpp) / Math.log(2.0)
        raster.setView(s, View(lat, lon, zoom), n, n)
        val last = raster.frameCount - 1
        if (last < 0) return null
        var best: Float? = null
        for (y in 0 until n) for (x in 0 until n) {
            val dx = x - n / 2 + 0.5
            val dy = y - n / 2 + 0.5
            if (dx * dx + dy * dy > (n / 2.0) * (n / 2.0)) continue
            val v = raster.reading(last, x, y)
            if (v.isNaN() || v.isInfinite()) continue
            val m = if (velocity) kotlin.math.abs(v) else v
            if (best == null || m > best!!) best = m
        }
        return best
    }

    override fun close() = raster.close()
}

/** The watch's own coarse position, if it may be used and the OS has one; no Play Services. */
@SuppressLint("MissingPermission")
fun lastPosition(context: Context): DoubleArray? {
    val granted = context.checkSelfPermission(android.Manifest.permission.ACCESS_COARSE_LOCATION) ==
        PackageManager.PERMISSION_GRANTED
    if (!granted) return null
    val lm = context.getSystemService(LocationManager::class.java) ?: return null
    return lm.getProviders(true)
        .mapNotNull { runCatching { lm.getLastKnownLocation(it) }.getOrNull() }
        .maxByOrNull { it.time }
        ?.let { doubleArrayOf(it.latitude, it.longitude) }
}

/** Where "near me" is: the watch's position when allowed and known, else the site. */
fun homePoint(context: Context, settings: WatchSettings, site: Site): DoubleArray =
    (if (settings.useLocation) lastPosition(context) else null) ?: doubleArrayOf(site.lat, site.lon)

/** The site to show: the chosen one, else the nearest to the watch, else KTLX. */
fun pickSite(context: Context, settings: WatchSettings, sites: List<Site>): Site {
    sites.firstOrNull { it.id == settings.site }?.let { return it }
    val here = if (settings.useLocation) lastPosition(context) else null
    if (here != null) Sites.nearest(sites, here[0], here[1], 1).firstOrNull()?.let { return it }
    return sites.firstOrNull { it.id == "KTLX" } ?: sites.first()
}

/** The site list from the APK's assets (see [Sites]). */
fun loadSites(context: Context): List<Site> =
    Sites.parse(context.assets.open("nexrad-sites.json").bufferedReader().use { it.readText() })
