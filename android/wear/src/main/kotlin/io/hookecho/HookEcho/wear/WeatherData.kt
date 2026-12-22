package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.Bitmap
import io.hookecho.HookEcho.PointLink
import java.io.DataInputStream
import java.io.File
import java.security.MessageDigest
import java.time.Instant
import java.util.Base64
import java.util.Locale
import java.util.zip.InflaterInputStream
import kotlin.math.abs
import kotlinx.coroutines.*
import org.json.JSONObject

internal fun stamp(sec: Long) = WatchTime.date(Instant.ofEpochSecond(sec))

internal fun decimal(x: Double) = if (x.isFinite()) String.format(Locale.US, "%.1f", x) else "—"

internal data class WeatherKey(
    val view: View,
    val site: String,
    val source: String,
    val field: String,
    val service: String = "map-frame",
    val run: Long = 0,
    val lead: Int = 0,
    val day: Int = 1,
    val size: Int = 256,
    val east: Int = 0,
    val north: Int = 0,
) {
    val accumulation get() = source == "mrms" && field in PointLink.accumulation
    val rainfall get() = source == "mrms" && field in PointLink.rain
    val storm get() = source == "storm"
    val satellite get() = source == "goes"
    val satelliteId get() = if (view.lon < -114.0) "goes18" else "goes19"
    val history get() = source == "mrms" || storm || satellite
    val observed get() = history || source == "l2"

    val span
        get() = 600.0 / MapMath.world(view.zoom)

    val step
        get() =
            when (source) {
                "goes" -> 5
                "storm", "mrms" -> if (accumulation) 60 else 2
                "hrrr15" -> 15
                "l2" -> 1
                else -> 60
            }

    val range
        get() =
            when (source) {
                "storm", "goes" -> -180..0
                "mrms" -> if (accumulation) -1440..0 else -180..0
                "hrrr15" -> 15..1080
                "nam-nest" -> 0..3600
                "rap" -> 0..(if (run / 3600 % 6 == 3L) 3060 else 1260)
                else -> 0..(if (run / 3600 % 6 == 0L) 2880 else 1080)
            }

    fun published(a: org.json.JSONArray?): List<Int>? {
        if (a == null) return null
        require(source == "hrrr" || source == "hrrr15")
        require(a.length() in 1..72)
        return List(a.length()) { a.getInt(it) }.also { leads ->
            require(leads.all { it in range && it % step == 0 } &&
                leads.zipWithNext().all { (a, b) -> a < b })
        }
    }

    fun move(n: Int, cuts: List<Int> = emptyList(), available: List<Int>? = null): WeatherKey {
        if (available != null) {
            val i = available.indexOf(lead)
            return if (i < 0) this else copy(lead = available[(i + n).coerceIn(available.indices)])
        }
        if (run == 0L) return this
        return if (source == "l2") {
            if (cuts.isEmpty()) this
            else copy(lead = cuts[(cuts.indexOf(lead) + n).coerceIn(cuts.indices)])
        } else copy(lead = (lead + n * step).coerceIn(range))
    }

    fun pinned(b: JSONObject): WeatherKey {
        if (run != 0L || service != "map-frame") return this
        val init = b.getLong("run")
        return when (source) {
            "storm", "goes", "mrms" -> copy(run = b.getLong("valid"))
            "l2" -> copy(run = init)
            else -> copy(run = init, lead = ((b.getLong("valid") - init) / 60).toInt())
        }
    }

    fun request() =
        JSONObject()
            .put("id", "w" + hashCode().toUInt().toString(16))
            .put("lat", view.lat)
            .put("lon", view.lon)
            .put("site", site)
            .put("field", field)
            .put("source", source)
            .put("run", run)
            .put("lead", lead)
            .put("size", size)
            .put("span", span)
            .put("day", day)
            .put("east", east)
            .put("north", north)

    fun matches(b: JSONObject, now: Long): Boolean =
        runCatching {
                val q = request()
                require(
                    b.getInt("v") == 1 && b.getBoolean("done") && b.getLong("now") in 1..now + 60
                )
                require(
                    listOf("id", "site", "source", "field", "lead", "day", "east", "north").all {
                        b.get(it).toString() == q.get(it).toString()
                    }
                )
                require(
                    b.getLong("requestedRun") == run &&
                        abs(b.getDouble("lat") - view.lat) < 1e-6 &&
                        abs(b.getDouble("lon") - view.lon) < 1e-6
                )
                if (service == "spc" || service == "wpc") {
                    val items = b.getJSONArray("items")
                    require(items.length() <= 20 && b.getInt("total") >= items.length())
                    for (i in 0 until items.length()) {
                        val f = items.getJSONObject(i)
                        require(
                            f.getDouble("km") in 0.0..500.0 && f.getString("title").isNotBlank()
                        )
                        val color = f.getJSONArray("color")
                        require((0..2).all { color.getInt(it) in 0..255 })
                        val rings = f.getJSONArray("rings")
                        require(rings.length() <= 16)
                        for (r in 0 until rings.length()) {
                            val ring = rings.getJSONArray(r)
                            require(ring.length() <= 100)
                            for (p in 0 until ring.length()) {
                                val pt = ring.getJSONArray(p)
                                require(
                                    pt.getInt(0) in -1800000..1800000 &&
                                        pt.getInt(1) in -900000..900000
                                )
                            }
                        }
                    }
                    return@runCatching true
                }
                if (service == "map-manifest")
                    return@runCatching if (source == "l2")
                        b.getLong("run") in 1..now + 60 && b.optJSONObject("cuts") != null
                    else {
                        val cycles = b.getJSONArray("cycles")
                        cycles.length() in 1..6 &&
                            (0 until cycles.length()).all {
                                val cycle = cycles.getJSONArray(it)
                                cycle.getLong(0) in 1..now + 60 && cycle.getInt(1) in 1..60 &&
                                    (cycle.length() < 3 || copy(run = cycle.getLong(0)).published(cycle.getJSONArray(2)) != null)
                            }
                    }
                val init = b.getLong("run")
                if (!history) require(init in 1..now + 60 && (run == 0L || init == run))
                if (service == "sounding")
                    return@runCatching b.getLong("valid") == init + lead * 3600 &&
                        b.optJSONObject("indices") != null &&
                        b.getJSONArray("levels").let { a ->
                            a.length() in 2..512 &&
                                (0 until a.length()).all {
                                    val l = a.getJSONArray(it)
                                    l.length() == 6 &&
                                        l.getDouble(0) in 0.01..1150.0 &&
                                        l.getDouble(1) in 0.0..100000.0
                                }
                        }
                if (source == "l2" && service == "map-probe")
                    return@runCatching b.getDouble("km").isFinite() && b.getDouble("az").isFinite()
                val valid = b.getLong("valid")
                when (source) {
                    "goes" -> {
                        require(PointLink.valid(q, service) && init == 0L && valid in 1..now + 60)
                        require(run == 0L || abs(valid - run - lead * 60L) <= 150)
                        require(b.getString("satellite") == satelliteId && b.getString("unit") == "°C")
                        if (service == "map-frame") require(b.getString("scale") == "linear" &&
                            abs(b.getDouble("min") + 93.15) < .001 && abs(b.getDouble("max") - 46.85) < .001)
                        else require(b.getDouble("value").isFinite())
                    }
                    "storm" -> {
                        val layer = stormLayers.getValue(field)
                        require(PointLink.valid(q, service) && init == 0L && valid in 1..now + 60)
                        require(run == 0L || abs(valid - run - lead * 60) <= 90)
                        require(b.getString("unit") == layer.unit)
                        if (service == "map-frame") {
                            require(b.getString("scale") == "linear")
                            require(abs(b.getDouble("min") - layer.low) < .001 &&
                                abs(b.getDouble("max") - layer.high) < .001)
                        } else if (!b.isNull("value")) {
                            val v = b.getDouble("value")
                            require(v.isFinite() && v >= 0 && (field != "lightning" || v == 1.0) &&
                                (field != "posh" || v <= 100))
                        }
                    }
                    "mrms" ->
                        require(
                            valid in 1..now + 60 &&
                                (run == 0L || abs(valid - run - lead * 60) <= 90)
                        )
                    "l2" -> require(valid == init)
                    else -> {
                        val pinned = pinned(b)
                        if (b.has("published")) require(pinned.lead in pinned.published(b.getJSONArray("published"))!!)
                        require(
                            pinned.lead in pinned.range &&
                                pinned.lead % step == 0 &&
                                valid == init + pinned.lead * 60
                        )
                    }
                }
                if (rainfall) {
                    require(b.getString("unit") == if (accumulation) "mm" else "mm/hr")
                    if (service == "map-frame") require(b.getString("scale") == "log" &&
                        b.getDouble("min") == 0.25 && b.getDouble("max") in 1.0..500.0)
                }
                if (service == "map-probe") return@runCatching b.has("value")
                if (field == "section")
                    return@runCatching b.getJSONArray("section").let { a ->
                        a.length() in 1..32 &&
                            (0 until a.length()).all { a.getJSONArray(it).length() == 97 }
                    }
                b.getString("projection") == "EPSG:3857" &&
                    b.getInt("size") == size &&
                    abs(b.getDouble("span") - span) < 1e-10 &&
                    b.getDouble("min") < b.getDouble("max")
            }
            .getOrDefault(false)
}

