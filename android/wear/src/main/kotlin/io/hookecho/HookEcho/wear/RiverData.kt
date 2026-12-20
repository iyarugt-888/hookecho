package io.hookecho.HookEcho.wear

import java.io.File
import java.net.URLEncoder
import java.time.Instant
import java.util.Locale
import kotlin.math.*
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

internal const val NWPS = "https://api.water.noaa.gov/nwps/v1/gauges"
private const val FIM =
    "https://maps.water.noaa.gov/server/rest/services/fim_libs/static_stage_based_catfim/FeatureServer"
private val layers = listOf(2, 3, 5, 6, 8, 9, 11, 12, 13)
private val lidPattern = Regex("[A-Z0-9]{3,10}")

internal fun feet(v: Double?) =
    v?.let { String.format(Locale.US, "%.2f", it).trimEnd('0').trimEnd('.') + " ft" } ?: "—"

internal fun riverDate(t: Long?) =
    t?.let {
        WatchTime.date(Instant.ofEpochSecond(it))
    } ?: "Time unavailable"

private fun JSONObject.time(key: String) =
    runCatching { Instant.parse(getString(key)).epochSecond }.getOrNull()

private fun JSONObject.stage(key: String) = optDouble(key).takeIf { it.isFinite() && it > -900 }

private fun JSONArray?.objects() =
    this?.let { a -> (0 until a.length()).mapNotNull { a.optJSONObject(it) } }.orEmpty()

internal data class Gauge(
    val lid: String,
    val name: String,
    val point: View,
    val stage: Double?,
    val time: Long?,
    val category: String,
    val forecast: Double?,
    val valid: Long?,
) {
    fun label(now: Long): String =
        when {
            stage == null -> "No stage"
            time == null || now - time !in 0..7200 || category == "obs_not_current" ->
                "Old / unverified"
            category == "no_flooding" -> "Below flood"
            category in listOf("action", "minor", "moderate", "major") -> category
            else -> "Unrated"
        }
}

private fun JSONObject.gauge(): Gauge {
    val id = getString("lid").uppercase(Locale.US)
    require(lidPattern.matches(id))
    val p = View(getDouble("latitude"), getDouble("longitude"), 11.5)
    require(p.lat in -85.0..85.0 && p.lon in -180.0..180.0)
    val status = optJSONObject("status")
    val obs = status?.optJSONObject("observed")
    val fc = status?.optJSONObject("forecast")
    fun JSONObject.ft() = stage("primary")?.takeIf { optString("primaryUnit") == "ft" }
    return Gauge(
        id,
        optString("name", id),
        p,
        obs?.ft(),
        obs?.time("validTime"),
        obs?.optString("floodCategory").orEmpty(),
        fc?.ft(),
        fc?.time("validTime"),
    )
}

internal fun nearbyUrl(p: View): String {
    fun fmt(v: Double) = String.format(Locale.US, "%.4f", v)
    return "$NWPS?bbox.xmin=${fmt(max(-180.0,p.lon-.5))}&bbox.ymin=${fmt(p.lat-.5)}&bbox.xmax=${fmt(min(180.0,p.lon+.5))}&bbox.ymax=${fmt(p.lat+.5)}&srid=EPSG_4326"
}

internal fun gauges(b: JSONObject, p: View) =
    b.getJSONArray("gauges")
        .objects()
        .mapNotNull { runCatching { it.gauge() }.getOrNull() }
        .filter { abs(it.point.lat - p.lat) <= .501 && abs(it.point.lon - p.lon) <= .501 }
        .distinctBy { it.lid }
        .sortedBy { measure(p, it.point).km }
        .take(80)

internal data class GaugeInfo(
    val gauge: Gauge,
    val levels: List<Pair<Double, String>>,
    val crests: List<Pair<Double, String>>,
    val impacts: List<Pair<Double, String>>,
    val active: Boolean,
)

