package io.hookecho.HookEcho.wear

import java.io.File
import java.io.IOException
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.*
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

/*
 * Model values at one point, read by the watch itself. NOAA's NOMADS cuts a field down to the few
 * grid points around a place, so an hour of one product is about 200 bytes and a two-day chart
 * needs no phone. Runs and hours are the ones NOMADS lists, never assumed.
 */

private const val HOUR = 3600L
private const val NOMADS = "https://nomads.ncep.noaa.gov/cgi-bin/"
private val DAY = DateTimeFormatter.ofPattern("uuuuMMdd", Locale.ROOT).withZone(ZoneOffset.UTC)

enum class PointModel(val label: String, val detail: String, private val script: String, private val half: Double) {
    Hrrr("HRRR", "3 km · hourly runs", "filter_hrrr_2d.pl", .04),
    Rap("RAP", "13 km · hourly runs", "filter_rap.pl", .15),
    Gfs("GFS", "0.25° · every 6 h", "filter_gfs_0p25.pl", .25);

    val fields get() = PointField.entries.filter { this in it.ids }

    /** Roughly where the model reaches; asked before anything is downloaded. */
    fun covers(lat: Double, lon: Double) = this == Gfs || (lat in 21.0..53.0 && lon in -135.0..-60.0)

    private fun dir(run: Long): String {
        val at = Instant.ofEpochSecond(run)
        val day = DAY.format(at)
        return when (this) {
            Hrrr -> "/hrrr.$day/conus"
            Rap -> "/rap.$day"
            Gfs -> "/gfs.$day/%02d/atmos".format(Locale.ROOT, hour(run))
        }
    }

    private fun file(run: Long, lead: Int) = when (this) {
        Hrrr -> "hrrr.t%02dz.wrfsfcf%02d.grib2"
        Rap -> "rap.t%02dz.awp130pgrbf%02d.grib2"
        Gfs -> "gfs.t%02dz.pgrb2.0p25.f%03d"
    }.format(Locale.ROOT, hour(run), lead)

    /** The listings that can hold a run still on the server, newest first, each with its time. */
    fun listings(now: Long): List<Pair<Long, String>> {
        val times = if (this == Gfs) (0L..4L).map { now / 21600 * 21600 - it * 21600 }
            else (0L..1L).map { now / 86400 * 86400 - it * 86400 }
        return times.map { it to NOMADS + script + "?dir=" + escape(dir(it)) }
    }

    /** The runs a listing names, with the hours published so far. */
    fun parse(at: Long, page: String): List<Cycle> {
        val name = when (this) {
            Hrrr -> Regex("""hrrr\.t(\d\d)z\.wrfsfcf(\d\d)\.grib2""")
            Rap -> Regex("""rap\.t(\d\d)z\.awp130pgrbf(\d\d)\.grib2""")
            Gfs -> Regex("""gfs\.t(\d\d)z\.pgrb2\.0p25\.f(\d{3})""")
        }
        return name.findAll(page).map { it.groupValues[1].toLong() to it.groupValues[2].toInt() }
            .filter { it.first < 24 && it.second <= MAX_LEAD }
            .groupBy({ it.first }, { it.second })
            .map { (h, leads) -> Cycle(at / 86400 * 86400 + h * HOUR, leads.distinct().sorted()) }
            .sortedByDescending { it.run }
    }

    fun url(key: RunKey, lead: Int): String {
        val id = key.field.ids.getValue(this)
        fun n(v: Double) = "%.2f".format(Locale.ROOT, v)
        return NOMADS + script + "?dir=" + escape(dir(key.run)) + "&file=" + file(key.run, lead) +
            id.vars.joinToString("") { "&var_$it=on" } + "&lev_${id.level}=on&subregion=" +
            "&toplat=${n(key.lat + half)}&bottomlat=${n(key.lat - half)}" +
            "&leftlon=${n(key.lon - half)}&rightlon=${n(key.lon + half)}"
    }

    companion object {
        const val MAX_LEAD = 48
        private fun hour(run: Long) = (run / HOUR % 24).toInt()
        private fun escape(s: String) = s.replace("/", "%2F")
    }
}

/** How a model files a field. [quantity] differs where two models do not mean the same thing. */
class FieldId(val vars: List<String>, val level: String, val quantity: String)

