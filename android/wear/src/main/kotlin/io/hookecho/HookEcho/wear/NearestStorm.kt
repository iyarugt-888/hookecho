package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.time.Instant
import java.time.ZoneId
import kotlin.math.roundToInt

internal data class StormSpot(val id: String, val lat: Double, val lon: Double)

/** One radar's tracked cells at one scan. An empty list means the radar reported none. */
internal data class StormTable(
    val site: String,
    val lat: Double,
    val lon: Double,
    val scan: Instant,
    val cells: List<StormSpot>,
) {
    fun json(): String = JSONObject().put("v", 1)
        .put("site", site).put("lat", lat).put("lon", lon).put("scan", scan.epochSecond)
        .put("cells", JSONArray().also { rows ->
            for (c in cells) rows.put(JSONObject().put("id", c.id).put("lat", c.lat).put("lon", c.lon))
        }).toString()

    companion object {
        fun of(site: Site, sc: StormCells): StormTable? = sc.time?.let { scan ->
            StormTable(site.id, site.lat, site.lon, scan, sc.cells.map { StormSpot(it.id, it.lat, it.lon) })
        }

        /**
         * The phone sends its most severe cells, up to [PHONE_CELLS]. A full list may have dropped
         * the nearest one, and an empty list doesn't say why, so neither is used. An unlisted
         * radar can't be judged for range.
         */
        fun of(phone: PhoneCells, sites: List<Site>): StormTable? {
            if (phone.cells.size !in 1 until PHONE_CELLS) return null
            val site = sites.firstOrNull { it.id == phone.site } ?: return null
            return StormTable(site.id, site.lat, site.lon, phone.time ?: return null,
                phone.cells.map { StormSpot(it.id, it.lat, it.lon) })
        }

        /** All or nothing: a dropped cell could turn a storm into a clear reading. */
        fun parse(text: String): StormTable? = runCatching {
            val o = JSONObject(text)
            require(o.getInt("v") == 1)
            fun JSONObject.at(k: String, limit: Double) = getDouble(k).also { require(it in -limit..limit) }
            val rows = o.getJSONArray("cells")
            StormTable(o.getString("site"), o.at("lat", 90.0), o.at("lon", 180.0), Instant.ofEpochSecond(o.getLong("scan")),
                List(rows.length()) { i ->
                    val c = rows.getJSONObject(i)
                    StormSpot(c.getString("id"), c.at("lat", 90.0), c.at("lon", 180.0))
                })
        }.getOrNull()
    }
}

/** `MAX_CELLS` in `crates/hookecho/src/app/local_api/watch_link.rs`. */
internal const val PHONE_CELLS = 20

/** The cells the background refresh last fetched for the radar tile, kept for the watch face. */
internal object StormCache {
    private const val FILE = "storm_cells.json"

    fun save(context: Context, site: Site, sc: StormCells) {
        runCatching {
            val table = StormTable.of(site, sc) ?: return
            val tmp = File(context.filesDir, "$FILE.tmp")
            tmp.writeText(table.json())
            check(tmp.renameTo(File(context.filesDir, FILE)))
        }
    }

    fun load(context: Context): StormTable? =
        runCatching { StormTable.parse(File(context.filesDir, FILE).readText()) }.getOrNull()
}

/** As the storm list: older cell positions are outdated. Every face reading from a radar scan lasts this long. */
internal const val STORM_LIFETIME = 900L
/** Radar cell detection past this range is too patchy to answer for a place. */
internal const val STORM_COVER_KM = 230.0

/** "12km NW" and "120kmNW" both fit seven characters. */
private fun shortDistance(km: Int, toward: String): String =
    "${km}km $toward".let { if (it.length > 7) it.replace(" ", "") else it }

/**
 * The nearest cell in any fresh table whose radar covers [home], until each table ages out. Clear
 * needs a fresh scan with no cells; no scan, no place or a distant radar is missing.
 */
