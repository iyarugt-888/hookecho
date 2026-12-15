package io.hookecho.HookEcho.wear

import java.io.File
import java.time.Instant
import kotlin.math.*
import org.json.JSONArray
import org.json.JSONObject

internal data class StationReport(
    val station: String,
    val time: Instant,
    val km: Double,
    val summary: String,
    val raw: String,
    val point: View,
    val temp: Double?,
    val dew: Double?,
    val direction: Double?,
    val speed: Double?,
    val gust: Double?,
    val category: String?,
) {
    // wxdata::stations::rh_from_dewpoint, Magnus over water.
    val humidity: Double?
        get() {
            if (temp == null || dew == null) return null
            fun exponent(t: Double) = 17.67 * t / (t + 243.5)
            return (100 * exp(exponent(dew) - exponent(temp))).coerceIn(0.0, 100.0)
        }

    fun recent(now: Instant) = now.epochSecond - time.epochSecond in 0..5400

    fun windLabel(unit: SpeedUnit) =
        listOfNotNull(
                direction?.takeIf { (speed ?: 0.0) > 0 }?.let { "${it.roundToInt()}°" },
                speed?.let { formatKnots(it.toFloat(), unit) },
                gust?.let { "G " + formatKnots(it.toFloat(), unit) },
            )
            .joinToString(" ")
            .ifEmpty { "Wind —" }

    fun age(now: Instant): String {
        val seconds = now.epochSecond - time.epochSecond
        return when {
            seconds < 0 -> "future"
            seconds > 5400 -> "stale"
            else -> "${seconds/60}m"
        }
    }
}

internal fun reports(
    body: JSONObject,
    lat: Double,
    lon: Double,
    unit: SpeedUnit,
): List<StationReport>? =
    runCatching {
            require(
                body.getInt("v") == 1 &&
                    abs(body.getDouble("lat") - lat) < 1e-6 &&
                    abs(body.getDouble("lon") - lon) < 1e-6
            )
            val stations = body.getJSONArray("stations")
            require(stations.length() <= 8)
            List(stations.length()) { i ->
                    val o = stations.getJSONObject(i)
                    val point = View(o.getDouble("lat"), o.getDouble("lon"), 8.0)
                    require(point.lat in -90.0..90.0 && point.lon in -180.0..180.0)
                    require(o.getLong("time") in 1L..4102444800L)
                    val km = MapMath.km(lat, lon, point.lat, point.lon)
                    require(km in 0.0..100.1)
                    val station = o.getString("icao")
                    require(station.matches(Regex("[A-Z0-9]{3,6}")))
                    fun field(name: String, range: ClosedFloatingPointRange<Double>) =
                        o.optDouble(name).takeIf { it in range }
                    val temp = field("temp_c", -100.0..65.0)
                    val dew = field("dew_c", -120.0..50.0)
                    val direction = field("direction", 0.0..360.0)
                    val wind = field("wind_kt", 0.0..300.0)
                    val gust = field("gust_kt", 0.0..300.0)
                    val category =
                        o.optString("category").takeIf {
                            it in listOf("VFR", "MVFR", "IFR", "LIFR")
                        }
                    val summary =
                        listOfNotNull(
                                temp?.let { "${decimal(it)}°C" },
                                dew?.let { "Td ${decimal(it)}°C" },
                                wind?.let {
                                    listOfNotNull(
                                            direction
                                                ?.takeIf { wind > 0 }
                                                ?.let { compassName(it.toFloat()) },
                                            formatKnots(it.toFloat(), unit),
                                        )
                                        .joinToString(" ")
                                },
                                gust?.let { "G " + formatKnots(it.toFloat(), unit) },
                                category,
                            )
                            .joinToString(" · ")
                    StationReport(
                        station,
                        Instant.ofEpochSecond(o.getLong("time")),
                        km,
                        summary,
                        o.optString("raw").take(2048),
                        point,
                        temp,
                        dew,
                        direction,
                        wind,
                        gust,
                        category,
                    )
                }
                .sortedByDescending { it.time }
                .distinctBy { it.station }
                .sortedBy { it.km }
        }
        .getOrNull()

internal data class StationBatch(val body: JSONObject, val rows: List<StationReport>) {
    val fetched = body.getLong("now")
}