internal fun digest(data: ByteArray) =
    buildString(64) {
        val hex = "0123456789abcdef"
        for (byte in MessageDigest.getInstance("SHA-256").digest(data)) {
            val value = byte.toInt() and 255
            append(hex[value ushr 4])
            append(hex[value and 15])
        }
    }

internal fun unpack(b: JSONObject): Triple<IntArray, IntArray, ByteArray> {
    val n = b.getInt("size")
    require(n in setOf(192, 256, 384))
    val bytes = Base64.getDecoder().decode(b.getString("pixels"))
    require(bytes.size <= PointLink.MAX_FRAME && digest(bytes) == b.getString("sha"))
    DataInputStream(InflaterInputStream(bytes.inputStream())).use { stream ->
        val lut = IntArray(256) { Integer.rotateRight(stream.readInt(), 8) }
        val codes = ByteArray(n * n)
        stream.readFully(codes)
        require(stream.read() == -1 && lut[0] == 0)
        return Triple(lut, IntArray(codes.size) { lut[codes[it].toInt() and 255] }, codes)
    }
}

internal class WeatherResult(val key: WeatherKey, val body: JSONObject, val cached: Boolean) {
    val image: Bitmap?
    val palette: IntArray
    val indices: ByteArray
    val stormTarget: View?