private fun ids(v: String, level: String) =
    PointModel.entries.associateWith { FieldId(v.split(','), level, "$v $level") }

enum class PointField(val label: String, val short: String, /** The phone's name for it. */ val phone: String, val ids: Map<PointModel, FieldId>) {
    Temp("Temperature", "Temp", "t2m", ids("TMP", "2_m_above_ground")),
    Dew("Dew point", "Dew pt", "td2m", ids("DPT", "2_m_above_ground")),
    Wind("Wind", "Wind", "wind10m", ids("UGRD,VGRD", "10_m_above_ground")),
    Gust("Gusts", "Gusts", "gust", ids("GUST", "surface")),
    Cape("CAPE", "CAPE", "cape", ids("CAPE", "surface")),
    // The two reduce pressure to sea level differently, so theirs are not one quantity.
    Pressure("Sea level pressure", "Pressure", "mslp", ids("MSLMA", "mean_sea_level") +
        (PointModel.Gfs to FieldId(listOf("PRMSL"), "mean_sea_level", "PRMSL"))),
    Rain("Rain, 1 h", "Rain 1 h", HOURLY_PRECIP, ids("APCP", "surface") - PointModel.Gfs),
    Total("Rain since start", "Rain total", "precip", ids("APCP", "surface"));

    val accumulates get() = this == Rain || this == Total

    fun unit(s: WatchSettings) = when (this) {
        Temp, Dew -> if (s.fahrenheit) "°F" else "°C"
        Wind, Gust -> s.speedUnit.label
        Cape -> "J/kg"
        Pressure -> "hPa"
        Rain, Total -> if (s.rainMm) "mm" else "in"
    }

    fun decimals(s: WatchSettings) = when (this) {
        Rain, Total -> if (s.rainMm) 1 else 2
        else -> 0
    }

    /** A change is often smaller than the value's own last place. */
    fun changeDecimals(s: WatchSettings) = if (this == Cape) 0 else maxOf(1, decimals(s))

    /** From the file's unit to the one shown. Every one is linear, so a difference converts too. */
    fun show(v: Double, s: WatchSettings): Double = when (this) {
        Temp, Dew -> (v - 273.15).let { if (s.fahrenheit) it * 1.8 + 32 else it }
        Wind, Gust -> when (s.speedUnit) {
            SpeedUnit.Knots -> v * 1.943844
            SpeedUnit.MetresPerSecond -> v
            SpeedUnit.MilesPerHour -> v * 2.236936
        }
        Cape -> v
        Pressure -> v / 100
        Rain, Total -> if (s.rainMm) v else v / 25.4
    }
}

/** A run and the hours of it that are published. */
data class Cycle(val run: Long, val leads: List<Int>) {
    /** Far enough along to read as a forecast, and to the hour wanted. */
    fun ready(lead: Int) = lead in leads && leads.last() >= 18
}

/** One line: a model's field from one run at one place, to a hundredth of a degree. */
data class RunKey(val model: PointModel, val field: PointField, val run: Long, val lat: Double, val lon: Double) {
    fun sameLine(o: RunKey) = copy(run = 0) == o.copy(run = 0)
    val file get() = "%s-%s-%d-%.2f-%.2f.json".format(Locale.ROOT, model.name, field.name, run, lat, lon)

    companion object {
        fun near(v: Double) = Math.round(v * 100) / 100.0
    }
}

/** A value valid at [at]. [from] is where its accumulation starts, or [at] for an instant. */
data class PointSample(val at: Long, val from: Long, val value: Double)

