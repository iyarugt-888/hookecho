package io.hookecho.HookEcho.wear

import org.json.JSONArray
import org.json.JSONObject
import java.time.Duration
import java.time.Instant
import java.time.OffsetDateTime
import java.util.Locale

/** One active NWS alert, as the watch and the car show it. */
data class Alert(
    val id: String,
    val event: String,
    val headline: String,
    val severity: String,
    val urgency: String,
    val area: String,
    val expires: Instant?,
    val description: String,
    val instruction: String,
    /** The warning's own polygon(s), `[lat, lon]` rings; empty for zone-based alerts. */
    val polygons: List<List<DoubleArray>> = emptyList(),
    /** Its VTEC lines, "/O.CON.KOUN.TO.W.0071.…/"; empty for a product that carries none. */
    val vtec: List<String> = emptyList(),
    /** The NWS's own damage tag: 0 none, 1 considerable, 2 destructive or catastrophic. */
    val threat: Int = 0,
    /** A message that calls the warning off. */
    val cancelled: Boolean = false,
) {
    /** The VTEC events still in force, "KOUN.TO.W.0071". */
    private val live: List<String> get() = vtec.map { it.trim('/').split('.') }
        .filter { it.size >= 6 && it[1] !in ENDED }.map { it.subList(2, 6).joinToString(".") }

    /** Called off or replaced, as its own text says. One that has run out says so by [expires]. */
    val ended: Boolean get() = cancelled || vtec.isNotEmpty() && live.isEmpty()

    /** One warning from issue to end: each update has a new [id] but the same VTEC event. */
    val key: String get() = live.firstOrNull() ?: id

    // DoubleArray compares by identity; alerts compare by what they say.
    override fun equals(other: Any?): Boolean = other is Alert && id == other.id && event == other.event &&
        headline == other.headline && expires == other.expires && polygons.size == other.polygons.size
    override fun hashCode(): Int = listOf(id, event, headline, expires).hashCode()

    private companion object {
        /**
         * VTEC actions after which an event is over. Not EXP: offices send "will expire at 6:45"
         * while the warning still has minutes to run, and it is in force until [expires].
         */
        val ENDED = setOf("CAN", "UPG")
    }
}

/**
 * NWS alerts from api.weather.gov (public, keyless): the ones in force at a point, and the ones in
 * a state, for drawing warning polygons on a map. Ranked most severe first: Extreme, Severe,
 * Moderate, Minor, then the rest; warnings before watches and advisories of the same severity;
 * sooner-ending first.
 */
object NwsAlerts {
    const val USER_AGENT = "HookEcho Wear OS and Android Auto (github.com/d4vid87/hookecho)"

    fun pointUrl(lat: Double, lon: Double) =
        "https://api.weather.gov/alerts/active?point=%.4f,%.4f".format(Locale.ROOT, lat, lon)

    fun areaUrl(state: String) = "https://api.weather.gov/alerts/active?area=${state.uppercase(Locale.ROOT)}"

    /** Parse a GeoJSON alert collection; junk gives an empty list, never a crash on a wrist or a dash. */
    fun parse(json: String): List<Alert> = parseResponse(json).orEmpty()

    /**
     * Keep a successful empty collection distinct from a broken or refused feed: null when an
     * entry could not be read and no warning in force was, since the unread one may be a warning.
     */
    fun parseResponse(json: String): List<Alert>? = runCatching {
        val features = JSONObject(json).getJSONArray("features")
        var malformed = false
        val valid = (0 until features.length()).mapNotNull { i ->
            val f = features.optJSONObject(i)
            val p = f?.optJSONObject("properties")
            if (p == null || p.str("event").isBlank()) {
                malformed = true
                return@mapNotNull null
            }
            if (p.optString("status", "Actual") != "Actual") return@mapNotNull null
            val event = p.getString("event")
            Alert(
                id = p.optString("id"),
                event = event,
                headline = p.str("headline"),
                severity = p.optString("severity", "Unknown"),
                urgency = p.optString("urgency", "Unknown"),
                area = p.str("areaDesc"),
                expires = (p.str("ends").ifBlank { p.str("expires") }).let(::instant),
                description = p.str("description"),
                instruction = p.str("instruction"),
                polygons = polygons(f.optJSONObject("geometry")),
                vtec = p.parameter("VTEC"),
                threat = listOf("tornadoDamageThreat", "thunderstormDamageThreat", "flashFloodDamageThreat").flatMap { p.parameter(it) }
                    .maxOfOrNull { THREATS[it.uppercase(Locale.ROOT)] ?: 0 } ?: 0,
                cancelled = p.optString("messageType") == "Cancel",
            )
        }
        if (malformed && valid.none { it.event.endsWith("Warning") && !it.ended && (it.expires ?: Instant.MAX) > Instant.now() }) null else rank(valid)
    }.getOrNull()

