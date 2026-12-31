package io.hookecho.HookEcho

import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.util.Locale
import java.util.UUID

/**
 * The watched-points alert lookup, shared by the background service and the home-screen widget.
 *
 * Kotlin-only and stateless on purpose: `api.weather.gov/alerts/active?point=` answers "what is
 * warned here" with no geometry work, and the watch list is read from the same `settings.json` the
 * Rust app writes — a shared file rather than an IPC channel, since neither caller can assume the
 * app is running.
 */
object Nws {
    const val TIER_WATCH = 1
    const val TIER_WARNING = 2
    const val TIER_EMERGENCY = 3
    private const val USER_AGENT = "hookecho (github.com/d4vid87/hookecho)"

    /**
     * A watched place: [lat]/[lon] is where a notification flies the camera, [samples] is every
     * point asked about. A marker with a watch radius contributes its rim as well as its centre,
     * and a drawn zone contributes its vertices, so a warning that stops down the road is still
     * a warning here.
     */
    data class Watch(
        val name: String,
        val lat: Double,
        val lon: Double,
        val samples: List<DoubleArray>,
        /** A saved place's watch radius; 0 for a drawn zone or a place without one. */
        val radiusMi: Double = 0.0,
        /** A drawn zone's ring, `[lat, lon]`; empty for a saved place. */
        val ring: List<DoubleArray> = emptyList(),
    ) {
        /**
         * The place's geometry as text. Moving a marker, changing its radius or redrawing a zone
         * makes it a different place; renaming it does not.
         */
        val key: String = if (ring.isEmpty()) {
            "p%.4f,%.4f,%.2f".format(Locale.US, lat, lon, radiusMi)
        } else {
            "z" + ring.joinToString(";") { "%.4f,%.4f".format(Locale.US, it[0], it[1]) }.let {
                // A drawn zone can have hundreds of vertices; the hash is all a key needs.
                UUID.nameUUIDFromBytes(it.toByteArray()).toString()
            }
        }
    }

    data class Alert(
        val id: String,
        val event: String,
        val headline: String,
        val tier: Int,
        val cancelled: Boolean = false,
        /** IDs of the earlier messages this one updates or cancels. */
        val replaces: List<String> = emptyList(),
        /** CAP message expiry, independent of the estimated end of the weather event. */
        val expiresAt: Long? = null,
        /** The office has said it ends at [expiresAt]: past that it is over, not an answer gone old. */
        val runsOut: Boolean = false,
        /** The VTEC event the message belongs to (`KOUN.TO.W.0012`), the same across its updates. */
        val track: String? = null,
    ) {
        fun expiredAt(now: Long) = !cancelled && expiresAt != null && expiresAt <= now
    }

    /** An alert that carries its own polygon (outer rings, `[lat, lon]` vertices). */
    data class PolyAlert(val alert: Alert, val rings: List<List<DoubleArray>>)

    /**
     * Is the phone inside the user's quiet-hours window? Same `settings.json` fields, and the
     * same reading as the desktop: start == end is no window rather than all day, and a window
     * whose end is before its start wraps midnight.
     *
     * The escalated tier is not filtered here — callers let it through regardless, which is the
     * point of the tier.
     */
    fun inQuietHours(filesDir: File, hour: Int): Boolean {
        val f = File(filesDir, "config/settings.json")
        if (!f.exists()) return false
        val root = runCatching { JSONObject(f.readText()) }.getOrNull() ?: return false
        if (!root.optBoolean("quiet_hours", false)) return false
        val s = Math.floorMod(root.optInt("quiet_start_hour", 22), 24)
        val e = Math.floorMod(root.optInt("quiet_end_hour", 7), 24)
        val h = Math.floorMod(hour, 24)
        return when {
            s == e -> false
            s < e -> h in s until e
            else -> h >= s || h < e
        }
    }

    /** Rim points around a marker, so `?point=` sees a warning that only reaches the radius. */
    private const val RIM_POINTS = 6

    /** Vertices sampled per drawn zone, evenly spaced around its ring. */
    private const val ZONE_POINTS = 8

    /** Ceiling on `?point=` requests per pass; api.weather.gov is not ours to hammer. */
    private const val SAMPLE_CAP = 40

