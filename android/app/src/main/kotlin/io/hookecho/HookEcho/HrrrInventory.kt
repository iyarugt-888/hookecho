package io.hookecho.HookEcho

import java.net.URL
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import org.json.JSONArray
import org.json.JSONObject

/** NOAA publishes one GRIB and one byte-range index per hour, sometimes out of order.
 * Called under PointWorker's native permit. Never infer completeness from cycle age. */
internal object HrrrInventory {
    private val date = DateTimeFormatter.ofPattern("yyyyMMdd", java.util.Locale.US).withZone(ZoneOffset.UTC)
    private val cache = linkedMapOf<String, Pair<Long, List<Int>>>()

    fun prefix(run: Long, quarter: Boolean): String {
        val hour = (run / 3600 % 24).toString().padStart(2, '0')
        val product = if (quarter) "wrfsubhf" else "wrfsfcf"
        return "hrrr.${date.format(Instant.ofEpochSecond(run))}/conus/hrrr.t${hour}z.$product"
    }

    fun parse(xml: String, run: Long, quarter: Boolean): List<Int> {
        require(xml.contains("</ListBucketResult>") && !xml.contains("<IsTruncated>true"))
        val keys = Regex("<Key>([^<]+)</Key>").findAll(xml).map { it.groupValues[1] }.toSet()
        val prefix = prefix(run, quarter)
        val last = if (!quarter && run % 21600L == 0L) 48 else 18
        return (0..last).flatMap { hour ->
            val file = prefix + hour.toString().padStart(2, '0') + ".grib2"
            when {
                file !in keys || "$file.idx" !in keys -> emptyList()
                !quarter -> listOf(hour * 60)
                hour == 0 -> emptyList()
                else -> (3 downTo 0).map { hour * 60 - it * 15 }
            }
        }
    }

    private fun published(run: Long, quarter: Boolean, now: Long): List<Int> {
        val prefix = prefix(run, quarter)
        cache[prefix]?.let { (at, leads) ->
            if (now - at in 0L..59L) return leads
        }
        val connection = URL("https://noaa-hrrr-bdp-pds.s3.amazonaws.com/?list-type=2&prefix=$prefix").openConnection()
        connection.connectTimeout = 3000
        connection.readTimeout = 4000
        val xml = connection.getInputStream().bufferedReader().use { it.readText() }
        return parse(xml, run, quarter).also {
            cache[prefix] = now to it
            if (cache.size > 24) cache.remove(cache.keys.first())
        }
    }

    fun candidates(now: Long, quarter: Boolean): List<Long> {
        val hour = now - now % 3600
        val extended = hour - hour % 21600
        val hourly = (0..5).map { hour - it * 3600 }
        return if (quarter) hourly else (listOf(extended, extended - 21600) + hourly).distinct().take(6)
    }

    // Prefer a complete extended cycle over a newer one still filling in. Leave the
    // partial cycle in the picker and as fallback when the previous one is unavailable.
    fun prioritize(runs: List<Long>, lookup: (Long) -> List<Int>?): List<Long> {
        val first = runs.first()
        val previous = runs[1]
        return if (lookup(first)?.size != 49 && lookup(previous)?.size == 49)
            listOf(previous, first) + runs.drop(2)
        else runs
    }

    fun execute(point: JSONObject, stopped: () -> Boolean, native: (JSONObject) -> JSONObject): JSONObject {
        val source = point.optString("source")
        val service = point.optString("service")
        if (source !in listOf("hrrr", "hrrr15") || service !in listOf("map-frame", "map-manifest"))
            return native(point)
        val now = Instant.now().epochSecond
        val quarter = source == "hrrr15"
        val manifest = service == "map-manifest"
        val init = point.getLong("run")
        val runs = if (init > 0) listOf(init) else candidates(now, quarter)
        val cycles = JSONArray()
        var listed = false
        val checked = mutableMapOf<Long, List<Int>?>()
        fun lookup(run: Long): List<Int>? {
            check(!stopped())
            if (run !in checked) checked[run] = runCatching { published(run, quarter, now) }.getOrNull()
            return checked[run]
        }
        val ordered = if (init == 0L && !quarter) prioritize(runs, ::lookup) else runs
        for (run in ordered) {
            val leads = lookup(run) ?: continue
            listed = true
            if (leads.isEmpty()) continue
            if (manifest) {
                cycles.put(JSONArray().put(run).put(maxOf(1, (leads.last() + 59) / 60)).put(JSONArray(leads)))
                continue
            }
            val step = if (quarter) 15 else 60
            val lead = if (init > 0) point.getInt("lead")
                else maxOf(if (quarter) 15 else 0, ((now - run + step * 30) / (step * 60)).toInt() * step)
            if (lead !in leads) continue
            check(!stopped())
            val pinned = JSONObject(point.toString()).put("run", run).put("lead", lead)
            val frame = runCatching { native(pinned) }.getOrNull() ?: continue
            if (frame.optLong("run") != run || frame.optLong("valid") != run + lead * 60) continue
            return frame.put("requestedRun", init).put("lead", point.getInt("lead"))
                .put("published", JSONArray(leads))
        }
        if (manifest && cycles.length() > 0)
            return JSONObject(point.toString()).removeToken().put("cycles", cycles).put("requestedRun", init)
                .put("now", now).put("v", 1).put("done", true)
        check(!listed) { "No published HRRR files for selection" }
        // A listing outage must not disable explicit, previously verified pinned frames.
        check(!stopped())
        check(!manifest) { "HRRR inventory unavailable" }
        val result = native(point)
        if (!manifest && result.has("valid") && result.has("run")) {
            result.put("published", JSONArray().put((result.getLong("valid") - result.getLong("run")) / 60))
        }
        return result
    }

    private fun JSONObject.removeToken() = apply { remove("token") }
}