    init {
        require(key.matches(body, Instant.now().epochSecond))
        if (key.service == "map-frame" && key.field != "section") {
            val (lut, colors, samples) = unpack(body)
            indices = samples
            stormTarget = key.stormTarget(samples)
            palette = lut
            image = Bitmap.createBitmap(colors, key.size, key.size, Bitmap.Config.ARGB_8888)
        } else {
            palette = IntArray(0)
            indices = ByteArray(0)
            stormTarget = null
            image = null
        }
    }
}

// Persist only context-checked replies. Cached latest requests are previews while refreshing.
internal suspend fun fetchWeather(
    context: Context,
    key: WeatherKey,
    loop: Boolean = false,
    status: (String?) -> Unit,
    show: (WeatherResult) -> Unit,
) {
    val request = key.request()
    if (!PointLink.valid(request, key.service)) {
        status("Unsupported selection")
        return
    }
    val dir = File(context.cacheDir, "weather-v1")
    fun path(k: WeatherKey) = File(dir, digest(k.toString().toByteArray()))
    val file = path(key)
    val saved =
        withContext(Dispatchers.IO) {
            runCatching {
                    require(file.length() in 1..PointLink.MAX_FRAME.toLong())
                    WeatherResult(key, JSONObject(file.readText()), true)
                }
                .getOrNull()
        }
    if (saved != null) {
        show(saved)
        if (key.run != 0L && key.service == "map-frame") {
            status(null)
            return
        }
    }
    PointClient.exchange(context, request.put("unmetered", loop), key.service, false, status) { body
        ->
        val result =
            withContext(Dispatchers.IO) {
                val decoded =
                    runCatching { WeatherResult(key, body, false) }.getOrNull()
                        ?: return@withContext null
                if (saved != null) {
                    val old = saved.body
                    if (
                        body.getLong("now") < old.getLong("now") ||
                            (key.source != "hrrr" && body.optLong("run") < old.optLong("run")) ||
                            (key.observed && body.optLong("valid") < old.optLong("valid"))
                    )
                        return@withContext null
                }
                ensureActive()
                runCatching {
                    dir.mkdirs()
                    fun store(destination: File, payload: JSONObject) {
                        val tmp = File.createTempFile("frame", ".tmp", dir)
                        tmp.writeText(payload.put("_watchZoom",key.view.zoom).toString())
                        tmp.renameTo(destination)
                    }
                    store(file, body)
                    // The auto-selected frame is also a valid pinned replay at its exact timestamp.
                    val pinned = key.pinned(body)
                    if (pinned != key) {
                        val copy =
                            JSONObject(body.toString())
                                .put("lead", pinned.lead)
                                .put("id", pinned.request().getString("id"))
                                .put("requestedRun", pinned.run)
                        if (pinned.matches(copy, Instant.now().epochSecond))
                            store(path(pinned), copy)
                    }
                    dir.listFiles()
                        ?.sortedByDescending { it.lastModified() }
                        ?.drop(40)
                        ?.forEach { it.delete() }
                }
                decoded
            }
        if (result != null) show(result)
        result != null
    }
}
