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

/** What a relayed mark is: the full app's three detectors, most serious first. */
enum class RelayKind { Tornado, Debris, Couplet }

/** One detection the phone found, as the watch draws and lists it. */
data class RelayMark(
    val kind: RelayKind,
    val lat: Double,
    val lon: Double,
    /** "Tornado likely", "Debris signature", "Couplet · cyclonic". */
    val title: String,
    /** "score 0.82 · TDS on 3 tilts", "Vrot 48 kt · confidence 0.7". */
    val detail: String,
    /** For a tornado ID verdict, its tier (0 possible … 3 confirmed); else -1. */
    val tier: Int = -1,
)

/** The latest relay from the phone: which radar and volume, and what its detectors found. */
data class Relayed(
    val site: String,
    val volumeTime: Instant?,
    val elevationDeg: Double?,
    val received: Instant,
    val marks: List<RelayMark>,
) {
    /**
     * Whether it still describes now: received within [STALE] and from a volume no older than
     * [STALE] plus a volume's length. A phone that closed HookEcho stops sending; the marks go.
     */
    fun fresh(now: Instant): Boolean =
        Duration.between(received, now) <= Relay.STALE &&
            (volumeTime == null || Duration.between(volumeTime, now) <= Relay.STALE.plusMinutes(10))

    /** The most serious mark: tornado verdicts by tier, then debris, then couplets. */
    val top: RelayMark? get() = marks.minWithOrNull(compareBy({ it.kind.ordinal }, { -it.tier }))
}

/**
 * The watch's half of the companion link: the phone's HookEcho (`WatchRelay.kt`, fed by the full
 * app's detectors) sends its detections over the Wearable Data Layer; [RelayListener] hands each
 * one here. Kept in a file so the tile and a reopened map have the latest, and in [latest] for a
 * map that is open now.
 */
object Relay {
    /** How long a relay stays on screen without a newer one. */
    val STALE: Duration = Duration.ofMinutes(15)

    private const val FILE = "relay.json"
    private val state = MutableStateFlow<Relayed?>(null)

    /** The latest relay received while this process runs (or loaded from the file). */
    val latest: StateFlow<Relayed?> get() = state

    private val TIERS = listOf("Tornado possible", "Tornado likely", "Tornado debris", "Tornado confirmed")

    /** Parse the phone's payload (format `v` 1, `crates/hookecho/src/app/local_api.rs`). */
    fun parse(json: String, received: Instant): Relayed? = runCatching {
        val o = JSONObject(json)
        if (o.optInt("v") != 1) return null
        val d = o.optJSONObject("detections") ?: JSONObject()
        val marks = ArrayList<RelayMark>()
        d.optJSONObject("tornado_id")?.optJSONArray("verdicts")?.forEachObject { t ->
            val tier = t.optString("tier")
            val reasons = t.optJSONArray("reasons")?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty()
            marks += RelayMark(
                RelayKind.Tornado, t.getDouble("lat"), t.getDouble("lon"),
                tier.ifEmpty { "Tornado ID" },
                (listOf("score %.2f".format(t.optDouble("score"))) + reasons.take(3)).joinToString(" · "),
                TIERS.indexOf(tier),
            )
        }
        d.optJSONArray("debris")?.forEachObject { h ->
            val parts = mutableListOf("confidence %.2f".format(h.optDouble("confidence")))
            if (h.has("tilts")) parts += "${h.optInt("tilts")} tilts"
            h.optDouble("rotation_kt").takeUnless { it.isNaN() }?.let { parts += "rotation %.0f kt".format(it) }
            marks += RelayMark(RelayKind.Debris, h.getDouble("lat"), h.getDouble("lon"), "Debris signature", parts.joinToString(" · "))
        }
        d.optJSONArray("rotation")?.forEachObject { c ->
            val sense = c.optString("sense").ifEmpty { "rotation" }
            marks += RelayMark(
                RelayKind.Couplet, c.getDouble("lat"), c.getDouble("lon"), "Couplet · $sense",
                "Vrot %.0f kt · confidence %.2f".format(c.optDouble("vrot_kt"), c.optDouble("confidence")),
            )
        }
        Relayed(
            site = o.optString("site"),
            volumeTime = o.optString("volume_time_utc").takeIf { it.isNotEmpty() && it != "null" }
                ?.let { runCatching { OffsetDateTime.parse(it).toInstant() }.getOrNull() },
            elevationDeg = o.optDouble("elevation_deg").takeUnless { it.isNaN() },
            received = received,
            marks = marks,
        )
    }.getOrNull()

    /** Keep a payload received now: parse, store, publish. Returns it, or null if unreadable. */
    fun accept(context: Context, json: String, received: Instant = Instant.now()): Relayed? {
        val r = parse(json, received) ?: return null
        runCatching {
            File(context.filesDir, FILE).writeText(JSONObject().put("received", received.epochSecond).put("json", json).toString())
        }
        state.value = r
        return r
    }

    /** The stored relay (for the tile, or a map opened after it arrived). */
    fun load(context: Context): Relayed? {
        state.value?.let { return it }
        val f = File(context.filesDir, FILE).takeIf { it.exists() } ?: return null
        val o = runCatching { JSONObject(f.readText()) }.getOrNull() ?: return null
        return parse(o.optString("json"), Instant.ofEpochSecond(o.optLong("received"))).also { state.value = it }
    }

    private inline fun JSONArray.forEachObject(f: (JSONObject) -> Unit) {
        for (i in 0 until length()) optJSONObject(i)?.let { runCatching { f(it) } }
    }
}

/** "Tornado likely 12 km SW": the tile's and a notification's one line about a mark. */
fun relayLine(m: RelayMark, lat: Double, lon: Double): String =
    "%s %.0f km %s".format(m.title.substringBefore(" · "), MapMath.km(lat, lon, m.lat, m.lon), compass(lat, lon, m.lat, m.lon))
