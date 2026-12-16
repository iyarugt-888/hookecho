package io.hookecho.HookEcho.wear

import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text

internal data class ChartJump(val label: String, val time: Long, val value: Double? = null)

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
        action?.let { pick(it.first, "Models", it.second) }
        for (j in jumps) {
            val value = j.value?.let { ChartMath.format(it, unit, decimals) + " · " }.orEmpty()
            pick(j.label, value + ChartMath.datedTime(j.time)) { jump(j.time) }
        }
        pick("Return", "Keep cursor", back)
    }
