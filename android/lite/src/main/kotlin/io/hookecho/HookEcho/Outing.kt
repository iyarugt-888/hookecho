package io.hookecho.HookEcho

import java.time.Instant
import java.time.ZoneId

/** Peak is the largest hourly PoP, never a probability over the whole outing. */
data class Outing(val start: Long, val chances: List<Int>) {
    val end = start + chances.size * 3600L
    val peak = chances.max()
}

/** Rank complete, non-overlapping alternatives. UTC arithmetic preserves elapsed hours across DST. */
fun planOutings(
    hours: List<Pair<Long, Int?>>, issued: Long, now: Long, duration: Int, horizon: Int,
    daytimeOnly: Boolean = false, zone: ZoneId = ZoneId.systemDefault(),
): List<Outing> {
    if (duration !in 1..4 || horizon !in duration..48 || issued <= 0 || now - issued !in 0..10799)
        return emptyList()
    val bins = hours.groupBy { it.first }
    val candidates = hours.mapNotNull { (start, _) ->
        if (start < now || start + duration * 3600L > now + horizon * 3600L) return@mapNotNull null
        val chances = List(duration) { i ->
            val at = start + i * 3600L
            if (daytimeOnly && (Instant.ofEpochSecond(at).atZone(zone).hour !in 7..20 ||
                    Instant.ofEpochSecond(at + 3599).atZone(zone).hour !in 7..20)) return@mapNotNull null
            bins[at]?.singleOrNull()?.second?.takeIf { it in 0..100 }
                ?: return@mapNotNull null
        }
        Outing(start, chances)
    }.sortedWith(compareBy({ it.peak }, { it.chances.sum() }, { it.start }))
    val result = mutableListOf<Outing>()
    for (slot in candidates) {
        if (result.none { it.start < slot.end && slot.start < it.end }) result += slot
        if (result.size == 3) break
    }
    return result
}
