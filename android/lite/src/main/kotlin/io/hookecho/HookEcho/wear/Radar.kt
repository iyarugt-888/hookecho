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
    val product: Product,
    val view: View,
    val width: Int,
    val height: Int,
    val frames: List<Bitmap>,
    val times: List<Instant>,
    /** Each frame's elevation angle, degrees; null for a volume product (tops, VIL, rain). */
    val elevations: List<Float?> = emptyList(),
    /** Centre gate sampled under the raster lock, alongside its own rendered frame. */
    val centreGates: List<Float> = emptyList(),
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
    private var product = Product.Reflectivity
    private var tilt = 0
    /** The archive time loaded up to, or null for live. */
    private var at: Instant? = null
    private var keys: List<String> = emptyList()
    // One previous product, compressed bytes only. Never reuse across sites or times.
    private data class Source(val site: Site, val product: Product, val tilt: Int, val at: Instant?)
    private var previous: Pair<Source, Map<String, ByteArray>>? = null
    private var generation = 0L
    @Volatile var retained = false
        private set
    @Volatile var expected = 0
        private set
    private val held = LinkedHashMap<String, ByteArray>()
    /** Scans that came but could not be read. Once may be the link; a second time it is the scan. */
    private val unread = HashSet<String>()
    private var decodedKeys: List<String> = emptyList()
    private var decodedProduct: Product? = null
    private var decodedTimes: List<Instant> = emptyList()

    /** Whether a scan of the loop is still to come: worth asking again before the next one is due. */
    val short: Boolean @Synchronized get() = retained || keys.size < expected

    /** Why the last load came back empty, for the screen; null when it worked. */
    @Volatile var problem: String? = null
        private set

    /** Downloads a loop's scans side by side; daemon threads, so they never hold the app open. */
    private val pool = java.util.concurrent.Executors.newFixedThreadPool(FETCH_THREADS) { r ->
        Thread(r, "radar-fetch").apply { isDaemon = true }
    }

    /**
     * Bring the held scans up to date for [site] and product. Keeps scans already held, so a
     * refresh fetches only what is new. Returns whether anything changed.
     *
     * The network work runs outside this object's lock, so a pan or zoom can render the scans
     * already held while new ones download. The newest scan comes first and [onProgress] (held,
     * wanted) is called as each lands, so a screen can draw the newest at once and show the rest
     * arriving; the others download [FETCH_THREADS] at a time. A load overtaken by another (a new
     * site, product or tilt) stops adding to the held scans.
     */
    fun load(
        site: Site,
        product: Product,
        frames: Int,
        tilt: Int = 0,
        at: Instant? = null,
        onProgress: ((Int, Int) -> Unit)? = null,
    ): Boolean {
        val target = Source(site, product, tilt, at)
        val ticket = synchronized(this) {
            val old = this.site?.let { Source(it, this.product, this.tilt, this.at) }
            if (old != target) {
                val restore = previous?.takeIf { it.first == target }?.second
                previous = if (old != null && old.site == site && old.at == at &&
                    held.isNotEmpty() && held.values.sumOf { it.size.toLong() } <= 4L * 1024 * 1024)
                    old to keys.associateWith { held.getValue(it) } else null
                held.clear()
                if (restore != null) held.putAll(restore)
                keys = held.keys.toList()
                problem = null
                expected = frames
            }
            this.site = site
            this.product = product
            this.tilt = tilt
            this.at = at
            retained = keys.isNotEmpty()
            if (retained) onProgress?.invoke(keys.size, frames)
            ++generation
        }
        val latest = Level3.latestKeys(site.id, product.codeAt(tilt), frames, at ?: Instant.now())
        val missing = synchronized(this) {
            if (generation != ticket) return false
            if (latest.isEmpty()) {
                problem = when {
                    held.isNotEmpty() -> null
                    at != null -> "No ${site.id} scans in the 2 h before then (offline, or none archived)"
                    else -> "No recent scans for ${site.id} (offline, or the site is down)"
                }
                return false
            }
            expected = latest.size
            if (latest == keys && latest.all { it in held }) {
                retained = false
                problem = null
                return false
            }
            latest.filter { it !in held }
        }
        val wanted = latest.size
        fun store(k: String, bytes: ByteArray) = synchronized(this) {
            if (generation != ticket) return@synchronized
            held[k] = bytes
            keys = latest.filter { it in held }
            onProgress?.invoke(keys.size, wanted)
        }
        // Queued scans of a load that was overtaken would hold the new one's threads, a slow link's timeout each.
        fun fetch(k: String) { if (synchronized(this) { generation == ticket }) Level3.fetch(k)?.let { store(k, it) } }
        missing.lastOrNull()?.let(::fetch)
        val rest = missing.dropLast(1)
        if (rest.isNotEmpty()) {
            runCatching {
                pool.invokeAll(rest.map { k -> java.util.concurrent.Callable { fetch(k) } })
            }
        }
        synchronized(this) {
            if (generation != ticket) return false
            if (latest.none { it in held } && keys.isNotEmpty()) {
                retained = true
                return false
            }
            retained = latest.last() !in held
            held.keys.retainAll(latest.toSet())
            unread.retainAll(latest.toSet())
            keys = latest.filter { it in held }
            problem = if (keys.isEmpty()) "Could not download ${site.id} scans" else null
        }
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
        val times = ensureDecoded()
        if (raster.frameCount == 0) return null
        val zoom = view.zoom - Math.log(scale.toDouble()) / Math.log(2.0)
        raster.setView(s, view.copy(zoom = zoom), w / scale, h / scale)
        val bitmaps = (0 until raster.frameCount).map { raster.render(it) ?: return null }
        val gates = bitmaps.indices.map { raster.reading(it, raster.width / 2, raster.height / 2) }
        val elevations = (0 until raster.frameCount).map { raster.elevation(it) }
        return Loop(s, product, view, w, h, bitmaps, times, elevations, gates)
    }

    @Synchronized
    fun renderMatching(site: Site, product: Product, tilt: Int, at: Instant?, view: View, w: Int, h: Int, scale: Int): Loop? {
        if (site != this.site || product != this.product || tilt != this.tilt || at != this.at) return null
        return render(view, w, h, scale)
    }

    /** When the newest held scan was taken, or null before a load. */
    @Synchronized
    fun newestScan(): Instant? = keys.mapNotNull { Level3.timeOf(it) }.maxOrNull()

    /**
     * Decode the held scans into the raster, unless they already are. Decoding is the expensive
     * part (a scan is hundreds of kB of runs); a pan or zoom only needs a new view, so this runs
     * again only when the held scans or the product changed. Returns the scan times decoded.
     */
    private fun ensureDecoded(): List<Instant> {
        val wanted = keys.filter { held[it] != null && Level3.timeOf(it) != null }
        if (wanted != decodedKeys || product != decodedProduct) {
            raster.clear()
            raster.setProduct(product)
            val times = ArrayList<Instant>()
            for (k in wanted) {
                if (raster.addFrame(held[k]!!)) times += Level3.timeOf(k)!!
                else if (unread.add(k)) held.remove(k)
            }
            keys = keys.filter { it in held }
            decodedKeys = wanted.filter { it in held }
            decodedProduct = product
            decodedTimes = times
        }
        return decodedTimes
    }

    /** The raw reading of frame [idx] at pixel x, y of the last rendered view. */
    @Synchronized
    fun reading(idx: Int, x: Int, y: Int): Float = raster.reading(idx, x, y)

    /**
     * The strongest echo within [radiusKm] of a point in the newest frame, for the
     * complication: dBZ, |m/s| for velocity, the highest correlation coefficient or the highest
     * weather class code for precipitation type; null when there is nothing there.
     */
    @Synchronized
    fun strongestNear(lat: Double, lon: Double, radiusKm: Double): Float? {
        val s = site ?: return null
        ensureDecoded()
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
            // Precipitation type: the highest weather class (hail outranks rain outranks snow);
            // biological, clutter and unknown say nothing about the weather.
            if (product == Product.Hydrometeor && !Hydrometeor.isWeather(v.toInt())) continue
            val m = if (product == Product.Velocity) kotlin.math.abs(v) else v
            if (best == null || m > best!!) best = m
        }
        return best
    }

    /**
     * The current product's legend as ARGB colours: [n] across its range, or one per class for
     * precipitation type ([Hydrometeor.CLASSES] order). Empty before the first load.
     */
    @Synchronized
    fun legend(n: Int = 48): IntArray {
        if (site == null) return IntArray(0)
        ensureDecoded()
        return raster.legend(n)
    }

    override fun close() {
        pool.shutdownNow()
        synchronized(this) { raster.close() }
    }
}

/** Scans downloaded at once: enough to fill a loop quickly, few enough for a watch's radio. */
private const val FETCH_THREADS = 3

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

/** The site list from the APK's assets (see [Sites]). */
fun loadSites(context: Context): List<Site> =
    Sites.parse(context.assets.open("nexrad-sites.json").bufferedReader().use { it.readText() })
