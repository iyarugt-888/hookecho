package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import org.json.JSONObject
import java.io.File
import java.time.Instant

/**
 * The picture and numbers the tile and complication show, made by [RefreshWorker] in the
 * background: the newest scan around the watch (or the site) over the basemap, and the strongest
 * echo within [NEAR_KM]. The tile and complication read these files and never fetch, so a glance
 * at the wrist costs no network and no decode.
 */
object Snapshot {
    private const val PREFIX = "radar-frame-"
    const val META = "wear_snapshot.json"
    const val SIZE = 256
    const val NEAR_KM = 15.0

    // Resolve the same Level 3 request when fetching and when reading the cache.
    // Correlation and classification have no strongest value, so use base REF.
    internal data class Selection(val product: Product, val tilt: Int) {
        val code = product.codeAt(tilt)
    }

    internal fun selection(settings: WatchSettings) =
        if (settings.product.hasStrength) Selection(settings.product, settings.shownTilt)
        else Selection(Product.Reflectivity, 0)

    internal fun sourceChanged(before: WatchSettings, after: WatchSettings) =
        before.site != after.site || selection(before) != selection(after) ||
            before.locationMode != after.locationMode ||
            !before.home(null).contentEquals(after.home(null))

    // The packaged site list cannot change during this process.
    @Volatile private var catalog: List<Site>? = null
    private fun sites(context: Context) = catalog ?: loadSites(context).also { catalog = it }

    data class Meta(
        val site: String,
        /** The product drawn; never correlation, whose "strongest" means nothing. */
        val product: Product,
        /** When the scan shown was taken. */
        val scan: Instant,
        /** Strongest echo within [NEAR_KM] of [homeLat]/[homeLon] (dBZ, or |m/s|); null = none. */
        val strongest: Float?,
        val homeLat: Double,
        val homeLon: Double,
        /** The most serious NWS alert in force at the home point ("Tornado Warning"), if any. */
        val alert: String? = null,
        /** A storm cell whose forecast track reaches home ("Storm G9 in 30 min"), if any. */
        val storm: String? = null,
        val generation: String = "",
        val origin: String = "",
        val requested: Long = 0,
        val stormUntil: Long = 0,
        val arrival: Long = 0,
        val stormId: String = "",
        val level3Code: String = "",
    ) {
        internal fun matches(siteId: String, selected: Selection) =
            site == siteId && product == selected.product && level3Code == selected.code

        fun stormAt(now: Instant): String? {
            if (now.epochSecond >= stormUntil || radarAge(scan, now) == RadarAge.Expired) return null
            return if (arrival > 0) stormEstimate(stormId, Instant.ofEpochSecond(arrival), now) else storm
        }

        fun toJson(): String = JSONObject()
            .put("generation", generation).put("origin", origin).put("requested", requested)
            .put("stormUntil", stormUntil).put("arrival", arrival).put("stormId", stormId)
            .put("level3Code", level3Code)
            .put("site", site).put("product", product.name).put("scan", scan.toString())
            .put("strongest", strongest?.toDouble() ?: JSONObject.NULL)
            .put("homeLat", homeLat).put("homeLon", homeLon)
            .put("alert", alert ?: JSONObject.NULL)
            .put("storm", storm ?: JSONObject.NULL)
            .toString()

        companion object {
            fun parse(json: String): Meta? = runCatching {
                val o = JSONObject(json)
                Meta(
                    o.getString("site"),
                    Product.saved(o.optString("product").ifEmpty { null }, o.optBoolean("velocity")),
                    Instant.parse(o.getString("scan")),
                    if (o.isNull("strongest")) null else o.getDouble("strongest").toFloat(),
                    o.getDouble("homeLat"),
                    o.getDouble("homeLon"),
                    if (o.isNull("alert")) null else o.optString("alert").ifEmpty { null },
                    if (o.isNull("storm")) null else o.optString("storm").ifEmpty { null },
                    o.optString("generation", ""), o.optString("origin", ""), o.optLong("requested", 0),
                    o.optLong("stormUntil", 0), o.optLong("arrival", 0), o.optString("stormId", ""), o.optString("level3Code", ""),
                )
            }.getOrNull()
        }
    }

    private fun manifest(context: Context) = android.util.AtomicFile(File(context.filesDir, META))

    @Synchronized
    private fun read(context: Context): Meta? = runCatching {
        Meta.parse(manifest(context).readFully().decodeToString())
    }.getOrNull()?.takeIf { it.generation.isNotBlank() }

