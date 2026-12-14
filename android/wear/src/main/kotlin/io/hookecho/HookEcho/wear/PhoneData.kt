package io.hookecho.HookEcho.wear

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.time.Duration
import java.time.Instant
import java.time.OffsetDateTime

/** One of a cell's trend lines, as the phone's cell console charts it. */
enum class TrendKind(val key: String, val label: String, val unit: String, val color: Long) {
    Reflectivity("dbz", "Reflectivity", "dBZ", 0xFF50A5F5),
    Top("top", "Cell top", "kft", 0xFF50A5F5),
    Vil("vil", "VIL", "kg/m²", 0xFF50A5F5),
    Severity("severity", "Severity", "", 0xFFFF8C3C),
    DbzHeight("dbz_hgt", "Peak height", "kft", 0xFF50A5F5),
}

/** A storm cell from the phone: every attribute its console shows, and its trend samples. */
data class PhoneCell(
    val id: String,
    val lat: Double,
    val lon: Double,
    val severity: Int?,
    val attrs: Map<String, Double>,
    val baseBelow: Boolean,
    val poh: Int?,
    val posh: Int?,
    val tvs: String?,
    val meso: String?,
    /** SCIT forecast positions: minutes ahead, lat, lon. */
    val track: List<Triple<Int, Double, Double>>,
    /** Sample times (epoch s; 0 where unknown) and each trend line's values (null: a gap). */
    val trendTimes: LongArray,
    val trends: Map<TrendKind, List<Double?>>,
) {
    fun a(key: String): Double? = attrs[key]

    /** The trend lines with at least two values, in the console's order. */
    val chartable: List<TrendKind> get() = TrendKind.values().filter { k -> trends[k].orEmpty().count { it != null } >= 2 }
}

data class PhoneCells(val site: String, val time: Instant?, val received: Instant, val cells: List<PhoneCell>) {
    fun fresh(now: Instant) = time != null && time <= now.plusSeconds(60) &&
        Duration.between(time, now) <= Relay.STALE && Duration.between(received, now) <= Relay.STALE
}

/** One model's line for one product, in the phone's display units. */
data class ForecastLine(
    val product: String,
    val label: String,
    val unit: String,
    val decimals: Int,
    val model: String,
    val modelLabel: String,
    val color: Long,
    val run: Instant?,
    val status: String,
    val why: String?,
    val expected: Int,
    val times: LongArray,
    val values: List<Double?>,
) {
    val loading get() = status == "loading"
}

data class PhoneForecast(
    val id: String,
    val lat: Double,
    val lon: Double,
    val hours: Int,
    val done: Boolean,
    val received: Instant,
    val lines: List<ForecastLine>,
    /** The background forecast's interval on the phone, hours (0 for an asked-for forecast). */
    val everyH: Int = 0,
    /** Whose position the background forecast is for: "phone" or "watch". */
    val where: String? = null,
    val generated: Instant = received,
) {
    fun fresh(now: Instant): Boolean = done && generated <= now && Duration.between(generated, now) <= Relay.STALE &&
        lines.any { it.values.any { value -> value != null } } &&
        lines.filter { it.values.isNotEmpty() }.all { line ->
            val init = line.run ?: return@all false
            init <= now && Duration.between(init, now).toHours() < (if (line.model in listOf("hrrr", "rap")) 6 else 18) &&
                line.times.any { it >= now.epochSecond }
        }

    /** The HRRR run the lines came from (the newest among them). */
    val run: Instant? get() = lines.mapNotNull { it.run }.maxOrNull()

    /** The products in the order asked, each with its lines. */
    val products: List<Pair<String, List<ForecastLine>>>
        get() = lines.groupBy { it.product }.toList()
}

/**
 * The phone's graphs on the watch: its storm cells with their trend history (sent whenever the
 * cell table changes) and model forecasts at a point the watch asks for — both read and computed
 * by HookEcho on the phone (`crates/hookecho/src/app/watch_link.rs`) and carried over the Data
 * Layer, so the watch draws the phone's numbers without fetching or decoding any of it.
 */
object PhoneData {
    const val PATH_CELLS = "/hookecho/cells"
    const val PATH_FORECAST = "/hookecho/forecast"
    const val PATH_REQUEST = "/hookecho/forecast-request"
    /** The phone's background forecast for the tile (`ForecastWorker.kt`). */
    const val PATH_BACKGROUND = "/hookecho/forecast-bg"
    /** The watch's choices for it: interval, products, position, "read one now". */
    const val PATH_BACKGROUND_CONFIG = "/hookecho/forecast-bg-config"

