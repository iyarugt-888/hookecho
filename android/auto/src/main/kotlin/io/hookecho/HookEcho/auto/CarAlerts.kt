package io.hookecho.HookEcho.auto

import io.hookecho.HookEcho.wear.Level3
import org.json.JSONObject
import java.time.Duration
import java.time.Instant
import java.time.OffsetDateTime

/** One active NWS alert, as the car lists it. */
data class CarAlert(
    val id: String,
    val event: String,
    val headline: String,
    val severity: String,
    val urgency: String,
    val area: String,
    val expires: Instant?,
    val description: String,
    val instruction: String,
)

/**
 * NWS alerts for the car's position, from api.weather.gov (public, keyless). The car shows the
 * most severe first: Extreme, Severe, Moderate, Minor, then the rest, warnings before watches and
 * advisories of the same severity, sooner-expiring first.
 */
object CarAlerts {
    private const val USER_AGENT = "HookEcho Android Auto (github.com/d4vid87/hookecho)"

    fun url(lat: Double, lon: Double) =
        "https://api.weather.gov/alerts/active?point=%.4f,%.4f".format(java.util.Locale.ROOT, lat, lon)

    /** Parse a GeoJSON alert collection; junk gives an empty list, never a crash in the car. */
    fun parse(json: String): List<CarAlert> = runCatching {
        val features = JSONObject(json).optJSONArray("features") ?: return emptyList()
        (0 until features.length()).mapNotNull { i ->
            val p = features.optJSONObject(i)?.optJSONObject("properties") ?: return@mapNotNull null
            if (p.optString("status", "Actual") != "Actual") return@mapNotNull null
            val event = p.optString("event").ifBlank { return@mapNotNull null }
            CarAlert(
                id = p.optString("id"),
                event = event,
                headline = p.str("headline"),
                severity = p.optString("severity", "Unknown"),
                urgency = p.optString("urgency", "Unknown"),
                area = p.str("areaDesc"),
                expires = (p.str("ends").ifBlank { p.str("expires") }).let(::instant),
                description = p.str("description"),
                instruction = p.str("instruction"),
            )
        }.let(::rank)
    }.getOrDefault(emptyList())

    fun rank(alerts: List<CarAlert>): List<CarAlert> = alerts.sortedWith(
        compareBy<CarAlert> { severityRank(it.severity) }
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

    /** "until 6:30 PM" style text is locale work; the car shows how long is left instead. */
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

    /** Blocking fetch; null when offline or refused. */
    fun fetch(lat: Double, lon: Double): List<CarAlert>? = runCatching {
        parse(String(Level3.get(url(lat, lon), USER_AGENT, "application/geo+json"), Charsets.UTF_8))
    }.getOrNull()

    private fun JSONObject.str(k: String) = if (isNull(k)) "" else optString(k)

    private fun instant(s: String): Instant? =
        if (s.isBlank()) null else runCatching { OffsetDateTime.parse(s).toInstant() }.getOrNull()
}
