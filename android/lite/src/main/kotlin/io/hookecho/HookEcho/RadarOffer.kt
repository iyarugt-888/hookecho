package io.hookecho.HookEcho

import android.content.Context
import java.time.Instant
import org.json.JSONObject
import org.json.JSONArray
import io.hookecho.HookEcho.wear.StormCell
import io.hookecho.HookEcho.wear.TrackPoint

/** Small, explicitly accepted navigation offer. A volume timestamp never doubles as delivery time. */
data class RadarOffer(
    val site: String, val lat: Double, val lon: Double, val zoom: Double?,
    val product: String, val tilt: Int?, val archive: Long, val sent: Long, val gauge: String? = null,
    val storm: StormCell? = null,
) {
    fun json() = JSONObject().put("v", if (storm == null) 1 else 2).put("site", site).put("lat", lat).put("lon", lon)
        .put("zoom", zoom).put("product", product).put("tilt", tilt)
        .put("gauge", gauge).put("archive", archive).put("sent", sent)
        .apply {
            storm?.let { cell ->
                require(cell.lat == lat && cell.lon == lon)
                put("cell", cell.id).put("toward", cell.towardDeg).put("kt", cell.speedKt)
                put("track", JSONArray().apply {
                    for (p in cell.track) put(JSONArray().put(p.minutes).put(p.lat).put(p.lon))
                })
            }
        }.toString()

    fun link(moment: String? = product): String = buildString {
        append("hookecho://goto/$site,$lon,$lat,${zoom ?: 8.0}")
        if (archive > 0) append(",${Instant.ofEpochSecond(archive)}")
        if (gauge != null) append(",gauge:$gauge")
        if (moment in moments) {
            append(",$moment")
            if (tilt != null) append(",$tilt")
        }
    }

    companion object {
        const val PATH = "/hookecho/view/v1/offer"
        const val STATUS = "/hookecho/view/v1/status"
        val moments = listOf("REF", "VEL", "CC", "ZDR", "KDP", "SW", "PHI")
        fun parse(text: String?, now: Long = System.currentTimeMillis()): RadarOffer? = runCatching {
            require(text != null && text.length <= 1024)
            val o = JSONObject(text)
            val version = o.get("v")
            require(version == 1 || version == 2)
            require((version == 2) == o.has("cell"))
            val r = RadarOffer(o.getString("site"), o.getDouble("lat"), o.getDouble("lon"),
                if (o.has("zoom")) o.getDouble("zoom") else null, o.getString("product"),
                if (o.has("tilt")) o.getInt("tilt") else null, o.getLong("archive"), o.getLong("sent"),
                if (o.has("gauge")) o.getString("gauge") else null)
            require(r.gauge == null || r.gauge.matches(Regex("[A-Z0-9]{3,8}")))
            require(r.site.matches(Regex("[A-Z0-9]{4}")) && r.product in moments + listOf("HC","VIL","TOPS","1H","TOT"))
            require(r.lat in -85.0..85.0 && r.lon in -180.0..180.0 && (r.zoom == null || r.zoom in 5.0..17.0))
            require(r.tilt == null || r.tilt in 0..3)
            require(r.sent in (now - 600000)..(now + 30000))
            require(r.archive == 0L || r.archive in 946684800L..now / 1000)
            if (version == 1) return@runCatching r
            require(r.gauge == null && r.archive > 0 && r.archive <= r.sent / 1000)
            val id = o.getString("cell")
            require(id.matches(Regex("[A-Z0-9]{1,4}")))
            val bearing = o.opt("toward")?.let { (it as Number).toFloat() }
            val speed = o.opt("kt")?.let { (it as Number).toFloat() }
            require((bearing == null && speed == null) ||
                (bearing != null && bearing in 0f..360f && speed != null && speed in 0f..300f))
            val points = o.getJSONArray("track")
            require(points.length() <= 4)
            val track = List(points.length()) { i ->
                val point = points.getJSONArray(i)
                require(point.length() == 3)
                val t = point.get(0) as Int
                val lat = (point.get(1) as Number).toDouble()
                val lon = (point.get(2) as Number).toDouble()
                require(t in 15..60 && t % 15 == 0 && lat in -85.0..85.0 && lon in -180.0..180.0)
                TrackPoint(t, lat, lon)
            }
            require(track.zipWithNext().all { (a, b) -> a.minutes < b.minutes })
            r.copy(storm = StormCell(id, r.lat, r.lon, bearing, speed, track))
        }.getOrNull()

        fun fromRelay(text: String, sent: Long): RadarOffer? = runCatching {
            val o = JSONObject(text)
            require(o.getInt("v") == 1)
            val v = o.getJSONObject("view")
            val time = if (v.getBoolean("live")) 0L else Instant.parse(o.getString("volume_time_utc")).epochSecond
            val r = RadarOffer(o.getString("site"), v.getDouble("lat"), v.getDouble("lon"), null,
                v.getString("product"), null, time, sent)
            parse(r.json(), sent)
        }.getOrNull()

        fun prefs(c: Context) = c.getSharedPreferences("view-offer-v1", Context.MODE_PRIVATE)

        @Synchronized
        fun receive(c: Context, node: String, data: ByteArray): String {
            if (data.size > 1024) return "invalid"
            val r = parse(data.decodeToString()) ?: return "invalid"
            val store = prefs(c)
            val old = parse(store.getString("incoming", null))
            if (old != null && old.sent >= r.sent) return "superseded"
            return if (store.edit().putString("incoming", r.json()).putString("node", node).commit())
                "ready" else "failed"
        }
    }
}