    /** The products the forecast screen asks for, HRRR first: the meteogram a storm day needs. */
    val OVERVIEW = listOf("t2m", "td2m", "wind10m", "gust", "cape", "refc", "precip", "mslp")

    private val cellsState = MutableStateFlow<PhoneCells?>(null)
    private val forecastState = MutableStateFlow<Map<String, PhoneForecast>>(emptyMap())
    val cells: StateFlow<PhoneCells?> get() = cellsState
    private val backgroundState = MutableStateFlow<PhoneForecast?>(null)
    /** The latest background forecast, for the tile and the forecast screen. */
    val background: StateFlow<PhoneForecast?> get() = backgroundState
    /** The latest few answers, by request id: going back to an earlier view needs no new ask. */
    val forecasts: StateFlow<Map<String, PhoneForecast>> get() = forecastState

    /** How many answers are kept. */
    private const val KEEP = 6

    fun parseCells(json: String, received: Instant): PhoneCells? = runCatching {
        require(json.length <= 100_000)
        val o = JSONObject(json)
        if (o.optInt("v") != 1) return null
        val cells = ArrayList<PhoneCell>()
        o.optJSONArray("cells")?.forEachObject { c ->
            require(c.getDouble("lat") in -90.0..90.0 && c.getDouble("lon") in -180.0..180.0)
            val attrs = HashMap<String, Double>()
            for (k in ATTRS) c.optNum(k)?.let { attrs[k] = it }
            val tr = c.optJSONObject("trend") ?: JSONObject()
            val times = tr.optJSONArray("t")?.let { a -> LongArray(a.length()) { a.optLong(it, 0) } } ?: LongArray(0)
            val trends = TrendKind.values().associateWith { k ->
                val a = tr.optJSONArray(k.key)
                (0 until times.size).map { i -> a?.optNumAt(i) }
            }
            val track = ArrayList<Triple<Int, Double, Double>>()
            c.optJSONArray("track")?.let { a ->
                for (i in 0 until a.length()) a.optJSONArray(i)?.let { p ->
                    val lat = p.optDouble(1)
                    val lon = p.optDouble(2)
                    if (lat in -90.0..90.0 && lon in -180.0..180.0 && p.optInt(0) in 1..180) {
                        track += Triple(p.getInt(0), lat, lon)
                    }
                }
            }
            cells += PhoneCell(
                id = c.getString("id"),
                lat = c.getDouble("lat"),
                lon = c.getDouble("lon"),
                severity = c.optNum("severity")?.toInt(),
                attrs = attrs,
                baseBelow = c.optBoolean("base_below"),
                poh = c.optNum("poh")?.toInt(),
                posh = c.optNum("posh")?.toInt(),
                tvs = c.optText("tvs"),
                meso = c.optText("meso"),
                track = track,
                trendTimes = times,
                trends = trends,
            )
        }
        PhoneCells(o.optString("site"), o.optText("time_utc")?.let(::instant), received, cells)
    }.getOrNull()

    fun parseForecast(json: String, received: Instant): PhoneForecast? = runCatching {
        require(json.length <= 100_000)
        val o = JSONObject(json)
        if (o.optInt("v") != 1) return null
        require(o.getDouble("lat") in -90.0..90.0 && o.getDouble("lon") in -180.0..180.0)
        require(o.getJSONArray("lines").length() in 1..8)
        val lines = ArrayList<ForecastLine>()
        o.optJSONArray("lines")?.forEachObject { l ->
            val t = l.optJSONArray("t")
            val v = l.optJSONArray("v")
            val n = t?.length() ?: 0
            require(n <= 512 && v?.length() == n && l.optInt("decimals") in 0..6)
            require((0 until n).all { t!!.getLong(it) in 1L..4102444800L && (it == 0 || t.getLong(it) > t.getLong(it - 1)) })
            lines += ForecastLine(
                product = l.getString("product"),
                label = l.optString("label"),
                unit = l.optString("unit"),
                decimals = l.optInt("decimals"),
                model = l.optString("model"),
                modelLabel = l.optString("model_label"),
                color = parseColor(l.optString("color")),
                run = l.optText("run")?.let(::instant),
                status = l.optString("status"),
                why = l.optText("why"),
                expected = l.optInt("expected"),
                times = LongArray(n) { t!!.optLong(it) },
                values = (0 until n).map { v?.optNumAt(it) },
            )
        }
        require(lines.size == o.getJSONArray("lines").length())
        val issued = o.optLong("now").takeIf { it in 1..4102444800L }?.let(Instant::ofEpochSecond)
        PhoneForecast(
            o.optString("id"), o.optDouble("lat"), o.optDouble("lon"), o.optInt("hours"), o.optBoolean("done"), received, lines,
            generated = minOf(issued ?: received, received),
            everyH = o.optInt("every_h"), where = o.optText("where"),
        )
    }.getOrNull()

