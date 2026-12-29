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
    /** "Likely tornado signature", "Debris signature", "Couplet · cyclonic". */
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
    /** What the phone shows: product short name ("REF"), map centre, and live or archive. */
    val phoneProduct: String? = null,
    val phoneCentre: DoubleArray? = null,
    val phoneLive: Boolean? = null,
) {
    /** "1 tornado marker · 1 debris · 2 couplets", or "no markers": never that all is clear. */
    val counts: String get() {
        val parts = listOfNotNull(
            marks.count { it.kind == RelayKind.Tornado }.takeIf { it > 0 }?.let { if (it == 1) "1 tornado marker" else "$it tornado markers" },
            marks.count { it.kind == RelayKind.Debris }.takeIf { it > 0 }?.let { "$it debris" },
            marks.count { it.kind == RelayKind.Couplet }.takeIf { it > 0 }?.let { if (it == 1) "1 couplet" else "$it couplets" },
        )
        return if (parts.isEmpty()) "no markers" else parts.joinToString(" · ")
    }

    /**
     * Whether it still describes now: received within [STALE] and from a volume no older than
     * [STALE] plus a volume's length. A phone that closed HookEcho stops sending; the marks go.
     */
    fun fresh(now: Instant): Boolean =
        phoneLive != false && received <= now.plusSeconds(60) &&
            (volumeTime == null || volumeTime <= now.plusSeconds(60)) &&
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

    /** The detector's own names for its tiers, as the phone sends them, and what the watch calls them. */
    private val TIERS = listOf(
        "Tornado possible" to "Possible tornado signature",
        "Tornado likely" to "Likely tornado signature",
        "Tornado debris" to "Possible debris signature",
        "Tornado confirmed" to "Signature near a tornado report",
    )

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
                TIERS.firstOrNull { it.first == tier }?.second ?: "Tornado signature",
                (listOf("score %.2f".format(t.optDouble("score"))) + reasons.take(3)).joinToString(" · "),
                TIERS.indexOfFirst { it.first == tier },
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
            phoneProduct = o.optJSONObject("view")?.optString("product")?.takeIf { it.isNotEmpty() },
            phoneCentre = o.optJSONObject("view")?.let { v ->
                val lat = v.optDouble("lat")
                val lon = v.optDouble("lon")
                if (lat.isNaN() || lon.isNaN()) null else doubleArrayOf(lat, lon)
            },
            phoneLive = o.optJSONObject("view")?.takeIf { it.has("live") }?.optBoolean("live"),
        )
    }.getOrNull()

    /** Keep a payload received now: parse, store, publish. Returns it, or null if unreadable. */
    @Synchronized
    fun accept(context: Context, json: String, received: Instant = Instant.now()): Relayed? {
        val r = parse(json, received) ?: return null
        val previous = load(context)
        if (previous != null && previous.received >= received) return null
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

    /**
     * Catch up from the Data Layer: the latest item the phone put is kept there, so a watch
     * whose listener missed it (asleep, just installed) has it at once. [done] gets the relay or
     * null (no phone, nothing sent yet), on the main thread.
     */
    fun pull(context: Context, done: (Relayed?) -> Unit = {}) {
        runCatching {
            com.google.android.gms.wearable.Wearable.getDataClient(context.applicationContext).dataItems
                .addOnSuccessListener { items ->
                    var got: Pair<Relayed, String>? = null
                    for (item in items) {
                        if (item.uri.path != RelayListener.PATH) continue
                        val map = com.google.android.gms.wearable.DataMapItem.fromDataItem(item).dataMap
                        val json = map.getString("json") ?: continue
                        val sent = map.getLong("sent").takeIf { it > 0 }?.let(Instant::ofEpochMilli) ?: continue
                        if (sent > Instant.now().plusSeconds(60)) continue
                        val r = parse(json, sent) ?: continue
                        if (got == null || r.received > got.first.received) got = r to json
                    }
                    items.release()
                    val current = state.value
                    if (got != null && (current == null || got.first.received > current.received)) {
                        accept(context, got.second, got.first.received)
                    }
                    done(state.value)
                }
                .addOnFailureListener { done(state.value) }
        }.onFailure { done(state.value) }
    }

    /**
     * Ask HookEcho on the phone to open [link] (`hookecho://goto/SITE,lon,lat,zoom`). [done] gets
     * how many phones it reached (0: none connected).
     */
    fun openOnPhone(context: Context, link: String, done: (Int) -> Unit) {
        runCatching {
            val app = context.applicationContext
            com.google.android.gms.wearable.Wearable.getNodeClient(app).connectedNodes
                .addOnSuccessListener { nodes ->
                    val client = com.google.android.gms.wearable.Wearable.getMessageClient(app)
                    val target = nodes.singleOrNull()
                    if (target == null) done(0)
                    else client.sendMessage(target.id, PATH_OPEN, link.toByteArray(Charsets.UTF_8))
                        .addOnCompleteListener { done(if (it.isSuccessful) 1 else 0) }
                }
                .addOnFailureListener { done(0) }
        }.onFailure { done(0) }
    }

    /** The phone's message path for "open this view" (`WatchRequests.kt` on the phone). */
    const val PATH_OPEN = "/hookecho/open"

    private inline fun JSONArray.forEachObject(f: (JSONObject) -> Unit) {
        for (i in 0 until length()) optJSONObject(i)?.let { runCatching { f(it) } }
    }
}

/** The phone's link to a view: `hookecho://goto/SITE,lon,lat,zoom` (the app's own format). */
fun gotoLink(site: String, lat: Double, lon: Double, zoom: Double): String =
    "hookecho://goto/%s,%.4f,%.4f,%.1f".format(java.util.Locale.ROOT, site, lon, lat, zoom)

/** "KTLX · REF 0.5° · live", "KTLX · VEL 1.3° · archive May 20 6:08 pm": what the phone shows. */
fun phoneShowsText(r: Relayed): String {
    val what = listOfNotNull(r.site.ifEmpty { null }, r.phoneProduct?.let { p -> p + (r.elevationDeg?.let { " %.1f°".format(java.util.Locale.ROOT, it) } ?: "") })
    val time = when (r.phoneLive) {
        true -> "live"
        false -> r.volumeTime?.let { "archive " + WatchTime.date(it) } ?: "archive"
        null -> null
    }
    return (what + listOfNotNull(time)).joinToString(" · ")
}

/**
 * The radar tile's two lines about a mark: "Experimental · KTLX 5:08 pm" over the mark. The scan's
 * own time, not an age: the words are kept in the snapshot and read later.
 */
fun relayTile(r: Relayed, m: RelayMark, lat: Double, lon: Double): String? = r.volumeTime?.let {
    "Experimental · ${r.site} ${WatchTime.time(it)}\n" + relayLine(m, lat, lon)
}

/** "Likely tornado signature 12 km SW": the tile's and a notification's one line about a mark. */
fun relayLine(m: RelayMark, lat: Double, lon: Double): String =
    "%s %.0f km %s".format(m.title.substringBefore(" · "), MapMath.km(lat, lon, m.lat, m.lon), compass(lat, lon, m.lat, m.lon))