/** What has been read of a run: samples by hour, and why an hour has none. */
data class RunLine(
    val key: RunKey,
    val published: List<Int>,
    val samples: Map<Int, PointSample>,
    val missing: Map<Int, String> = emptyMap(),
    val read: Long = 0,
    /** Only some of the run's hours were asked for (a dashboard pin). It is not the run's whole line. */
    val part: Boolean = false,
) {
    val complete get() = !part && settled
    /** Every hour asked for has an answer. */
    val settled get() = published.isNotEmpty() && published.all { it in samples || it in missing }
    val times get() = published.map { key.run + it * HOUR }

    fun series(label: String, color: Long, show: (Double) -> Double): ChartSeries {
        val at = times
        return ChartSeries(label, color, at.toLongArray(),
            published.map { samples[it]?.let { s -> show(s.value) } }, HOUR)
    }

    fun json() = JSONObject().put("v", 1).put("model", key.model.name).put("field", key.field.name)
        .put("run", key.run).put("lat", key.lat).put("lon", key.lon).put("read", read)
        .put("hours", JSONArray(published))
        .put("x", JSONArray(samples.entries.sortedBy { it.key }.map { (h, s) ->
            JSONArray(listOf(h, s.at, s.from, s.value))
        }))
        .put("gone", JSONObject(missing.mapKeys { it.key.toString() })).put("part", part)
        .toString()

    companion object {
        fun parse(text: String): RunLine? = runCatching {
            val o = JSONObject(text)
            require(o.getInt("v") == 1)
            val key = RunKey(PointModel.valueOf(o.getString("model")), PointField.valueOf(o.getString("field")),
                o.getLong("run"), o.getDouble("lat"), o.getDouble("lon"))
            val hours = o.getJSONArray("hours").let { a -> (0 until a.length()).map(a::getInt) }
            val x = o.getJSONArray("x")
            val samples = (0 until x.length()).associate { i ->
                val a = x.getJSONArray(i)
                require(a.getDouble(3).isFinite())
                a.getInt(0) to PointSample(a.getLong(1), a.getLong(2), a.getDouble(3))
            }
            val gone = o.getJSONObject("gone")
            require(hours.size <= PointModel.MAX_LEAD + 1 && hours == hours.distinct().sorted())
            RunLine(key, hours, samples, gone.keys().asSequence().associate { it.toInt() to gone.getString(it) }, o.getLong("read"), o.optBoolean("part"))
        }.getOrNull()
    }
}

/** One valid time in both runs. A side without a value has none; nothing is put in its place. */
data class ChangeAt(val at: Long, val now: Double?, val then: Double?) {
    val change get() = if (now != null && then != null) now - then else null
}

sealed interface RunChange {
    data class No(val why: String) : RunChange
    data class Yes(val hours: List<ChangeAt>) : RunChange {
        /** The largest change either way; the earliest of equals. */
        val biggest get() = hours.filter { (it.change ?: 0.0) != 0.0 }.maxByOrNull { abs(it.change!!) }
    }

    companion object {
        fun of(line: RunLine, pinned: RunLine): RunChange {
            val a = line.key
            val b = pinned.key
            if (a == b) return No("This is the pinned run")
            if (a.lat != b.lat || a.lon != b.lon) return No("Pinned at another place")
            val qa = a.field.ids[a.model]?.quantity
            val qb = b.field.ids[b.model]?.quantity
            if (qa == null || qb == null || qa != qb || a.field != b.field) return No("Not the same quantity")
            val mine = line.samples.values.associateBy { it.at }
            val other = pinned.samples.values.associateBy { it.at }
            val shared = mine.keys.filter { it in other }
            if (shared.isEmpty()) return No("No hour in common yet")
            // Totals over different spans are different amounts, however close their ends are.
            fun fits(t: Long) = mine.getValue(t).from == other.getValue(t).from
            if (shared.none(::fits)) return No("Totals start at different times")
            val span = line.times
            return Yes(span.map { t -> ChangeAt(t, mine[t]?.value, other[t]?.takeIf { t !in mine || fits(t) }?.value) })
        }
    }
}

/** The one part of GRIB2 the point service answers with: a small grid, packed simply. */
internal object PointGrib {
    class Message(val category: Int, val number: Int, val from: Long, val at: Long, val value: Double)

    /** Every message's value at the grid point nearest the place; an error when it is not on the grid. */
    fun read(bytes: ByteArray, lat: Double, lon: Double): List<Message> {
        val out = ArrayList<Message>()
        var p = 0
        while (p + 16 <= bytes.size) {
            require(String(bytes, p, 4, Charsets.US_ASCII) == "GRIB" && bytes[p + 7].toInt() == 2) { "not GRIB2" }
            val end = p + long(bytes, p + 8)
            require(end in (p + 20L)..bytes.size.toLong()) { "cut short" }
            out += try { message(bytes, p, end.toInt(), lat, lon) } catch (e: IndexOutOfBoundsException) {
                throw IllegalArgumentException("cut short", e)
            }
            p = end.toInt()
        }
        require(out.isNotEmpty()) { "empty" }
        return out
    }