    /** Keep what the phone sent at [path]: parse, store, publish. */
    @Synchronized
    fun accept(context: Context, path: String, json: String, received: Instant = Instant.now()): Boolean {
        load(context)
        var name = file(path)
        when (path) {
            PATH_CELLS -> {
                val c = parseCells(json, received) ?: return false
                if (cellsState.value?.let { it.received > received } == true) return false
                cellsState.value = c
            }
            PATH_FORECAST -> {
                val f = parseForecast(json, received) ?: return false
                forecastState.value = keep(forecastState.value, f) ?: return false
                name = "point-${f.id.hashCode()}.json"
            }
            PATH_BACKGROUND -> {
                val f = parseForecast(json, received) ?: return false
                if (f.lines.any { it.model != "hrrr" }) return false
                val old = backgroundState.value
                if (old != null && (old.received >= f.received ||
                        (old.run != null && old.lat == f.lat && old.lon == f.lon && (f.run ?: Instant.MIN) < old.run!!))) return false
                backgroundState.value = f
            }
            else -> return false
        }
        runCatching {
            val cache = File(context.filesDir, name)
            val tmp = File(context.filesDir, cache.name + ".tmp")
            tmp.writeText(JSONObject().put("received", received.epochSecond).put("json", json).toString())
            if (tmp.renameTo(cache) && path == PATH_FORECAST) {
                pointFiles(context).drop(KEEP).forEach { it.delete() }
            }
        }
        return true
    }

    private fun pointFiles(context: Context) = context.filesDir.listFiles().orEmpty()
        .filter { it.name.startsWith("point-") && it.extension == "json" }
        .sortedByDescending { it.lastModified() }

    /** What was stored, for a screen opened after it arrived. */
    @Synchronized
    fun load(context: Context) {
        if (forecastState.value.isEmpty()) {
            for (cache in pointFiles(context).take(KEEP)) {
                runCatching {
                    val o = JSONObject(cache.readText())
                    val f = parseForecast(o.getString("json"), Instant.ofEpochSecond(o.getLong("received"))) ?: return@runCatching
                    keep(forecastState.value, f)?.let { forecastState.value = it }
                }
            }
        }
        for (path in listOf(PATH_CELLS, PATH_FORECAST, PATH_BACKGROUND)) {
            if (path == PATH_CELLS && cellsState.value != null) continue
            if (path == PATH_FORECAST && forecastState.value.isNotEmpty()) continue
            if (path == PATH_BACKGROUND && backgroundState.value != null) continue
            val f = File(context.filesDir, file(path)).takeIf { it.exists() } ?: continue
            val o = runCatching { JSONObject(f.readText()) }.getOrNull() ?: continue
            val at = runCatching { Instant.ofEpochSecond(o.getLong("received")) }.getOrNull() ?: continue
            when (path) {
                PATH_CELLS -> cellsState.value = parseCells(o.optString("json"), at)
                PATH_FORECAST -> parseForecast(o.optString("json"), at)?.let { forecastState.value = mapOf(it.id to it) }
                PATH_BACKGROUND -> backgroundState.value = parseForecast(o.optString("json"), at)
            }
        }
    }

    private val io = java.util.concurrent.Executors.newSingleThreadExecutor()

    /** Catch up from the Data Layer's latest items (the listener may have missed them). */
    fun pull(context: Context, done: () -> Unit = {}) {
        runCatching {
            com.google.android.gms.wearable.Wearable.getDataClient(context.applicationContext).dataItems
                .addOnSuccessListener(io) { items ->
                    for (item in items) {
                        val path = item.uri.path ?: continue
                        if (path != PATH_CELLS && path != PATH_FORECAST && path != PATH_BACKGROUND) continue
                        val map = com.google.android.gms.wearable.DataMapItem.fromDataItem(item).dataMap
                        val json = map.getString("json") ?: continue
                        val sent = map.getLong("sent").takeIf { it > 0 }?.let(Instant::ofEpochMilli) ?: continue
                        accept(context, path, json, minOf(sent, Instant.now()))
                    }
                    items.release()
                    android.os.Handler(android.os.Looper.getMainLooper()).post { done() }
                }
                .addOnFailureListener { done() }
        }.onFailure { done() }
    }