// One atomic snapshot history per query point. Keep corrections with the same observation time.
internal class StationArchive(val root: File, val origin: View, val unit: SpeedUnit) {
    private val dir = File(root, "metar-v1")
    private val file = File(dir, digest("${origin.lat},${origin.lon}".toByteArray()))
    private val limit = 384 * 1024

    fun decode(b: JSONObject, now: Long): StationBatch? {
        if (b.optLong("now") !in 1..now + 60 || !b.optBoolean("done")) return null
        val rows = reports(b, origin.lat, origin.lon, unit) ?: return null
        if (rows.any { it.time.epochSecond > b.getLong("now") + 60 }) return null
        return StationBatch(b, rows)
    }

    fun load(now: Long): List<StationBatch> =
        runCatching {
                val source = if (file.exists()) file else File(root, "stations.json")
                require(source.length() in 1..limit.toLong())
                val a =
                    if (source == file) JSONArray(source.readText())
                    else JSONArray().put(JSONObject(source.readText()))
                require(a.length() <= 48)
                (0 until a.length())
                    .mapNotNull { a.optJSONObject(it)?.let { b -> decode(b, now) } }
                    .sortedBy { it.fetched }
            }
            .getOrDefault(emptyList())

    fun merge(old: List<StationBatch>, body: JSONObject, now: Long): List<StationBatch>? {
        val fresh = decode(body, now) ?: return null
        if (fresh.fetched < (old.lastOrNull()?.fetched ?: 0)) return null
        if (
            fresh.rows.any { r ->
                old.any { batch ->
                    batch.rows.any {
                        it.station == r.station && it.point == r.point && it.time > r.time
                    }
                }
            }
        )
            return null
        val kept =
            old.filter {
                    it.fetched >= now - 86400 &&
                        it.rows.any { r ->
                            fresh.rows.none {
                                it.station == r.station && it.point == r.point && it.time == r.time
                            }
                        }
                }
                .takeLast(47)
        return kept + fresh
    }

    fun save(batches: List<StationBatch>) {
        dir.mkdirs()
        val entries = batches.map { it.body.toString() }
        var bytes = 2
        val data =
            entries
                .asReversed()
                .takeWhile {
                    bytes += it.toByteArray().size + 1
                    bytes <= limit
                }
                .asReversed()
        require(data.isNotEmpty())
        val tmp = File.createTempFile("obs", ".tmp", dir)
        try {
            tmp.writeText(data.joinToString(",", "[", "]"))
            check(tmp.renameTo(file))
        } finally {
            tmp.delete()
        }
        dir.listFiles()
            ?.filter { it != file && it.name.length == 64 }
            ?.sortedByDescending { it.lastModified() }
            ?.drop(7)
            ?.forEach { it.delete() }
    }
}

internal fun stationHistory(batches: List<StationBatch>, station: StationReport, now: Long) =
    batches
        .flatMap { it.rows }
        .filter {
            it.station == station.station &&
                it.point == station.point &&
                it.time.epochSecond in now - 86400..now
        }
        .associateBy { it.time }
        .values
        .sortedBy { it.time }

internal enum class StationField(val title: String) {
    Thermal("Temp · dew"),
    Wind("Wind · gust"),
    Humidity("Humidity");

    fun unit(speed: SpeedUnit) =
        when (this) {
            Thermal -> "°C"
            Wind -> speed.label
            Humidity -> "%"
        }

    fun lines(samples: List<StationReport>, speed: SpeedUnit): List<ChartSeries> {
        val scale =
            when (speed) {
                SpeedUnit.Knots -> 1.0
                SpeedUnit.MilesPerHour -> 1.150779
                SpeedUnit.MetresPerSecond -> 1 / 1.943844
            }
        val times = samples.map { it.time.epochSecond }.toLongArray()
        fun line(label: String, color: Long, get: (StationReport) -> Double?) =
            ChartSeries(label, color, times, samples.map(get), 5400L)
        return when (this) {
            Thermal -> listOf(line("T", 0xffff9369) { it.temp }, line("Td", 0xff65e49e) { it.dew })
            Wind ->
                listOf(
                    line("Wind", 0xff75ccff) { it.speed?.times(scale) },
                    line("Gust", 0xffffc35a) { it.gust?.times(scale) },
                )
            Humidity -> listOf(line("RH", 0xff65e49e) { it.humidity })
        }.filter { it.values.any { v -> v != null } }
    }
}