internal fun gaugeInfo(b: JSONObject, id: String): GaugeInfo {
    val g = b.gauge()
    require(g.lid == id)
    val f = b.optJSONObject("flood")?.takeIf { it.optString("stageUnits") == "ft" }
    val levels =
        listOf("action", "minor", "moderate", "major").mapNotNull { k ->
            f?.optJSONObject("categories")?.optJSONObject(k)?.stage("stage")?.let { it to k }
        }
    val crests =
        listOf("historic", "recent")
            .flatMap { k ->
                f?.optJSONObject("crests")?.optJSONArray(k).objects().mapNotNull {
                    val t = it.time("occurredTime") ?: return@mapNotNull null
                    val z = it.stage("stage") ?: return@mapNotNull null
                    z to
                        (Instant.ofEpochSecond(t).atZone(java.time.ZoneId.systemDefault()).toLocalDate().toString() +
                            if (it.optString("preliminary") == "P") " · prelim" else "")
                }
            }
            .distinct()
            .sortedByDescending { it.first }
    val impacts =
        f?.optJSONArray("impacts")
            .objects()
            .mapNotNull { r -> r.stage("stage")?.let { it to r.optString("statement") } }
            .filter { it.second.isNotBlank() }
            .sortedBy { it.first }
    return GaugeInfo(
        g,
        levels,
        crests,
        impacts,
        b.optJSONObject("inService")?.optBoolean("enabled", true) != false,
    )
}

internal data class RiverSample(val at: Long, val stage: Double?, val flow: Double?)

internal data class Hydro(
    val obs: List<RiverSample>,
    val fc: List<RiverSample>,
    val issued: Long?,
) {
    fun lines(flow: Boolean, hours: Int): List<ChartSeries> {
        val start = (obs.lastOrNull()?.at ?: 0) - hours * 3600L
        fun line(rows: List<RiverSample>, label: String, color: Long) =
            ChartSeries(
                label,
                color,
                rows.map { it.at }.toLongArray(),
                rows.map { if (flow) it.flow else it.stage },
                21600,
            )
        return listOf(
                line(obs.filter { it.at >= start }, "Obs", 0xff5ddfff),
                line(fc, "Fcst", 0xffffb54c),
            )
            .filter { it.values.any { v -> v != null } }
    }
}

internal fun hydro(b: JSONObject): Hydro {
    require(b.has("observed") || b.has("forecast"))
    fun series(k: String): List<RiverSample> {
        val s = b.optJSONObject(k) ?: return emptyList()
        val stage = s.optString("primaryUnits") == "ft"
        val factor =
            when (s.optString("secondaryUnits").lowercase()) {
                "kcfs" -> 1000.0
                "cfs" -> 1.0
                else -> null
            }
        return s.optJSONArray("data")
            .objects()
            .mapNotNull { r ->
                val t = r.time("validTime") ?: return@mapNotNull null
                RiverSample(
                    t,
                    if (stage) r.stage("primary") else null,
                    factor?.let { f ->
                        r.optDouble("secondary").takeIf { it.isFinite() && it >= 0 }?.times(f)
                    },
                )
            }
            .distinctBy { it.at }
            .sortedBy { it.at }
    }
    return Hydro(
        series("observed"),
        series("forecast"),
        b.optJSONObject("forecast")?.time("issuedTime"),
    )
}

private fun enc(text: String) = URLEncoder.encode(text, "UTF-8")

private fun lid(id: String) = id.also { require(lidPattern.matches(it)) }.lowercase(Locale.US)

internal fun libraryUrl(id: String): String {
    val defs = layers.joinToString(",", "{", "}") { "\"${it}\":\"ahps_lid='${lid(id)}'\"" }
    return "$FIM/query?layerDefs=${enc(defs)}&returnGeometry=false&f=json"
}

internal data class FloodLevel(val layer: Int, val height: Double, val name: String) {
    val field
        get() = if (layer in listOf(2, 5, 8, 11)) "interval_stage" else "stage"

    fun url(id: String): String {
        val where =
            enc("ahps_lid='${lid(id)}' AND $field > ${height-.005} AND $field < ${height+.005}")
        return "$FIM/$layer/query?where=$where&outFields=ahps_lid%2C$field&returnGeometry=true&outSR=4326&maxAllowableOffset=0.0002&geometryPrecision=5&f=json"
    }
}

private fun JSONObject.complete() {
    require(!has("error") && !optBoolean("exceededTransferLimit"))
}

internal fun floodLevels(b: JSONObject, id: String): List<FloodLevel> {
    b.complete()
    val out = mutableListOf<FloodLevel>()
    for (l in b.getJSONArray("layers").objects()) {
        l.complete()
        val layer = l.getInt("id")
        if (layer !in layers) continue
        for (feature in l.getJSONArray("features").objects()) {
            val a = feature.getJSONObject("attributes")
            require(a.getString("ahps_lid").equals(id, true))
            val z =
                a.stage(if (layer in listOf(2, 5, 8, 11)) "interval_stage" else "stage") ?: continue
            if (out.none { abs(it.height - z) < .005 })
                out += FloodLevel(layer, z, a.optString("magnitude"))
        }
    }
    return out.sortedBy { it.height }
}