    /**
     * Ask the phone for model forecast lines at a point. [models] are model ids or "phone" (the
     * models ticked in the phone's forecast window). [done] gets how many phones it reached.
     */
    fun requestForecast(context: Context, request: String, done: (Int) -> Unit) {
        send(context, PATH_REQUEST, request, done)
    }

    /** [all] with [f] in it, unless an answer to the same ask already there is newer; the newest [KEEP]. */
    fun keep(all: Map<String, PhoneForecast>, f: PhoneForecast): Map<String, PhoneForecast>? {
        all[f.id]?.let { old ->
            if (old.generated > f.generated || old.received > f.received || old.lat != f.lat || old.lon != f.lon || old.hours != f.hours) return null
            if (old.run != null && old.run!! > (f.run ?: Instant.MIN)) return null
            if (old.done && !f.done && old.run == f.run) return null
            if (old.generated == f.generated && old.done == f.done &&
                old.lines.sumOf { it.times.size } >= f.lines.sumOf { it.times.size } &&
                old.lines.count { !it.loading } >= f.lines.count { !it.loading }) return null
        }
        return (all + (f.id to f)).values.sortedByDescending { it.received }.take(KEEP).associateBy { it.id }
    }

    private fun file(path: String) = when (path) {
        PATH_CELLS -> "phone_cells.json"
        PATH_BACKGROUND -> "phone_forecast_bg.json"
        else -> "phone_forecast.json"
    }

    /**
     * Tell the phone's background forecast what the watch wants: how often ([hours], null keeps
     * it), which [products] (null keeps them), where the watch is, and whether to read one [now].
     */
    fun configureBackground(
        context: Context,
        hours: Int? = null,
        products: List<String>? = null,
        position: DoubleArray? = null,
        now: Boolean = false,
        done: (Int) -> Unit = {},
    ) {
        val o = JSONObject().put("now", now)
        hours?.let { o.put("hours", it) }
        products?.let { o.put("products", JSONArray(it)) }
        position?.let { o.put("lat", Math.round(it[0] * 1000) / 1000.0).put("lon", Math.round(it[1] * 1000) / 1000.0) }
        send(context, PATH_BACKGROUND_CONFIG, o.toString(), done)
    }

    private fun send(context: Context, path: String, body: String, done: (Int) -> Unit) {
        runCatching {
            val app = context.applicationContext
            com.google.android.gms.wearable.Wearable.getNodeClient(app).connectedNodes
                .addOnSuccessListener { nodes ->
                    val client = com.google.android.gms.wearable.Wearable.getMessageClient(app)
                    val node = nodes.sortedBy { it.id }.firstOrNull()
                    if (node == null) done(0)
                    else client.sendMessage(node.id, path, body.toByteArray()).addOnCompleteListener { done(if (it.isSuccessful) 1 else 0) }
                }
                .addOnFailureListener { done(0) }
        }.onFailure { done(0) }
    }

    private val ATTRS = listOf(
        "hail_in", "mvt_deg", "mvt_kt", "max_dbz", "max_dbz_hgt_kft", "top_kft", "base_kft", "vil",
        "range_nm", "az_deg", "fcst_err_nm", "mean_err_nm",
    )

    private fun instant(s: String): Instant? = runCatching { OffsetDateTime.parse(s).toInstant() }.getOrNull()

    private fun JSONObject.optNum(k: String): Double? =
        if (!has(k) || isNull(k)) null else optDouble(k).takeIf { it.isFinite() }

    private fun JSONObject.optText(k: String): String? =
        if (!has(k) || isNull(k)) null else optString(k).takeIf { it.isNotEmpty() && it != "null" }

    private fun JSONArray.optNumAt(i: Int): Double? =
        if (i >= length() || isNull(i)) null else optDouble(i).takeIf { it.isFinite() }

    private inline fun JSONArray.forEachObject(f: (JSONObject) -> Unit) {
        for (i in 0 until length()) optJSONObject(i)?.let { runCatching { f(it) } }
    }
}

/** "#50a5f5" as an opaque ARGB colour; grey when unreadable. */
fun parseColor(hex: String): Long =
    hex.removePrefix("#").takeIf { it.length == 6 }?.toLongOrNull(16)?.let { 0xFF000000 or it } ?: 0xFFAAAAAA

