package io.hookecho.HookEcho.wear

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

internal const val HOURLY_PRECIP = "hourly-precip"

/** APCP is a run total. Each derived sample covers the hour ENDING at its valid time. */
internal fun ForecastLine.hourlyPrecip(): ForecastLine? {
    val init = run?.epochSecond ?: return null
    if (product != "precip" || unit != "mm" || times.size != values.size) return null
    val increments = times.indices.map { i ->
        if (i == 0 || times[i - 1] < init || times[i] - times[i - 1] != 3600L) return@map null
        val earlier = values[i - 1] ?: return@map null
        val later = values[i] ?: return@map null
        if (earlier < 0 || later < earlier || !later.isFinite()) null else later - earlier
    }
    if (increments.none { it != null }) return null
    return copy(product = HOURLY_PRECIP, label = "Precip · hour ending", values = increments, decimals = 1)
}

internal fun PhoneForecast.chartLines(product: String): List<ForecastLine> =
    if (product == HOURLY_PRECIP) lines.mapNotNull { it.hourlyPrecip() }
    else lines.filter { it.product == product }

/** Give a threshold interval, without inferring onset between samples or across missing data. */
internal fun ForecastLine.precipWindow(now: Instant, zone: ZoneId = ZoneId.systemDefault()): String {
    val time = DateTimeFormatter.ofPattern("EEE HH:mm z").withZone(zone)
    val i = times.indices.firstOrNull { times[it] > now.epochSecond && (values[it] ?: 0.0) >= 0.099999 }
    if (i != null) return "≥0.1 mm · hour ending " + time.format(Instant.ofEpochSecond(times[i]))
    return if (times.indices.any { times[it] > now.epochSecond && values[it] != null })
        "<0.1 mm in available hours" else "No upcoming hourly data"
}