    private fun message(b: ByteArray, start: Int, end: Int, lat: Double, lon: Double): Message {
        var q = start + 16
        var run = 0L
        var cell = -1
        var points = 0
        var product = IntArray(2)
        var span = 0L to 0L
        var pack = -1
        var present = true
        var rank = 0
        while (q + 5 <= end - 4) {
            val n = int(b, q)
            require(n >= 5 && q + n <= end - 4) { "cut short" }
            when (b[q + 4].toInt()) {
                1 -> run = java.time.LocalDateTime.of(short(b, q + 12), u(b, q + 14), u(b, q + 15), u(b, q + 16), u(b, q + 17), u(b, q + 18))
                    .toEpochSecond(ZoneOffset.UTC)
                3 -> {
                    points = int(b, q + 6)
                    require(points in 1..4096) { "too many points" }
                    cell = cell(b, q, lat, lon)
                }
                4 -> {
                    val template = short(b, q + 7)
                    require(template == 0 || template == 8) { "product $template" }
                    require(b[q + 17].toInt() == 1) { "time unit" }
                    product = intArrayOf(u(b, q + 9), u(b, q + 10))
                    val from = run + int(b, q + 18) * HOUR
                    span = if (template == 0) from to from else {
                        // An accumulation: one time range, a sum, in hours.
                        require(u(b, q + 41) == 1 && u(b, q + 46) == 1 && u(b, q + 48) == 1) { "time range" }
                        from to from + int(b, q + 49) * HOUR
                    }
                }
                5 -> {
                    require(short(b, q + 9) == 0) { "packing ${short(b, q + 9)}" }
                    pack = q
                }
                6 -> when (u(b, q + 5)) {
                    255 -> rank = cell
                    0 -> {
                        fun bit(i: Int) = u(b, q + 6 + i / 8) shr (7 - i % 8) and 1
                        present = bit(cell) == 1
                        rank = (0 until cell).sumOf(::bit)
                    }
                    else -> throw IllegalArgumentException("bitmap")
                }
                7 -> {
                    require(pack >= 0 && cell in 0 until points) { "order" }
                    val bits = u(b, pack + 19)
                    require(bits <= 32 && (rank + 1L) * bits <= (n - 5) * 8L) { "cut short" }
                    var x = 0L
                    for (i in rank * bits until (rank + 1) * bits) x = x * 2 + (u(b, q + 5 + i / 8) shr (7 - i % 8) and 1)
                    val reference = Float.fromBits(int(b, pack + 11)).toDouble()
                    val value = (reference + x * 2.0.pow(signed(b, pack + 15, 2))) / 10.0.pow(signed(b, pack + 17, 2))
                    require(present && value.isFinite()) { "no value" }
                    return Message(product[0], product[1], span.first, span.second, value)
                }
            }
            q += n
        }
        throw IllegalArgumentException("no data")
    }

    /** Which point of the grid at [q] is nearest, by its own projection. */
    private fun cell(b: ByteArray, q: Int, lat: Double, lon: Double): Int {
        val nx = int(b, q + 30)
        val ny = int(b, q + 34)
        require(nx in 1..4096 && ny in 1..4096)
        fun degrees(at: Int) = signed(b, q + at, 4) / 1e6
        val (x, y, scan) = when (short(b, q + 12)) {
            0 -> {
                val dx = Math.IEEEremainder(lon - degrees(50), 360.0) / degrees(63)
                Triple(dx, abs(lat - degrees(46)) / degrees(67) * if ((lat >= degrees(46)) == (u(b, q + 71) and 64 != 0)) 1 else -1, u(b, q + 71))
            }
            30 -> {
                val lad1 = Math.toRadians(degrees(65))
                val lad2 = Math.toRadians(degrees(69))
                val n = if (abs(lad1 - lad2) < 1e-9) sin(lad1)
                    else ln(cos(lad1) / cos(lad2)) / ln(tan(PI / 4 + lad2 / 2) / tan(PI / 4 + lad1 / 2))
                val f = cos(lad1) * tan(PI / 4 + lad1 / 2).pow(n) / n
                fun project(la: Double, lo: Double): Pair<Double, Double> {
                    val rho = 6371229.0 * f / tan(PI / 4 + Math.toRadians(la) / 2).pow(n)
                    val angle = n * Math.toRadians(Math.IEEEremainder(lo - degrees(51), 360.0))
                    return rho * sin(angle) to -rho * cos(angle)
                }
                val first = project(degrees(38), degrees(42))
                val here = project(lat, lon)
                Triple((here.first - first.first) / (signed(b, q + 55, 4) / 1e3), (here.second - first.second) / (signed(b, q + 59, 4) / 1e3), u(b, q + 64))
            }
            else -> throw IllegalArgumentException("grid ${short(b, q + 12)}")
        }
        require(scan == 64) { "scan $scan" }
        // Half a step outside is still the nearest point; further is a place the model leaves out.
        val i = x.roundToInt()
        val j = y.roundToInt()
        require(i in 0 until nx && j in 0 until ny) { "outside the model's area" }
        return j * nx + i
    }