    /**
     * Saved markers and drawn zones from settings.json — the same file the Rust app reads and
     * writes (`markers[].name/lat/lon/alert_radius_mi`, `alert_polygons[].name/ring`).
     *
     * These samples are for `?point=`, which resolves zone-only alerts (null geometry) on the
     * server. Alerts that carry a polygon are also tested against each place's whole watch circle
     * or zone ([parsePolygons], [covers]), so a narrow warning between two samples is still
     * caught (1010.md V2).
     */
    fun watched(filesDir: File): List<Watch> {
        val f = File(filesDir, "config/settings.json")
        if (!f.exists()) return emptyList()
        val root = JSONObject(f.readText())
        val out = ArrayList<Watch>()

        val markers = root.optJSONArray("markers")
        for (i in 0 until (markers?.length() ?: 0)) {
            val m = markers?.optJSONObject(i) ?: continue
            val lat = m.optDouble("lat")
            val lon = m.optDouble("lon")
            if (!lat.isFinite() || !lon.isFinite()) continue
            val radiusMi = m.optDouble("alert_radius_mi", 0.0).let { if (it.isFinite()) it else 0.0 }
            val samples = ArrayList<DoubleArray>()
            samples.add(doubleArrayOf(lat, lon))
            if (radiusMi > 0.0) {
                for (k in 0 until RIM_POINTS) samples.add(offset(lat, lon, radiusMi, k * 360.0 / RIM_POINTS))
            }
            out.add(Watch(m.optString("name", "Saved location"), lat, lon, samples, radiusMi = radiusMi))
        }

        val zones = root.optJSONArray("alert_polygons")
        for (i in 0 until (zones?.length() ?: 0)) {
            val z = zones?.optJSONObject(i) ?: continue
            val ring = z.optJSONArray("ring") ?: continue
            val pts = (0 until ring.length()).mapNotNull { k ->
                val p = ring.optJSONArray(k) ?: return@mapNotNull null
                val lon = p.optDouble(0)
                val lat = p.optDouble(1)
                if (lat.isFinite() && lon.isFinite()) doubleArrayOf(lat, lon) else null
            }
            if (pts.isEmpty()) continue
            val lat = pts.sumOf { it[0] } / pts.size
            val lon = pts.sumOf { it[1] } / pts.size
            val step = maxOf(1, pts.size / ZONE_POINTS)
            val samples = ArrayList<DoubleArray>()
            samples.add(doubleArrayOf(lat, lon))
            for (k in pts.indices step step) samples.add(pts[k])
            out.add(Watch(z.optString("name", "Watch zone"), lat, lon, samples, ring = pts))
        }

        // Trim from the back so early markers keep their rim rather than every place losing it.
        var budget = SAMPLE_CAP
        return out.map { w ->
            val take = w.samples.take(maxOf(1, minOf(w.samples.size, budget)))
            budget -= take.size
            w.copy(samples = take)
        }
    }

    /** Destination point `distMi` from (`lat`,`lon`) on `bearingDeg`, spherical earth. */
    private fun offset(lat: Double, lon: Double, distMi: Double, bearingDeg: Double): DoubleArray {
        val ang = distMi / 3958.8
        val br = Math.toRadians(bearingDeg)
        val la = Math.toRadians(lat)
        val lo = Math.toRadians(lon)
        val la2 = Math.asin(Math.sin(la) * Math.cos(ang) + Math.cos(la) * Math.sin(ang) * Math.cos(br))
        val lo2 = lo + Math.atan2(
            Math.sin(br) * Math.sin(ang) * Math.cos(la),
            Math.cos(ang) - Math.sin(la) * Math.sin(la2),
        )
        return doubleArrayOf(Math.toDegrees(la2), Math.toDegrees(lo2))
    }

    /**
     * Whether [w] touches a warning polygon [ring]: a drawn zone by overlap, a saved place by its
     * watch circle (or the point itself without a radius).
     */
    fun covers(w: Watch, ring: List<DoubleArray>): Boolean =
        if (w.ring.size >= 3) {
            Geo.polygonsTouch(w.ring, ring)
        } else {
            Geo.circleTouches(w.lat, w.lon, w.radiusMi, ring)
        }

    /** One HTTP GET. Throws [HttpStatus] for an answer that is not 200, or an [IOException]. */
    fun interface Http {
        fun get(url: String, withinMs: Long): String
    }

    class HttpStatus(val code: Int) : IOException("HTTP $code")

    /**
     * The state each watched point is in (`OK`), from `api.weather.gov/points`, cached by place in
     * `alert_states.txt` so it is asked once.
     */
    class StateCache(private val file: File?) {
        private val known: HashMap<String, String> = runCatching {
            file!!.readLines().mapNotNull { l -> l.split('\t').takeIf { it.size == 2 } }
                .associateTo(HashMap()) { it[0] to it[1] }
        }.getOrDefault(HashMap())

        private fun key(lat: Double, lon: Double) = "%.2f,%.2f".format(Locale.US, lat, lon)

        fun get(lat: Double, lon: Double): String? = known[key(lat, lon)]

