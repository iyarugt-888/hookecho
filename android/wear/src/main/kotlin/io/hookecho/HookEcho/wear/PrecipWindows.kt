package io.hookecho.HookEcho.wear

/** Consecutive forecast bins on one side of the user's threshold. Never bridge unknown hours. */
internal data class PrecipWindow(val hours: List<OutlookHour>, val elevated: Boolean) {
    val peak = hours.maxBy { requireNotNull(it.pop) }
    val end = hours.last().at + 3600
    // A duration stays unambiguous across midnight and daylight-saving transitions.
    val label get() = hours.first().clock.replace(":00 ", " ") + " · ${hours.size} h"
}

internal fun List<OutlookHour>.precipWindows(threshold: Int): List<PrecipWindow> {
    val windows = mutableListOf<PrecipWindow>()
    var start = 0
    while (start < size) {
        val pop = this[start].pop
        if (pop == null) {
            start++
            continue
        }
        val elevated = pop >= threshold
        var end = start + 1
        while (end < size && this[end].at - this[end - 1].at == 3600L) {
            val next = this[end].pop ?: break
            if ((next >= threshold) != elevated) break
            end++
        }
        windows += PrecipWindow(subList(start, end), elevated)
        start = end
    }
    return windows
}

/** Peak hourly probability, not the probability of any precipitation across six hours. */
internal fun TodayData.peakSix(now: Long): OutlookHour? {
    if (!fresh(now)) return null
    val bins = window(now, 6)
    if (bins.size != 6 || bins.first().at > now || bins.any { it.pop == null } ||
        bins.zipWithNext().any { (a, b) -> b.at - a.at != 3600L }) return null
    return bins.maxBy { requireNotNull(it.pop) }
}