    private fun u(b: ByteArray, i: Int) = b[i].toInt() and 255
    private fun short(b: ByteArray, i: Int) = u(b, i) * 256 + u(b, i + 1)
    private fun int(b: ByteArray, i: Int) = short(b, i) shl 16 or short(b, i + 2)
    private fun long(b: ByteArray, i: Int) = (int(b, i).toLong() shl 32) or (int(b, i + 4).toLong() and 0xFFFFFFFFL)
    /** GRIB's signed numbers: a sign bit and a size. */
    private fun signed(b: ByteArray, i: Int, n: Int): Int {
        val v = if (n == 2) short(b, i) else int(b, i)
        val sign = 1 shl (n * 8 - 1)
        return if (v and sign != 0) -(v and sign - 1) else v
    }
}

/** The messages that make up [field] at one hour, as one sample. */
internal fun pointSample(key: RunKey, lead: Int, bytes: ByteArray): PointSample {
    val at = key.run + lead * HOUR
    val all = PointGrib.read(bytes, key.lat, key.lon).filter { it.at == at }
    if (key.field == PointField.Wind) {
        fun part(n: Int) = requireNotNull(all.firstOrNull { it.category == 2 && it.number == n }) { "half a wind" }.value
        return PointSample(at, at, hypot(part(2), part(3)))
    }
    val from = when (key.field) {
        PointField.Rain -> at - HOUR
        PointField.Total -> key.run
        else -> at
    }
    val m = requireNotNull(all.firstOrNull { it.from == from }) {
        if (key.field == PointField.Rain) "no 1 h total" else "not in the file"
    }
    return PointSample(at, from, m.value)
}

/** Coroutines may hand on a copy of an exception, with the exception itself as its cause. */
private val Throwable.origin: Throwable get() = cause?.takeIf { it.javaClass == javaClass && it.message == message }?.origin ?: this

/** The server is there and turns requests away. */
private val IOException.busy get() = origin.cause?.message in listOf("HTTP 403", "HTTP 429", "HTTP 502", "HTTP 503", "HTTP 504")

/** Whoever asks next would only get the same. */
internal val IOException.lost get() = busy || origin.cause is IOException

/** Why nothing came, for a person: the network's fault and the server's are told apart. */
internal fun IOException.words(): String = origin.cause.let { of ->
    when {
        of == null -> message ?: "Not read"
        busy -> "NOAA server busy"
        of.message?.startsWith("HTTP ") == true -> "NOAA answered ${of.message}"
        else -> "No connection"
    }
}

/**
 * Reads runs, and keeps what it read. Everything that reads the same folder shares one of these
 * ([shared]), so an hour two of them want at once is asked for once. [get] answers a URL or throws; tests give it recordings.
 */