        fun put(lat: Double, lon: Double, state: String) {
            if (known.put(key(lat, lon), state) == null) {
                runCatching { file?.appendText("${key(lat, lon)}\t$state\n") }
            }
        }

        /** Rim points outside the service's area, remembered only while the process lives. */
        fun missed(lat: Double, lon: Double) = synchronized(misses) { key(lat, lon) in misses }
        fun miss(lat: Double, lon: Double) = synchronized(misses) { misses.add(key(lat, lon)) }

        private companion object {
            val misses = HashSet<String>()
        }
    }

    fun placeUrl(lat: Double, lon: Double) =
        "https://api.weather.gov/points/%.4f,%.4f".format(Locale.US, lat, lon)

    fun areaUrl(states: Collection<String>) =
        "https://api.weather.gov/alerts/active?area=" + states.sorted().joinToString(",")

    fun pointUrl(lat: Double, lon: Double) =
        "https://api.weather.gov/alerts/active?point=%.4f,%.4f".format(Locale.US, lat, lon)

    /** The state in a `/points` answer; null offshore or outside the U.S. */
    fun parseState(body: String): String? = JSONObject(body).optJSONObject("properties")
        ?.optJSONObject("relativeLocation")?.optJSONObject("properties")?.optString("state")
        ?.takeIf { it.length == 2 }

    /**
     * The alerts in an `/alerts/active` answer that carry a polygon, with their rings
     * (1010.md V2). Alerts that only name zones (null geometry) are resolved by the server for
     * `?point=` and by [parseAlerts].
     */
    fun parsePolygons(body: String): List<PolyAlert> = features(body).mapNotNull { f ->
        val rings = ringsOf(f.optJSONObject("geometry"))
        if (rings.isEmpty()) null else alertOf(f)?.let { PolyAlert(it, rings) }
    }

    /** Every alert in an `/alerts/active` answer that is a warning, watch or emergency. */
    fun parseAlerts(body: String): List<Alert> = features(body).mapNotNull(::alertOf)

    /** Whether every entry in an alert list could be read. One that could not may be a warning. */
    fun complete(body: String): Boolean {
        val a = JSONObject(body).getJSONArray("features")
        return (0 until a.length()).all { i ->
            a.optJSONObject(i)?.optJSONObject("properties")?.let { !it.isNull("event") && it.optString("event").isNotBlank() } == true
        }
    }

    /** Throws when [body] is not an alert list: a login page is not "no alerts". */
    private fun features(body: String): List<JSONObject> {
        val a = JSONObject(body).getJSONArray("features")
        return (0 until a.length()).mapNotNull { a.optJSONObject(it) }
    }

    private fun alertOf(f: JSONObject): Alert? {
        val p = f.optJSONObject("properties") ?: return null
        // The feed carries tests and exercises next to the real thing.
        if (p.optString("status", "Actual") != "Actual") return null
        val event = p.optString("event")
        val tier = tierOf(p, event)
        if (tier == 0) return null
        val refs = p.optJSONArray("references")
        // Missing or malformed metadata must not suppress a real warning.
        val expires = p.optString("expires").takeIf { it.isNotBlank() && it != "null" }?.let {
            runCatching { java.time.OffsetDateTime.parse(it).toInstant().toEpochMilli() }.getOrNull()
        }
        val end = runsOut(p)
        return Alert(
            id = p.optString("id").ifEmpty { event + p.optString("sent") },
            event = event,
            // The service sends a literal null for some alerts, which optString spells out.
            headline = if (p.isNull("headline")) event else p.optString("headline"),
            tier = tier,
            cancelled = p.optString("messageType") == "Cancel" || over(p),
            expiresAt = listOfNotNull(expires, end).minOrNull(),
            replaces = (0 until (refs?.length() ?: 0)).mapNotNull {
                refs?.optJSONObject(it)?.optString("identifier")?.takeIf { id -> id.isNotEmpty() }
            },
            // A message that runs out before its event says nothing of the time between.
            runsOut = end != null && (expires == null || end <= expires),
            track = trackOf(p),
        )
    }

    /** The fields of the message's VTEC lines: class, action, office, phenomenon, significance, number. */
    private fun vtec(p: JSONObject): List<List<String>> {
        val a = p.optJSONObject("parameters")?.optJSONArray("VTEC") ?: return emptyList()
        return (0 until a.length()).map { a.optString(it).trim('/').split('.') }.filter { it.size >= 6 }
    }

    /** VTEC actions after which an event is over. Not EXP, which offices send while it still has minutes to run. */
    private val ENDED = setOf("CAN", "UPG")
    private val VTEC_TIME = java.time.format.DateTimeFormatter.ofPattern("yyMMdd'T'HHmm'Z'", java.util.Locale.ROOT)