/** The request [PhoneData.requestForecast] sends: `watch_link.rs`'s `ForecastRequest`. */
fun forecastRequest(id: String, lat: Double, lon: Double, products: List<String>, models: List<String>, hours: Int): String =
    JSONObject()
        .put("id", id)
        .put("lat", Math.round(lat * 1000) / 1000.0)
        .put("lon", Math.round(lon * 1000) / 1000.0)
        .put("products", JSONArray(products))
        .put("models", JSONArray(models))
        .put("hours", hours)
        .toString()

/** "62 dBZ · VIL 45 · top 42 kft · TVS": a cell's chip line. */
fun cellSummary(c: PhoneCell): String = listOfNotNull(
    c.a("max_dbz")?.let { "%.0f dBZ".format(it) },
    c.a("vil")?.let { "VIL %.0f".format(it) },
    c.a("top_kft")?.let { "top %.0f kft".format(it) },
    c.a("hail_in")?.takeIf { it > 0 }?.let { "hail %.2f in".format(it) },
    c.tvs?.let { "TVS" },
    c.meso?.takeIf { c.tvs == null }?.let { "meso" },
).joinToString(" · ")

/** The console's attribute groups, as label/value rows; "—" where the phone had none. */
fun cellAttributes(c: PhoneCell, unit: SpeedUnit): List<Pair<String, String>> {
    fun f(key: String, fmt: String) = c.a(key)?.let { fmt.format(it) } ?: "—"
    val movement = c.a("mvt_deg")?.let { d -> c.a("mvt_kt")?.let { k -> "${compassName(d.toFloat())} ${formatKnots(k.toFloat(), unit)}" } } ?: "—"
    return listOf(
        "Severity" to (c.severity?.let { "$it / 100" } ?: "—"),
        "Hail size" to f("hail_in", "%.2f in"),
        "Hail probability" to (c.poh?.let { "$it%" } ?: "—"),
        "Severe hail" to (c.posh?.let { "$it%" } ?: "—"),
        "Movement" to movement,
        "Peak reflectivity" to f("max_dbz", "%.0f dBZ"),
        "Peak height" to f("max_dbz_hgt_kft", "%.1f kft"),
        "Cell top" to f("top_kft", "%.1f kft"),
        "Cell base" to (c.a("base_kft")?.let { (if (c.baseBelow) "<" else "") + "%.1f kft".format(it) } ?: "—"),
        "VIL" to f("vil", "%.0f kg/m²"),
        "TVS" to (c.tvs ?: "—"),
        "Mesocyclone" to (c.meso ?: "—"),
        "Radar range" to f("range_nm", "%.0f NM"),
        "Bearing" to f("az_deg", "%.0f°"),
        "Forecast error" to f("fcst_err_nm", "%.1f NM"),
        "Mean error" to f("mean_err_nm", "%.1f NM"),
    )
}

/** Nearest point on the remaining SCIT polyline, in a local tangent plane.
 * Never extrapolate past the last forecast or infer motion from a missing scan time.
 */
data class Approach(val km: Double, val minutes: Int)

fun PhoneCell.approach(home: DoubleArray, scan: Instant, now: Instant): Approach? {
    val age = Duration.between(scan, now).seconds / 60.0
    if (age !in 0.0..15.0 || home.size < 2 || home[0] !in -90.0..90.0 || home[1] !in -180.0..180.0) return null
    val points = listOf(Triple(0, lat, lon)) + track
    val scale = kotlin.math.cos(Math.toRadians(home[0]))
    fun east(lon: Double) = Math.IEEEremainder(lon - home[1], 360.0) * scale * 111.195
    var best: Approach? = null
    for ((a, b) in points.zipWithNext()) {
        if (b.first <= a.first || b.first > 120 || b.second !in -90.0..90.0 || b.third !in -180.0..180.0) return null
        if (b.first < age) continue
        val x = east(a.third)
        val y = (a.second - home[0]) * 111.195
        val dx = east(b.third) - x
        val dy = (b.second - a.second) * 111.195
        val dt = b.first - a.first
        val start = ((age - a.first) / dt).coerceIn(0.0, 1.0)
        val u = (-(x * dx + y * dy) / maxOf(1e-9, dx * dx + dy * dy)).coerceIn(start, 1.0)
        val km = kotlin.math.hypot(x + u * dx, y + u * dy)
        if (best == null || km < best.km) best = Approach(km, Math.round(a.first + u * dt - age).toInt())
    }
    return best
}