class PointRuns(
    private val dir: File,
    private val now: () -> Long = { System.currentTimeMillis() / 1000 },
    private val gapMs: Long = 550,
    private val get: (String) -> ByteArray = { Level3.get(it, maxBytes = 400_000) },
) {
    /** What a model's listings said, when, and whether all of them were asked. */
    private class Listed(val at: Long, val all: List<Cycle>, val whole: Boolean)
    private val listed = java.util.concurrent.ConcurrentHashMap<PointModel, Listed>()
    /** Each listing by its address, with when it was read: a further look back does not read the first again. */
    private val pages = java.util.concurrent.ConcurrentHashMap<String, Pair<Long, List<Cycle>>>()
    private val listing = PointModel.entries.associateWith { Mutex() }

    /** One line's requests take turns; what came of them is here for the next in turn. */
    private class Desk {
        val turn = Mutex()
        /** Each with when it was read. */
        val samples = java.util.concurrent.ConcurrentHashMap<Int, Pair<PointSample, Long>>()
        /** Hours the server did not have, by [mark]. */
        val absent = java.util.concurrent.ConcurrentHashMap<Int, Long>()
    }
    private val desks = object : LinkedHashMap<RunKey, Desk>(16, .75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<RunKey, Desk>) = size > MAX_FILES && !eldest.value.turn.isLocked
    }
    private fun desk(key: RunKey) = synchronized(desks) { desks.getOrPut(key) { Desk() } }

    private val marks = java.util.concurrent.atomic.AtomicLong()
    /** A moment in this reader's work, for the since of [load]. */
    fun mark() = marks.get()

    /** Requests made and bytes received since this was made. */
    @Volatile var requests = 0; private set
    @Volatile var bytes = 0L; private set

    /** At most about a hundred requests a minute, under what the server allows one address. */
    private suspend fun read(url: String): ByteArray {
        val clock = System.nanoTime() / 1_000_000
        val at = synchronized(PointRuns) { maxOf(clock, nextSlot).also { nextSlot = it + gapMs } }
        if (at > clock) delay(at - clock)
        synchronized(this) { requests++ }
        return runInterruptible(Dispatchers.IO) { get(url) }.also { synchronized(this) { bytes += it.size } }
    }

    /** The runs on the server, newest first; with [enough], only until one satisfies it. */
    suspend fun cycles(model: PointModel, force: Boolean = false, enough: ((Cycle) -> Boolean)? = null): List<Cycle> =
        listing.getValue(model).withLock { list(model, force, enough) }

    private suspend fun list(model: PointModel, force: Boolean, enough: ((Cycle) -> Boolean)?): List<Cycle> {
        listed[model]?.takeIf { !force && now() - it.at in 0..599 && (it.whole || enough != null && it.all.any(enough)) }
            ?.let { return it.all }
        val out = ArrayList<Cycle>()
        var failed: Exception? = null
        var whole = true
        for ((at, url) in model.listings(now())) {
            try {
                val page = pages[url]?.takeIf { !force && now() - it.first in 0..599 }
                    ?: (now() to model.parse(at, String(read(url), Charsets.ISO_8859_1))).also { pages[url] = it }
                pages.values.removeIf { now() - it.first !in 0..599 }
                out += page.second
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // A day or cycle that has not begun has no directory: NOMADS answers that with a 500.
                if (e.missing()) continue
                failed = e
                if (e.message != "HTTP 500") break
            }
            if (enough != null && out.any(enough)) { whole = false; break }
        }
        if (out.isEmpty() && failed != null) throw IOException(failed)
        if (out.isNotEmpty() && failed?.message in listOf(null, "HTTP 500")) listed[model] = Listed(now(), out, whole)
        return out
    }

    fun saved(key: RunKey): RunLine? = runCatching { File(dir, key.file).readText() }.getOrNull()
        ?.let(RunLine::parse)?.takeIf { it.key == key }

    /** Every complete line kept for this field and place, newest run first. */
    fun savedRuns(key: RunKey): List<RunLine> = dir.listFiles().orEmpty().filter { it.extension == "json" }
        .mapNotNull { runCatching { it.readText() }.getOrNull()?.let(RunLine::parse) }
        .filter { it.key.sameLine(key) && it.complete }.sortedByDescending { it.key.run }

    /** Kept together with what another reader of the same line has put there. */
    @Synchronized
    private fun save(mine: RunLine, keep: Set<RunKey>) {
        dir.mkdirs()
        val there = saved(mine.key)
        val samples = there?.samples.orEmpty() + mine.samples
        val line = if (there == null) mine else mine.copy(published = (there.published + mine.published).distinct().sorted(), samples = samples,
            missing = (there.missing + mine.missing) - samples.keys, read = maxOf(there.read, mine.read), part = mine.part && there.part)
        val file = File(dir, line.key.file)
        val part = File(dir, file.name + ".part")
        part.writeText(line.json())
        if (!part.renameTo(file)) part.delete()
        val spare = keep.map { it.file }.toSet() + file.name
        dir.listFiles().orEmpty().filter { it.name !in spare }.sortedByDescending { it.lastModified() }
            .drop(maxOf(0, MAX_FILES - spare.size)).forEach { it.delete() }
    }

    /**
     * Read [hours] of a run, [first] first, telling [progress] as they come. What was read before is
     * used again. It ends early, with what it has, when the network does; an hour the server lacks
     * is missing and asked for again next time, unless it was found missing after [since].
     */
    suspend fun load(key: RunKey, hours: List<Int>, first: Int, keep: Set<RunKey> = emptySet(),
        part: Boolean = false, since: Long = mark(), progress: suspend (RunLine) -> Unit = {}): RunLine {
        if (!key.model.covers(key.lat, key.lon)) throw IOException("Outside the ${key.model.label} area")
        val old = saved(key)
        var line = RunLine(key, (hours + old?.published.orEmpty()).distinct().sorted(), old?.samples.orEmpty(), read = old?.read ?: 0,
            part = part && old?.part != false)
        val wanted = line.published.filter { it !in line.samples && !(it == 0 && key.field.accumulates) }
            .sortedBy { if (it == first) -1 else it }
        if (key.field.accumulates && 0 in line.published) line = line.copy(published = line.published - 0)
        // A newly posted cycle may contain only analysis hour zero. There
        // is no accumulation yet, and a comparison needs a nonempty time span.
        if (line.published.isEmpty()) throw IOException("No forecast hours available yet")
        if (wanted.isEmpty()) return line
        progress(line)
        val desk = desk(key)
        var fails = 0
        var fresh = 0
        var failure: Exception? = null
        try {
            for (h in wanted) {
                try {
                    val (sample, at) = desk.turn.withLock {
                        // Another reader may have asked while this one waited its turn.
                        desk.samples[h] ?: run {
                            if ((desk.absent[h] ?: 0) > since) throw IOException("HTTP 404")
                            try { pointSample(key, h, read(key.model.url(key, h))) to now() } catch (e: Exception) {
                                if (e.missing()) desk.absent[h] = marks.incrementAndGet()
                                throw e
                            }.also { desk.samples[h] = it }
                        }
                    }
                    line = line.copy(samples = line.samples + (h to sample), missing = line.missing - h, read = maxOf(line.read, at))
                    fails = 0
                    if (++fresh % 8 == 0) save(line, keep)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: IllegalArgumentException) {
                    line = line.copy(missing = line.missing + (h to (e.message ?: "unreadable")))
                    if (e.message == "outside the model's area" || e.message == "too many points")
                        throw IOException("Outside the ${key.model.label} area")
                } catch (e: Exception) {
                    if (e.message == "too large") throw IOException("Outside the ${key.model.label} area")
                    if (e.missing()) line = line.copy(missing = line.missing + (h to "not published"))
                    else { failure = e; if (++fails >= 3) throw IOException("No connection", e) }
                }
                progress(line)
            }
        } finally {
            if (fresh > 0) save(line, keep)
        }
        if (line.samples.isEmpty() && line.settled) throw IOException("No values in this run")
        if (!line.settled) throw if (fresh == 0 && failure != null) IOException("No connection", failure) else IOException("Some hours did not arrive")
        return line
    }

    private fun Exception.missing() = message == "HTTP 404" || this is java.io.FileNotFoundException

    companion object {
        /** A two-day line is about 3 kB. */
        const val MAX_FILES = 24
        /** Shared, because the dashboard's reader and an open chart go to the same server. */
        private var nextSlot = 0L
        private val all = HashMap<String, PointRuns>()

        /** The one reader of the runs kept on this watch. */
        fun shared(c: android.content.Context): PointRuns = File(c.filesDir, "models").let { dir ->
            synchronized(all) { all.getOrPut(dir.path) { PointRuns(dir) } }
        }
    }
}