    /** GeoJSON Polygon / MultiPolygon outer rings as `[lat, lon]` points. */
    fun polygons(geometry: JSONObject?): List<List<DoubleArray>> {
        val g = geometry ?: return emptyList()
        val coords = g.optJSONArray("coordinates") ?: return emptyList()
        fun ring(a: JSONArray?): List<DoubleArray>? {
            a ?: return null
            val out = (0 until a.length()).mapNotNull { i ->
                val p = a.optJSONArray(i) ?: return@mapNotNull null
                if (p.length() < 2) null else doubleArrayOf(p.optDouble(1), p.optDouble(0))
            }.filter { !it[0].isNaN() && !it[1].isNaN() }
            return out.takeIf { it.size >= 3 }
        }
        return when (g.optString("type")) {
            "Polygon" -> listOfNotNull(ring(coords.optJSONArray(0)))
            "MultiPolygon" -> (0 until coords.length()).mapNotNull { ring(coords.optJSONArray(it)?.optJSONArray(0)) }
            else -> emptyList()
        }
    }

    fun rank(alerts: List<Alert>): List<Alert> = alerts.sortedWith(
        compareBy<Alert> { severityRank(it.severity) }
            .thenBy { kindRank(it.event) }
            .thenBy { it.expires ?: Instant.MAX },
    )

    fun severityRank(s: String) = when (s) {
        "Extreme" -> 0
        "Severe" -> 1
        "Moderate" -> 2
        "Minor" -> 3
        else -> 4
    }

    private fun kindRank(event: String) = when {
        event.endsWith("Warning") -> 0
        event.endsWith("Watch") -> 1
        else -> 2
    }

    /** "Ends in 25 min" style: how long is left, which needs no time zone. */
    fun remaining(expires: Instant?, now: Instant): String {
        if (expires == null) return "No end time given"
        val m = Duration.between(now, expires).toMinutes()
        return when {
            m < 0 -> "Expired"
            m < 60 -> "Ends in $m min"
            m < 48 * 60 -> "Ends in ${m / 60} h ${m % 60} min"
            else -> "Ends in ${m / (24 * 60)} days"
        }
    }

    /**
     * The outline colour of a warning on the map, ARGB, following the NWS's own map colours for
     * the warnings that matter most in a glance; everything else is a neutral grey.
     */
    fun color(event: String): Int = when (event) {
        "Tornado Warning" -> 0xFFFF0000.toInt()
        "Severe Thunderstorm Warning" -> 0xFFFFA500.toInt()
        "Flash Flood Warning" -> 0xFF8B0000.toInt()
        "Special Marine Warning" -> 0xFFFFA500.toInt()
        "Flood Warning" -> 0xFF00FF00.toInt()
        "Snow Squall Warning" -> 0xFFC71585.toInt()
        "Dust Storm Warning" -> 0xFFFFE4C4.toInt()
        "Extreme Wind Warning" -> 0xFFFF8C00.toInt()
        "Tornado Watch" -> 0xFFFFFF00.toInt()
        "Severe Thunderstorm Watch" -> 0xFFDB7093.toInt()
        else -> 0xFFC0C0C0.toInt()
    }

    /** Is the point inside any of the alert's polygons (ray casting, fine at warning scale)? */
    /**
     * Where to look at [alert]: the middle of its polygons' bounds, `[lat, lon]`; null for a
     * zone-based alert with no shape.
     */
    fun centre(alert: Alert): DoubleArray? {
        val pts = alert.polygons.flatten()
        if (pts.isEmpty()) return null
        val lat = (pts.minOf { it[0] } + pts.maxOf { it[0] }) / 2
        val lon = (pts.minOf { it[1] } + pts.maxOf { it[1] }) / 2
        return doubleArrayOf(lat, lon)
    }

    fun contains(alert: Alert, lat: Double, lon: Double): Boolean = alert.polygons.any { ring ->
        var inside = false
        var j = ring.size - 1
        for (i in ring.indices) {
            val (yi, xi) = ring[i][0] to ring[i][1]
            val (yj, xj) = ring[j][0] to ring[j][1]
            if ((yi > lat) != (yj > lat) && lon < (xj - xi) * (lat - yi) / (yj - yi) + xi) inside = !inside
            j = i
        }
        inside
    }

    /** Blocking fetch; null when offline or refused. */
    fun fetch(url: String): List<Alert>? = runCatching {
        parseResponse(String(Level3.get(url, USER_AGENT, "application/geo+json"), Charsets.UTF_8))
    }.getOrNull()

    private val THREATS = mapOf("CONSIDERABLE" to 1, "DESTRUCTIVE" to 2, "CATASTROPHIC" to 2)

    /** An alert parameter: always a list of strings, when it is there. */
    private fun JSONObject.parameter(k: String): List<String> =
        optJSONObject("parameters")?.optJSONArray(k)?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty()

    private fun JSONObject.str(k: String) = if (isNull(k)) "" else optString(k)

    private fun instant(s: String): Instant? =
        if (s.isBlank()) null else runCatching { OffsetDateTime.parse(s).toInstant() }.getOrNull()
}

/** Compass point from (lat1, lon1) to (lat2, lon2): N, NE, … NW. */
fun compass(lat1: Double, lon1: Double, lat2: Double, lon2: Double): String {
    val p1 = Math.toRadians(lat1)
    val p2 = Math.toRadians(lat2)
    val dl = Math.toRadians(lon2 - lon1)
    val y = Math.sin(dl) * Math.cos(p2)
    val x = Math.cos(p1) * Math.sin(p2) - Math.sin(p1) * Math.cos(p2) * Math.cos(dl)
    val deg = (Math.toDegrees(Math.atan2(y, x)) + 360.0) % 360.0
    return listOf("N", "NE", "E", "SE", "S", "SW", "W", "NW")[((deg + 22.5) / 45.0).toInt() % 8]
}