    /**
     * When the last event of an expiring message ends, by its VTEC line. The message itself can
     * stay listed for hours after that. Null when another event goes on or an end is not given.
     */
    private fun runsOut(p: JSONObject): Long? {
        val lines = vtec(p).filter { it[1] !in ENDED }
        if (lines.isEmpty() || lines.any { it[1] != "EXP" }) return null
        val ends = lines.map { l ->
            runCatching {
                java.time.LocalDateTime.parse(l[6].substringAfter('-'), VTEC_TIME).toInstant(java.time.ZoneOffset.UTC).toEpochMilli()
            }.getOrNull() ?: return null
        }
        return ends.max()
    }

    /** Every event the message names is over, whatever its type says. */
    private fun over(p: JSONObject) = vtec(p).let { v -> v.isNotEmpty() && v.all { it[1] in ENDED } }

    /** The event the message belongs to, the same key the watch uses (`Alert.key` in `:lite`). */
    private fun trackOf(p: JSONObject): String? {
        val lines = vtec(p)
        // An upgrade also names the event it closes; the one that goes on is the message's own.
        return (lines.firstOrNull { it[1] !in ENDED } ?: lines.firstOrNull())?.subList(2, 6)?.joinToString(".")
    }

    /** The outer rings of a GeoJSON Polygon or MultiPolygon, as `[lat, lon]` vertices. */
    private fun ringsOf(geometry: JSONObject?): List<List<DoubleArray>> {
        if (geometry == null) return emptyList()
        val coords = geometry.optJSONArray("coordinates") ?: return emptyList()
        val polygons = when (geometry.optString("type")) {
            "Polygon" -> listOf(coords)
            "MultiPolygon" -> (0 until coords.length()).mapNotNull { coords.optJSONArray(it) }
            else -> return emptyList()
        }
        return polygons.mapNotNull { poly ->
            val outer = poly.optJSONArray(0) ?: return@mapNotNull null
            (0 until outer.length()).mapNotNull { k ->
                val pt = outer.optJSONArray(k) ?: return@mapNotNull null
                val lon = pt.optDouble(0)
                val lat = pt.optDouble(1)
                if (lat.isFinite() && lon.isFinite()) doubleArrayOf(lat, lon) else null
            }.takeIf { it.size >= 3 }
        }
    }

    /** A GET to api.weather.gov that gives up, body included, after about [withinMs]. */
    fun get(url: String, withinMs: Long): String {
        val stopAt = System.nanoTime() + withinMs * 1_000_000
        val step = withinMs.coerceIn(1_000, 15_000).toInt()
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            setRequestProperty("User-Agent", USER_AGENT)
            setRequestProperty("Accept", "application/geo+json")
            connectTimeout = step
            readTimeout = step
        }
        return try {
            if (conn.responseCode != 200) throw HttpStatus(conn.responseCode)
            conn.inputStream.use { input ->
                val out = java.io.ByteArrayOutputStream()
                val buf = ByteArray(16_384)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    // The read timeout restarts with every byte, so a trickle needs its own limit.
                    if (System.nanoTime() > stopAt) throw IOException("too slow")
                }
                out.toString("UTF-8")
            }
        } finally {
            conn.disconnect()
        }
    }

    /** The service's answer for a point. Throws when there is none. */
    fun answerAt(lat: Double, lon: Double): String = get(pointUrl(lat, lon), 30_000)

    /**
     * Escalation tier from the alert's own tags and words. The top tier is what quiet hours let
     * through, so it is the desktop's (`wxdata::alerts::escalation` of 2 and up): emergencies,
     * PDS, destructive thunderstorms and observed tornadoes.
     */
    private fun tierOf(p: JSONObject, event: String): Int {
        fun tag(name: String) = p.optJSONObject("parameters")?.optJSONArray(name)
            ?.optString(0).orEmpty().uppercase()
        val threat = tag("tornadoDamageThreat")
        val text = (p.optString("description") + " " + p.optString("headline")).uppercase()
        return when {
            threat == "CATASTROPHIC" || text.contains("TORNADO EMERGENCY") -> TIER_EMERGENCY
            threat == "CONSIDERABLE" -> TIER_EMERGENCY
            event.endsWith("Warning") -> if (
                tag("thunderstormDamageThreat") == "DESTRUCTIVE" || tag("flashFloodDamageThreat") == "CATASTROPHIC" ||
                tag("tornadoDetection") == "OBSERVED" || text.contains("FLASH FLOOD EMERGENCY") ||
                text.contains("PARTICULARLY DANGEROUS SITUATION")
            ) TIER_EMERGENCY else TIER_WARNING
            event.endsWith("Watch") -> TIER_WATCH
            else -> 0
        }
    }
}