    /** A cached frame must still describe this location. Old unversioned caches are untrusted. */
    fun meta(context: Context): Meta? {
        val m = read(context) ?: return null
        val settings = WatchSettings.load(context)
        val home = settings.home(autoPosition(context))
        val origin = if (home == null) "Site" else settings.locationMode.name
        if (m.origin != origin || (home != null &&
            MapMath.km(m.homeLat, m.homeLon, home[0], home[1]) > 1.0)) return null
        // Older manifests cannot prove which tilt was drawn. Refresh before showing them.
        return m.takeIf { it.matches(pickSite(context, settings, sites(context)).id, selection(settings)) }
    }

    fun png(context: Context, generation: String): File? {
        if (!generation.matches(Regex("[0-9a-f-]{36}"))) return null
        return File(context.filesDir, "$PREFIX$generation.png").takeIf { it.isFile }
    }

    /** Write immutable image first. The only commit point is replacement of the manifest. */
    @Synchronized
    private fun publish(context: Context, m: Meta, image: Bitmap): Boolean {
        val previous = read(context)
        if (previous != null && previous.requested >= m.requested) return false
        val file = File(context.filesDir, "$PREFIX${m.generation}.png")
        file.outputStream().use {
            check(image.compress(Bitmap.CompressFormat.PNG, 100, it))
            it.fd.sync()
        }
        val store = manifest(context)
        val stream = store.startWrite()
        try {
            stream.write(m.toJson().encodeToByteArray())
            store.finishWrite(stream)
        } catch (e: Exception) {
            store.failWrite(stream)
            throw e
        }
        // Keep one previous generation for the tile host's separate resources request.
        context.filesDir.listFiles()?.filter {
            it.name.startsWith(PREFIX) && it.extension == "png" && it != file &&
                it.name != "$PREFIX${previous?.generation}.png"
        }?.forEach { it.delete() }
        return true
    }