// Coordinates relative to the gauge at zoom 12. Preserve Esri ring winding for holes.
internal data class FloodShape(val rings: List<FloatArray>, val extent: Float)

internal fun floodShape(b: JSONObject, g: Gauge, level: FloodLevel): FloodShape {
    b.complete()
    require(b.getJSONObject("spatialReference").getInt("wkid") == 4326)
    val origin = MapMath.project(g.point.lat, g.point.lon, 12.0)
    val rings = mutableListOf<FloatArray>()
    var count = 0
    var extent = 0f
    val features = b.getJSONArray("features")
    for (i in 0 until features.length()) {
        val f = features.getJSONObject(i)
        val a = f.getJSONObject("attributes")
        require(
            a.getString("ahps_lid").equals(g.lid, true) &&
                abs(a.getDouble(level.field) - level.height) < .005
        )
        val paths = f.getJSONObject("geometry").getJSONArray("rings")
        for (j in 0 until paths.length()) {
            val r = paths.getJSONArray(j)
            count += r.length()
            require(count <= 40000)
            if (r.length() < 4) continue
            val path = FloatArray(2 * r.length())
            for (k in 0 until r.length()) {
                val pair = r.getJSONArray(k)
                val lon = pair.getDouble(0)
                val lat = pair.getDouble(1)
                require(lon in -180.0..180.0 && lat in -85.0..85.0)
                val xy = MapMath.project(lat, lon, 12.0)
                for (c in 0..1) {
                    val delta = (xy[c] - origin[c]).toFloat()
                    path[2 * k + c] = delta
                    extent = max(extent, abs(delta))
                }
            }
            require(path[0] == path[path.size - 2] && path[1] == path.last())
            rings += path
        }
    }
    require(rings.isNotEmpty())
    return FloodShape(rings, extent)
}

internal data class RiverReply<T>(val value: T, val fetched: Long, val offline: Boolean)

private val waterLock = Mutex()

internal suspend fun <T> riverFetch(
    dir: File,
    url: String,
    ttl: Long,
    refresh: Boolean,
    parse: (JSONObject) -> T,
    download: (String) -> ByteArray = {
        Level3.get(it, accept = "application/json", maxBytes = 1048576)
    },
): RiverReply<T> =
    withContext(Dispatchers.IO) {
        waterLock.withLock {
            val file = File(dir, digest(url.toByteArray()))
            val now = Instant.now().epochSecond
            val saved = file.lastModified() / 1000
            fun read() =
                runCatching {
                        require(file.length() in 1L..1048576L)
                        parse(JSONObject(file.readText()))
                    }
                    .getOrNull()
            if (!refresh && now - saved in 0 until ttl)
                read()?.let {
                    return@withLock RiverReply(it, saved, false)
                }
            try {
                ensureActive()
                val bytes = download(url)
                require(bytes.size <= 1048576)
                ensureActive()
                val value = parse(JSONObject(bytes.toString(Charsets.UTF_8)))
                if (file.isFile && (value is GaugeInfo || value is Hydro)) {
                    fun latest(v: Any?) =
                        when (v) {
                            is GaugeInfo -> v.gauge.time
                            is Hydro -> v.obs.lastOrNull()?.at
                            else -> null
                        }
                    val stamp = latest(value)
                    val previous = read()
                    if (stamp != null && previous != null && (latest(previous) ?: 0) > stamp)
                        return@withLock RiverReply(previous, saved, true)
                }
                runCatching {
                    dir.mkdirs()
                    val tmp = File.createTempFile("river", ".tmp", dir)
                    try {
                        tmp.writeBytes(bytes)
                        check(tmp.renameTo(file))
                    } finally {
                        tmp.delete()
                    }
                    dir.listFiles()
                        ?.filter { it != file }
                        ?.sortedByDescending { it.lastModified() }
                        ?.drop(23)
                        ?.forEach { it.delete() }
                }
                RiverReply(value, now, false)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                RiverReply(read() ?: throw e, saved, true)
            }
        }
    }


/** About three hours, choosing the nearest reading within 30 minutes of the target. */
internal fun Hydro.stageChange(now: Long): Double? {
    val latest = obs.lastOrNull { it.stage != null && now - it.at in 0..7200 } ?: return null
    val target = latest.at - 10800
    val past = obs.filter { it.stage != null && kotlin.math.abs(it.at - target) <= 1800 }
        .minByOrNull { kotlin.math.abs(it.at - target) } ?: return null
    return latest.stage!! - past.stage!!
}
