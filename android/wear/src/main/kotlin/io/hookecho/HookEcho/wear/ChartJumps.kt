package io.hookecho.HookEcho.wear

import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text

internal data class ChartJump(val label: String, val time: Long, val value: Double? = null, val spread: Boolean = false)

/** Use the earliest actual sample on ties. Nulls mark gaps, never zero. */
internal fun chartJumps(lines: List<ChartSeries>, now: Long?): List<ChartJump> {
    val points =
        lines.map { line ->
            line.times.indices
                .mapNotNull { i ->
                    val value = line.values.getOrNull(i) ?: return@mapNotNull null
                    if (value.isFinite() && line.times[i] > 0) line.times[i] to value else null
                }
                .sortedBy { it.first }
        }
    val times = points.flatten().map { it.first }.distinct().sorted().toLongArray()
    if (times.isEmpty()) return emptyList()
    return buildList {
        if (now != null && now in times.first()..times.last())
            add(ChartJump("Nearest now", times[ChartMath.nearest(times, now)]))
        points.forEachIndexed { i, samples ->
            val high = samples.maxByOrNull { it.second } ?: return@forEachIndexed
            val low = samples.minBy { it.second }
            val label = lines[i].label
            if (samples.size == 1) add(ChartJump("$label · sample", high.first, high.second))
            else if (high.second == low.second)
                add(ChartJump("$label · flat", high.first, high.second))
            else {
                add(ChartJump("$label · high", high.first, high.second))
                add(ChartJump("$label · low", low.first, low.second))
            }
        }
        add(ChartJump("First sample", times.first()))
        if (times.size > 1) add(ChartJump("Last sample", times.last()))
    }
}

internal fun jumpRows(
    jumps: List<ChartJump>,
    unit: String,
    decimals: Int,
    action: Pair<String, () -> Unit>?,
    jump: (Long) -> Unit,
    back: () -> Unit,
) =
    buildList<Row> {
        add { ListHeader { Text("Chart controls") } }
        for (j in jumps.filter { it.spread }) {
            val delta = ChartMath.format(requireNotNull(j.value), unit, decimals)
            weatherReading(j.label, "$delta · ${ChartMath.timeLabel(j.time)}") { jump(j.time) }
        }
        action?.let { pick(it.first, "Models", it.second) }
        for (j in jumps.filterNot { it.spread }) {
            val value = j.value?.let { ChartMath.format(it, unit, decimals) + " · " }.orEmpty()
            pick(j.label, value + ChartMath.datedTime(j.time)) { jump(j.time) }
        }
        pick("Return", "Keep cursor", back)
    }

/** Spread across a fixed set. A missing model must not make the remaining models look closer. */
internal fun spreadJumps(lines: List<ForecastLine>, cursor: Long?, now: Long?): List<ChartJump> {
    val first = lines.firstOrNull() ?: return emptyList()
    if (first.product !in setOf("t2m", "td2m", "wind10m", "gust", "cape", "mslp",
            "rh2m", "pwat", "t850", "z500", "vis", "tcdc", "snod", "refc")) return emptyList()
    if (lines.size < 2 || lines.map { it.model }.distinct().size != lines.size ||
        lines.any { it.product != first.product || it.unit != first.unit || it.model.isBlank() }) return emptyList()
    val samples = lines.map { line ->
        if (line.times.distinct().size != line.times.size) return emptyList()
        line.times.indices.mapNotNull { i ->
            val t = line.times[i]
            val v = line.values.getOrNull(i)
            if (v == null || !v.isFinite() || t <= 0 || t < (line.run?.epochSecond ?: 0)) null else t to v
        }.toMap()
    }
    val spreads = samples.first().keys.sorted().mapNotNull { time ->
        val values = samples.map { it[time] ?: return@mapNotNull null }
        val delta = values.max() - values.min()
        if (delta.isFinite()) time to delta else null
    }
    return buildList {
        spreads.firstOrNull { it.first == cursor }?.let {
            add(ChartJump("Spread · ${lines.size} models", it.first, it.second, spread = true))
        }
        spreads.filter { now == null || it.first >= now }.maxByOrNull { it.second }?.let {
            add(ChartJump("Widest ahead", it.first, it.second, spread = true))
        }
    }
}
