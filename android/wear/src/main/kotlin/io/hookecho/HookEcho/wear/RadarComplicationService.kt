package io.hookecho.HookEcho.wear

import java.time.Instant
import java.time.ZoneId

/**
 * Watch-face complications from the [Snapshot]: the strongest echo near you as a short number
 * ("38 dBZ"), a long line with the site, product and scan time, or the radar picture itself. They
 * read the snapshot file only; the background refresh does the fetching. With no refresh they step
 * to stale by themselves.
 */
class RadarComplicationService : StatefulComplication() {
    override val code = 0
    override val screen = MapActivity.SCREEN_RADAR
    override val icon: Int? = null
    override val example = FaceReading(ReadingState.Reading, "38", "dBZ", "38 dBZ · 4:05 pm", "KTLX REF · 15 km",
        "Strongest reflectivity within 15 km: 38 dBZ")

    override fun slots(now: Instant): List<FaceSlot> {
        val settings = WatchSettings.load(this)
        val meta = Snapshot.meta(this)
        val slots = radarSlots(meta, settings, now)
        if (meta == null || slots.first().reading.state == ReadingState.Stale) RefreshWorker.requestStale(this)
        return if (meta?.origin == "Auto") slots.whilePlaced(placeUntil(this)) else slots
    }
}

/**
 * The strongest echo of [meta], then stale. [meta] is null when nothing saved matches the site,
 * product, tilt and place now chosen, which says nothing about the echo there.
 */
internal fun radarSlots(meta: Snapshot.Meta?, settings: WatchSettings, now: Instant, zone: ZoneId = ZoneId.systemDefault()): List<FaceSlot> {
    fun missing(long: String) = listOf(FaceSlot(
        FaceReading(ReadingState.Missing, "No data", "Radar", long, "Radar near you", "Radar near you unavailable. $long."), null))
    if (meta == null) return missing("No scan saved for here")
    if (meta.origin == "Site") return missing("No recent location")
    if (meta.scan > now.plusSeconds(60)) return missing("Scan time is wrong")
    val source = "${meta.site} ${meta.shown}"
    val end = meta.scan.plusSeconds(STORM_LIFETIME)
    val day = WatchTime.day(meta.scan, zone)
    val stale = FaceSlot(FaceReading(ReadingState.Stale, "Stale", "Radar", "Stale · $day", source,
        "Radar near you is out of date. Last $source scan $day."), null)
    if (now >= end) return listOf(stale)
    val time = WatchTime.time(meta.scan, zone)
    val number = strongestText(meta, settings.speedUnit)
    val units = strongestUnit(meta, settings.speedUnit)
    // The slot is asked for a strength, and some products have none.
    val instead = if (settings.product == meta.product) "" else " ${settings.product.label} has no strength, so this is ${meta.product.label.lowercase()}."
    val within = "within ${Snapshot.NEAR_KM.toInt()} km of ${formatPoint(meta.homeLat, meta.homeLon)}"
    val reading = if (meta.strongest == null)
        FaceReading(ReadingState.Missing, "—", units, "No echo sample · $time", source, "No echo sample $within. $source scan $time.$instead", meta.scan.epochSecond, meta.generation)
    else FaceReading(ReadingState.Reading, number, units, "$number $units · $time", "$source · ${Snapshot.NEAR_KM.toInt()} km",
        "Strongest ${meta.product.label.lowercase()} $within: $number $units. $source scan $time.$instead", meta.scan.epochSecond, meta.generation)
    return listOf(FaceSlot(reading, end), stale)
}

internal fun validRadarScan(scan: Instant, now: Instant) =
    radarAge(scan, now) != RadarAge.Expired
