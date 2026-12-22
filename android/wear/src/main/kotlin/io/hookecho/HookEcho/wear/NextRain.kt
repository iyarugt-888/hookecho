package io.hookecho.HookEcho.wear

import java.time.Instant
import java.time.ZoneId

private const val HOUR = 3600L
private const val RAIN_LIFETIME = 3 * HOUR
/** A day of bins, so a clock time without a date can only mean one hour. */
private const val RAIN_BINS = 24
/** Fewer unbroken hours than this cannot support "clear". */
private const val CLEAR_BINS = 6

/** "3 pm", or "10:30pm" where the zone puts bins on the half hour. */
internal fun hourText(at: Long, zone: ZoneId): String {
    val text = WatchTime.time(Instant.ofEpochSecond(at), zone).replace(":00 ", " ")
    return if (text.length > 7) text.replace(" ", "") else text
}

private fun dayHour(at: Long, zone: ZoneId) =
    WatchTime.day(Instant.ofEpochSecond(at), zone).replace(":00 ", " ")

/**
 * The first hour whose precipitation chance reaches the watch's threshold, now and at each hour
 * until the forecast goes stale. A missing hour is never read as dry.
 */
internal fun nextRain(d: TodayData?, now: Long, threshold: Int, zone: ZoneId = ZoneId.systemDefault()): List<FaceSlot> {
    fun missing(long: String, detail: String) =
        FaceReading(ReadingState.Missing, "No data", "Rain", long, "Next rain", detail)
    if (d == null) return listOf(FaceSlot(
        missing("No forecast · tap to load", "Next rain unavailable. No forecast cached. Open Precip."), null))
    val place = formatPoint(d.point.lat, d.point.lon)
    if (d.hours.none { it.pop != null }) return listOf(FaceSlot(
        missing("No hourly chances", "Next rain unavailable for $place. The forecast has no hourly chances."), null))

    val title = "Next rain · $place"
    val issued = WatchTime.day(Instant.ofEpochSecond(d.hourlyIssued), zone)
    val source = "${d.source.ifBlank { "Forecast" }} issued $issued"
    val chances = d.hours.associate { it.at to it.pop }

    fun at(start: Long): FaceReading {
        val pops = List(RAIN_BINS) { chances[start + it * HOUR] }
        val hit = pops.indexOfFirst { (it ?: -1) >= threshold }
        if (hit < 0) {
            val known = pops.indexOf(null).let { if (it < 0) pops.size else it }
            if (known < CLEAR_BINS)
                return missing("Hourly chances incomplete", "Next rain unknown for $place. Hourly chances are incomplete. $source.")
            val end = dayHour(start + known * HOUR, zone)
            return FaceReading(ReadingState.Clear, "<$threshold%", "Rain", "Under $threshold% until $end", title,
                "Precipitation chance stays under $threshold% until $end at $place. $source.")
        }
        val chance = "${pops[hit]}%"
        val hour = start + hit * HOUR
        if (hit == 0) {
            val length = pops.indexOfFirst { it == null || it < threshold }
            // Name an end only where a known hour follows.
            val end = if (length > 0 && pops[length] != null) " until ${hourText(start + length * HOUR, zone)}" else ""
            return FaceReading(ReadingState.Reading, "Now", "Rain", "Now$end · $chance", title,
                "Precipitation chance is $chance this hour at $place, at or above $threshold%$end. $source.")
        }
        val clock = hourText(hour, zone)
        if (pops.take(hit).any { it == null }) return FaceReading(
            ReadingState.Reading, "≤$clock".let { if (it.length > 7) it.dropLast(1) else it }, "Rain",
            "By $clock · $chance · gaps", title,
            "Precipitation chance reaches $chance by ${dayHour(hour, zone)} at $place. Earlier hours are missing. $source.")
        return FaceReading(ReadingState.Reading, clock, "Rain", "$clock · $chance", title,
            "Precipitation chance first reaches $threshold% at ${dayHour(hour, zone)} at $place: $chance. $source.")
    }

    val stale = FaceSlot(FaceReading(ReadingState.Stale, "Stale", "Rain", "Stale · issued $issued", title,
        "Next rain is out of date for $place. $source. Open Precip to refresh."), null)
    val end = d.hourlyIssued + RAIN_LIFETIME
    return buildList {
        var t = now
        while (t < end) {
            val start = t - t % HOUR
            val next = minOf(start + HOUR, end)
            add(FaceSlot(at(start), Instant.ofEpochSecond(next)))
            t = next
        }
        add(stale)
    }
}

/** When the hourly chance next reaches the rain threshold, at the Today point. */
class NextRainComplication : StatefulComplication() {
    override val code = 105
    override val screen = MapActivity.SCREEN_PRECIP
    override val icon = R.drawable.ic_next_rain
    override val example = FaceReading(ReadingState.Reading, "3 pm", "Rain", "3 pm · 60%",
        "Next rain · 35.47, -97.52", "Next rain 3 pm, 60%")

    override fun slots(now: Instant) = nextRain(
        TodayStore.selected(this)?.let { TodayStore.read(this, it) },
        now.epochSecond,
        WatchSettings.load(this).rainThreshold,
    )
}