internal fun nearestStorm(
    home: DoubleArray?, tables: List<StormTable>, now: Instant, zone: ZoneId = ZoneId.systemDefault(),
): List<FaceSlot> {
    fun missing(long: String) = listOf(FaceSlot(
        FaceReading(ReadingState.Missing, "No data", "Storm", long, "Nearest storm", "Nearest storm unavailable. $long."), null))
    if (home == null) return missing("Location not set")
    val place = formatPoint(home[0], home[1])
    val usable = tables.filter { it.scan <= now.plusSeconds(60) }
    if (usable.isEmpty()) return missing("No storm scan saved")
    fun range(t: StormTable) = MapMath.km(home[0], home[1], t.lat, t.lon)
    val covering = usable.filter { range(it) <= STORM_COVER_KM }
        .groupBy { it.site }.values.map { same -> same.maxBy { it.scan } }
    if (covering.isEmpty()) return missing("${usable.maxBy { it.scan }.site} is out of range")

    fun end(t: StormTable) = t.scan.plusSeconds(STORM_LIFETIME)
    fun read(fresh: List<StormTable>): FaceReading {
        val nearest = fresh.flatMap { t -> t.cells.map { t to it } }
            .minByOrNull { (_, c) -> MapMath.km(home[0], home[1], c.lat, c.lon) }
        if (nearest == null) {
            val t = fresh.minBy(::range)
            val time = WatchTime.time(t.scan, zone)
            return FaceReading(ReadingState.Clear, "None", "Storm", "No tracked cells · $time", "Nearest storm · ${t.site}",
                "No storm cells tracked by ${t.site} near $place. Radar scan $time.")
        }
        val (t, cell) = nearest
        val time = WatchTime.time(t.scan, zone)
        val km = MapMath.km(home[0], home[1], cell.lat, cell.lon)
        val toward = compass(home[0], home[1], cell.lat, cell.lon)
        val n = km.roundToInt()
        // A bearing means nothing at zero distance.
        val (short, long) = if (km < 1) "<1 km" to "<1 km" else shortDistance(n, toward) to "$n km $toward"
        return FaceReading(ReadingState.Reading, short, "Storm", "$long · $time", "Nearest storm · ${t.site}",
            "Nearest tracked storm ${cell.id}: $long of $place. ${t.site} radar scan $time.")
    }

    return buildList {
        var t = now
        while (true) {
            val fresh = covering.filter { end(it) > t }
            if (fresh.isEmpty()) break
            val next = fresh.minOf(::end)
            add(FaceSlot(read(fresh), next))
            t = next
        }
        val last = covering.maxBy { it.scan }
        val time = WatchTime.day(last.scan, zone)
        add(FaceSlot(FaceReading(ReadingState.Stale, "Stale", "Storm", "Stale · $time", "Nearest storm · ${last.site}",
            "Nearest storm is out of date for $place. Last ${last.site} radar scan $time."), null))
    }
}

/** Distance and direction from the watch's home point to the nearest tracked cell. */
class NearestStormComplication : StatefulComplication() {
    override val code = 106
    override val screen = MapActivity.SCREEN_RADAR
    override val icon = R.drawable.ic_nearest_storm
    override val example = FaceReading(ReadingState.Reading, "12km NW", "Storm", "12 km NW · 4:05 pm",
        "Nearest storm · KTLX", "Nearest tracked storm 12 km NW")

    override fun slots(now: Instant): List<FaceSlot> {
        PhoneData.load(this)
        val phone = PhoneData.cells.value?.let { StormTable.of(it, loadSites(this)) }
        return nearestStorm(WatchSettings.load(this).home(autoPosition(this)), listOfNotNull(StormCache.load(this), phone), now)
            .whilePlaced(placeUntil(this))
    }

    companion object {
        fun refresh(context: Context) {
            RuleStore.refresh(context, RuleSource.Radar)
            runCatching {
                ComplicationDataSourceUpdateRequester
                    .create(context, ComponentName(context, NearestStormComplication::class.java))
                    .requestUpdateAll()
            }
        }
    }
}