    /** Fetch, render and write the snapshot. Blocking; call from a worker. False when offline. */
    fun make(context: Context): Boolean {
        val settings = WatchSettings.load(context)
        val requested = Instant.now()
        val site = pickSite(context, settings, sites(context))
        val position = settings.home(autoPosition(context))
        val home = position ?: doubleArrayOf(site.lat, site.lon)
        // Warning delivery must not depend on an available radar volume.
        val url = NwsAlerts.pointUrl(home[0], home[1])
        val atHome = position?.let { NwsAlerts.fetch(url) }?.filter { (it.expires ?: Instant.MAX) > Instant.now() }
        if (atHome != null && position != null) {
            WarningComplication.publish(context, url, atHome, requested)
        }
        Radar().use { radar ->
            val selected = selection(settings)
            val product = selected.product
            radar.load(site, product, 1, selected.tilt)
            val view = View(home[0], home[1], 7.5)
            val loop = radar.render(view, SIZE, SIZE) ?: return false
            val scan = loop.times.lastOrNull() ?: return false
            val strongest = radar.strongestNear(home[0], home[1], NEAR_KM)
            // The phone's most serious detection near home outranks the radar's own storm line.
            val relay = Relay.load(context)
                ?.takeIf { settings.relay && it.fresh(java.time.Instant.now()) }
            val relayLine = relay?.marks?.filter { RelayAlarm.rank(it) > 0 && MapMath.km(home[0], home[1], it.lat, it.lon) <= TVS_KM }
                ?.maxByOrNull { RelayAlarm.rank(it) }
                ?.let { "Experimental · " + relayLine(it, home[0], home[1]) }
            var arrival = 0L
            var stormId = ""
            var stormUntil = relay?.volumeTime?.plusSeconds(600)?.epochSecond ?: 0L
            val storm = relayLine
                ?: if (settings.storms) StormCells.fetch(site.id)?.let { sc ->
                    StormCache.save(context, site, sc)
                    val line = tileStormLine(sc, home[0], home[1])
                    sc.time?.takeIf { it <= Instant.now() }?.let { observed ->
                        stormUntil = observed.plusSeconds(600).epochSecond
                        if (line?.startsWith("Storm ") == true) sc.heading(home[0], home[1])?.let {
                            arrival = observed.plusSeconds(it.minutes * 60L).epochSecond
                            stormId = it.cell.id
                        }
                    } ?: run { stormUntil = 0 }
                    line
                } else null
            val out = Bitmap.createBitmap(SIZE, SIZE, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(out)
            canvas.drawColor(android.graphics.Color.BLACK)
            if (settings.basemap != Basemap.None) drawBasemap(canvas, settings.basemap, view)
            canvas.drawBitmap(loop.frames.last(), 0f, 0f, Paint().apply { alpha = (settings.opacity * 255).toInt() })
            val dot = Paint(Paint.ANTI_ALIAS_FLAG)
            val h = MapMath.toScreen(view, home[0], home[1], SIZE, SIZE)
            dot.color = 0xFF4FC3F7.toInt()
            canvas.drawCircle(h[0].toFloat(), h[1].toFloat(), 6f, dot)
            dot.style = Paint.Style.STROKE
            dot.strokeWidth = 2f
            dot.color = android.graphics.Color.WHITE
            canvas.drawCircle(h[0].toFloat(), h[1].toFloat(), 6f, dot)
            // The "near" circle the complication's number is about.
            val r = (NEAR_KM * 1000 / MapMath.metresPerPixel(home[0], view.zoom)).toFloat()
            dot.color = 0x88FFFFFF.toInt()
            dot.strokeWidth = 1.5f
            canvas.drawCircle(h[0].toFloat(), h[1].toFloat(), r, dot)
            if (settings != WatchSettings.load(context)) return false
            val origin = if (position == null) "Site" else settings.locationMode.name
            return publish(context, Meta(site.id, product, scan, strongest, home[0], home[1],
                storm = storm.takeIf { position != null }, generation = java.util.UUID.randomUUID().toString(),
                origin = origin, requested = requested.toEpochMilli(), stormUntil = stormUntil,
                arrival = if (position != null) arrival else 0, stormId = stormId, level3Code = selected.code), out)
        }
    }

    private fun drawBasemap(canvas: Canvas, style: Basemap, view: View) {
        val service = if (style == Basemap.Topo) "USGSTopo" else "USGSShadedReliefOnly"
        val dim = Paint(Paint.FILTER_BITMAP_FLAG).apply {
            colorFilter = ColorMatrixColorFilter(ColorMatrix().apply { setScale(0.42f, 0.45f, 0.5f, 1f) })
        }
        for (t in MapMath.tiles(view, SIZE, SIZE)) {
            val url = "https://basemap.nationalmap.gov/arcgis/rest/services/$service/MapServer/tile/${t.z}/${t.y}/${t.x}"
            val bytes = runCatching { Level3.get(url) }.getOrNull() ?: continue
            val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: continue
            val dst = RectF(t.left.toFloat(), t.top.toFloat(), (t.left + t.size).toFloat(), (t.top + t.size).toFloat())
            canvas.drawBitmap(bmp, Rect(0, 0, bmp.width, bmp.height), dst, dim)
        }
    }
}

/** "38 dBZ" / "42 kt" / "—": the complication's number. */
fun strongestText(meta: Snapshot.Meta, unit: SpeedUnit): String {
    val v = meta.strongest ?: return "—"
    return when (meta.product) {
        Product.Velocity -> when (unit) {
            SpeedUnit.Knots -> "%.0f".format(v * 1.943844f)
            SpeedUnit.MetresPerSecond -> "%.0f".format(v)
            SpeedUnit.MilesPerHour -> "%.0f".format(v * 2.236936f)
        }
        Product.RainHour, Product.RainTotal -> "%.2f".format(v)
        Product.Vil -> "%.1f".format(v)
        else -> "%.0f".format(v)
    }
}

fun strongestUnit(meta: Snapshot.Meta, unit: SpeedUnit): String =
    if (meta.product == Product.Velocity) unit.label else meta.product.unit.ifEmpty { "dBZ" }

/** "Storm G9 here now" / "Storm G9 in 30 min": the tile's line for a cell heading home. */
fun approachText(a: StormCells.Approach): String =
    if (a.minutes == 0) "Storm ${a.cell.id} here now" else "Storm ${a.cell.id} in ${a.minutes} min"

/**
 * The tile's storm line: a tornado vortex signature within [TVS_KM] of home comes first
 * ("TVS 12 km SW"), then a cell whose track reaches home.
 */
fun tileStormLine(sc: StormCells, lat: Double, lon: Double): String? {
    val tvs = sc.rotations.filter { it.tornadic }
        .map { it to MapMath.km(lat, lon, it.lat, it.lon) }
        .filter { it.second <= TVS_KM }
        .minByOrNull { it.second }
    if (tvs != null) return "TVS %.0f km %s".format(tvs.second, compass(lat, lon, tvs.first.lat, tvs.first.lon))
    return sc.heading(lat, lon)?.let(::approachText)
}

/** How far a tornado vortex signature may be from home and still be named on the tile, km. */
const val TVS_KM = 40.0
