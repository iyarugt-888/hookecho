package io.hookecho.HookEcho.wear

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.CompactChip
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/** One line on a chart: a value (or a gap) per time, epoch seconds. */
class ChartSeries(val label: String, val color: Long, val times: LongArray, val values: List<Double?>, val maxGapSeconds: Long = Long.MAX_VALUE)

/** The arithmetic behind the charts, kept apart from drawing so it can be tested. */
object ChartMath {
    /** The value range every series fits in, padded a little; a flat line gets a unit either side. */
    fun range(series: List<ChartSeries>, unit: String = ""): Pair<Double, Double>? {
        val all = series.flatMap { it.values.filterNotNull() }
        if (all.isEmpty()) return null
        var lo = all.min()
        var hi = all.max()
        if (hi - lo < 1e-9) {
            lo -= 1.0
            hi += 1.0
        }
        val pad = (hi - lo) * 0.08
        // Padding a dry forecast must never imply negative precipitation.
        val low = if (unit in listOf("mm", "in", "%") && all.min() >= 0) maxOf(0.0, lo - pad) else lo - pad
        val high = if (unit == "%" && all.max() <= 100) minOf(100.0, hi + pad) else hi + pad
        return low to high
    }

    /** Every time any series has, in order: the steps the crown walks. */
    fun times(series: List<ChartSeries>): LongArray =
        series.flatMap { it.times.filter { t -> t > 0 } }.distinct().sorted().toLongArray()

    /** The series' value at exactly [t], or null (a gap, or no sample then). */
    fun valueAt(s: ChartSeries, t: Long): Double? {
        val i = s.times.indexOf(t)
        return if (i < 0) null else s.values.getOrNull(i)
    }

    /** Index runs of [s] with values and no gap over its limit between them: what a line joins. */
    fun runs(s: ChartSeries): List<IntRange> {
        val out = ArrayList<IntRange>()
        var from = -1
        for (i in s.times.indices) {
            val ok = s.values.getOrNull(i) != null && s.times[i] > 0
            if (from >= 0 && (!ok || s.times[i] - s.times[i - 1] > s.maxGapSeconds)) {
                out += from until i
                from = -1
            }
            if (ok && from < 0) from = i
        }
        if (from >= 0) out += from..s.times.lastIndex
        return out
    }

    /** The step nearest [t] (for "now" on a forecast, or a tap). */
    fun nearest(times: LongArray, t: Long): Int {
        if (times.isEmpty()) return 0
        var best = 0
        for (i in times.indices) if (Math.abs(times[i] - t) < Math.abs(times[best] - t)) best = i
        return best
    }

    /** A value in the chart's unit: "72°F", "1012 hPa", "0.25 in", "45" for a bare score. */
    fun format(v: Double, unit: String, decimals: Int): String {
        val n = String.format(Locale.ROOT, "%.${decimals}f", v)
        return when {
            unit.isEmpty() -> n
            unit.startsWith("°") || unit == "%" -> "$n$unit"
            else -> "$n $unit"
        }
    }

    /** "Tue 3:00 pm": a step's time on the watch's clock. */
    fun timeLabel(t: Long, zone: ZoneId = ZoneId.systemDefault()): String =
        WatchTime.day(Instant.ofEpochSecond(t), zone)

    fun datedTime(t: Long, zone: ZoneId = ZoneId.systemDefault()): String =
        WatchTime.date(Instant.ofEpochSecond(t), zone)

    /** Each local midnight strictly inside (t0, t1], epoch seconds. */
    fun midnights(t0: Long, t1: Long, zone: ZoneId = ZoneId.systemDefault()): List<Long> {
        val out = ArrayList<Long>()
        var d = Instant.ofEpochSecond(t0).atZone(zone).toLocalDate().plusDays(1)
        while (true) {
            val m = d.atStartOfDay(zone).toEpochSecond()
            if (m > t1) break
            if (m > t0) out += m
            d = d.plusDays(1)
            if (out.size > 31) break
        }
        return out
    }

    /** "Tue": a midnight's day. */
    fun dayLabel(t: Long, zone: ZoneId = ZoneId.systemDefault()): String =
        DateTimeFormatter.ofPattern("EEE", Locale.getDefault()).withZone(zone).format(Instant.ofEpochSecond(t))

    /** How far [t] is from [now]: "now", "+3 h", "−25 min". */
    fun relative(t: Long, now: Long): String {
        val m = (t - now) / 60
        return when {
            Math.abs(m) < 5 -> "now"
            Math.abs(m) < 90 -> (if (m > 0) "+" else "−") + "${Math.abs(m)} min"
            else -> (if (m > 0) "+" else "−") + "${Math.round(Math.abs(m) / 60.0)} h"
        }
    }

    /** Lowest and highest, for a chip: "65–88°F". */
    fun spread(s: ChartSeries, unit: String, decimals: Int): String? {
        val v = s.values.filterNotNull()
        if (v.isEmpty()) return null
        val hi = format(v.max(), unit, decimals)
        val lo = String.format(Locale.ROOT, "%.${decimals}f", v.min())
        // A flat line has no range to show: "-10–-10 dBZ" reads as a typo.
        if (format(v.min(), unit, decimals) == hi) return "all $hi"
        return "$lo to $hi"
    }
}

/** What a chart can say at the cursor besides its lines' values, and add to its controls. */
internal class ChartLead(
    /** The largest words on the chart, for the cursor's time. */
    val headline: (Long) -> String,
    /** The cursor's time, in words of its own. */
    val clock: (Long) -> String,
    val onCursor: (Long) -> Unit,
    val jumps: List<ChartJump> = emptyList(),
    val rows: (close: () -> Unit) -> List<Row> = { emptyList() },
)

/**
 * A chart filling the round screen, read with the crown: each detent moves the cursor one step
 * (a model lead, a radar volume) and the readout under it gives the time and every line's value
 * there. A tap on the chart puts the cursor where it lands. [action] is an optional chip under
 * the readout (switch models).
 */
@Composable
internal fun ChartScreen(
    title: String,
    subtitle: String?,
    series: List<ChartSeries>,
    unit: String,
    decimals: Int,
    startAt: Long?,
    now: Long?,
    onDismiss: () -> Unit,
    action: Pair<String, () -> Unit>? = null,
    comparison: List<ForecastLine> = emptyList(),
    tilePanel: Boolean = false,
    lead: ChartLead? = null,
    extra: (close: () -> Unit) -> List<Row> = { emptyList() },
) {
    val times = remember(series) { ChartMath.times(series) }
    var cursor by remember(times.size, title) {
        mutableIntStateOf(if (startAt != null) ChartMath.nearest(times, startAt) else maxOf(0, times.size - 1))
    }
    LaunchedEffect(cursor, times) { times.getOrNull(cursor)?.let { lead?.onCursor?.invoke(it) } }
    val tick = rememberTick()
    val buzz = rememberExitBuzz()
    val steps = remember { CrownSteps(CHART_STEP_PX) }
    val exit = remember { EdgeExit() }
    val bump = rememberEndBump()
    var leaving by remember { androidx.compose.runtime.mutableFloatStateOf(0f) }
    LaunchedEffect(leaving) {
        // A turn past the start that stops short is forgotten, as in a list.
        if (leaving > 0f) {
            kotlinx.coroutines.delay(EXIT_REST_MS)
            exit.reset()
            leaving = 0f
        }
    }
    // Keep the cursor in place while reading more than three comparison models.
    var firstLine by remember(title, series.size) { mutableIntStateOf(0) }
    val more = action != null && firstLine + 3 < series.size
    var controls by remember(title) { mutableStateOf(false) }
    val modelAction = if (more) "More models" to { firstLine += 3 } else action
    val visible = series.drop(firstLine).take(if (action != null) 3 else 4)
    if (controls) {
        fun close() { controls = false }
        androidx.activity.compose.BackHandler { close() }
        val spreads = spreadJumps(comparison, times.getOrNull(cursor), now)
        val jumps = jumpRows(lead?.jumps.orEmpty() + spreads + chartJumps(visible, now), unit, decimals,
            modelAction?.let { (label, go) -> label to { close(); go() } },
            { at -> cursor = ChartMath.nearest(times, at); close() }, ::close)
        // Its own rows come right after the heading and the changes, before each line's highs and lows.
        val at = 1 + lead?.jumps.orEmpty().size
        val own = (lead?.rows ?: extra)(::close)
        val rows = jumps.take(at) + own + jumps.drop(at)
        WeatherMenu("chart-controls", rows, ::close)
        return
    }
    val activate: (() -> Unit)? = when {
        times.size > 1 || comparison.size > 1 || lead != null -> ({ steps.reset(); exit.reset(); controls = true })
        else -> modelAction?.second
    }
    CrownInput(onSelect = activate, onPinch = { gesture ->
        when (gesture) {
            PinchAction.Select -> activate?.invoke()
            PinchAction.Next -> if (cursor < times.lastIndex) cursor++
            PinchAction.Previous -> if (cursor > 0) cursor--
            else -> Unit
        }
    }) { px ->
        // Back past the first point closes the chart.
        if (px < 0 && cursor == 0) {
            bump(true)
            val out = exit.push(px)
            leaving = if (out) 1f else exit.progress
            if (out) {
                buzz()
                CrownBus.quiet()
                onDismiss()
            }
            return@CrownInput
        }
        exit.reset()
        leaving = 0f
        val n = steps.feed(px)
        if (n != 0) bump(n > 0 && cursor == times.lastIndex)
        if (n != 0 && times.isNotEmpty()) {
            val next = (cursor + n).coerceIn(0, times.size - 1)
            if (next != cursor) {
                cursor = next
                tick()
            }
        }
    }
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val t = times.getOrNull(cursor)
        Column(
            Modifier.fillMaxSize().padding(top = 13.dp, start = 20.dp, end = 20.dp, bottom = 5.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(title, Modifier.fillMaxWidth(0.74f), fontSize = 12.sp, lineHeight = 14.sp, fontWeight = FontWeight.Medium, color = Ink.text,
                maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
            subtitle?.let {
                Text(it, Modifier.fillMaxWidth(0.84f), fontSize = 10.sp, lineHeight = 12.sp, color = Ink.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
            }
            if (t == null) {
                Text(lead?.headline?.invoke(0) ?: "No values yet", Modifier.weight(1f).padding(top = 20.dp), fontSize = 13.sp,
                    color = Ink.quiet, textAlign = TextAlign.Center)
            } else {
                // One line's value is the answer, so it is the largest thing here. Several share a row under the plot.
                if (lead != null) Text(lead.headline(t), fontSize = 20.sp, lineHeight = 23.sp, fontWeight = FontWeight.Medium,
                    color = Ink.text, maxLines = 1)
                else visible.singleOrNull()?.let { s ->
                    val v = ChartMath.valueAt(s, t)
                    Row(verticalAlignment = Alignment.Bottom) {
                        Text(v?.let { ChartMath.format(it, unit, decimals) } ?: "No value", fontSize = if (v == null) 15.sp else 22.sp,
                            lineHeight = 25.sp, fontWeight = FontWeight.Medium, color = if (v == null) Ink.quiet else Color(s.color))
                        if (s.label.isNotEmpty() && s.label != title) Text(
                            "  " + s.label, Modifier.padding(bottom = 3.dp), fontSize = 11.sp, color = Ink.quiet, maxLines = 1)
                    }
                }
                val rel = now?.let { " · ${ChartMath.relative(t, it)}" } ?: ""
                val label = if (times.last() - times.first() >= 7 * 86400L) ChartMath.datedTime(t)
                    else ChartMath.timeLabel(t)
                Text(lead?.clock?.invoke(t) ?: (label + rel), fontSize = if (lead == null) 12.sp else 11.sp, lineHeight = 14.sp, color = Ink.text, maxLines = 1)
                Box(Modifier.fillMaxWidth().weight(1f).padding(top = 3.dp)) {
                    fun seek(x: Float, width: Int) {
                        if (times.isEmpty() || width <= 0) return
                        val frac = ((x - width * CHART_LEFT) / (width * (1 - CHART_LEFT - CHART_RIGHT))).coerceIn(0f, 1f)
                        val next = ChartMath.nearest(times, times.first() + ((times.last() - times.first()) * frac).toLong())
                        if (next != cursor) {
                            cursor = next
                            tick()
                        }
                    }
                    LineChart(
                        series = series,
                        unit = unit,
                        decimals = decimals,
                        cursor = t,
                        now = now,
                        modifier = Modifier.fillMaxSize().semantics {
                            contentDescription = "$title chart. ${lead?.clock?.invoke(t) ?: label}. ${lead?.headline?.invoke(t).orEmpty()} " + visible.joinToString { s ->
                                s.label + " " + (ChartMath.valueAt(s, t)?.let { ChartMath.format(it, unit, decimals) } ?: "no value")
                            }
                        }.pointerInput(times) {
                            detectTapGestures { p -> seek(p.x, size.width) }
                        }.pointerInput(times, tilePanel) {
                            if (tilePanel) detectHorizontalDragGestures { change, _ ->
                                change.consume()
                                seek(change.position.x, size.width)
                            }
                        },
                    )
                }
                if (visible.size > 1 || lead != null) for (pair in visible.chunked(2)) Row(horizontalArrangement = Arrangement.spacedBy(9.dp)) {
                    for (s in pair) Text(
                        "${s.label} ${ChartMath.valueAt(s, t)?.let { ChartMath.format(it, unit, decimals) } ?: "—"}",
                        fontSize = 11.sp,
                        lineHeight = 13.sp,
                        color = Color(s.color),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            activate?.let { open ->
                val label = when {
                    lead != null -> "More"
                    times.size < 2 && comparison.size < 2 -> modelAction?.first.orEmpty()
                    modelAction == null -> "Jump to…"
                    tilePanel -> "Jump / Tiles"
                    else -> "Jump / Models"
                }
                fun nudge(n: Int) { cursor = (cursor + n).coerceIn(0, maxOf(0, times.lastIndex)); tick() }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (lead != null) StepButton("‹", "Earlier hour", cursor > 0) { nudge(-1) }
                    CompactChip(onClick = open, label = { Text(label, fontSize = 11.sp) }, colors = rowColors())
                    if (lead != null) StepButton("›", "Later hour", cursor < times.lastIndex) { nudge(1) }
                }
            }
        }
        ExitArc(leaving)
    }
}

/** One step along, for a finger: what a crown detent does. */
@Composable
internal fun StepButton(mark: String, name: String, on: Boolean = true, width: androidx.compose.ui.unit.Dp = 38.dp, step: () -> Unit) = Box(
    Modifier.size(width = width, height = 36.dp).clickable(enabled = on, onClickLabel = name, onClick = step)
        .semantics { contentDescription = name },
    contentAlignment = Alignment.Center,
) { Text(mark, fontSize = 20.sp, color = if (on) Ink.text else Ink.line) }

/** Fractions of the width the value labels and the right margin take. */
private const val CHART_LEFT = 0.16f
private const val CHART_RIGHT = 0.03f

/** Crown travel for one chart step: a little under a list tick, so a long run is quick to cross. */
const val CHART_STEP_PX = 40f

/** The chart itself: grid with three value labels, each line (gaps break it), now, the cursor. */
@Composable
fun LineChart(
    series: List<ChartSeries>,
    unit: String,
    decimals: Int,
    cursor: Long?,
    now: Long?,
    modifier: Modifier = Modifier,
    labels: Boolean = true,
) {
    val times = remember(series) { ChartMath.times(series) }
    val range = remember(series, unit) { ChartMath.range(series, unit) }
    val paint = remember {
        android.graphics.Paint().apply {
            color = Ink.QUIET.toInt()
            isAntiAlias = true
        }
    }
    Canvas(modifier) {
        if (times.isEmpty() || range == null) return@Canvas
        val (lo, hi) = range
        val left = if (labels) size.width * CHART_LEFT else 0f
        val right = size.width * (1 - CHART_RIGHT)
        val t0 = times.first()
        val span = maxOf(1L, times.last() - t0)
        fun x(t: Long) = left + (right - left) * ((t - t0).toFloat() / span)
        // Reserve a separate time axis so the bottom series never hides the day labels.
        val bottom = if (labels) (size.height - 11.sp.toPx()).coerceAtLeast(size.height * .65f) else size.height
        fun y(v: Double) = (bottom * (1 - (v - lo) / (hi - lo))).toFloat()
        val grid = Ink.line
        if (labels) {
            paint.textSize = 10.sp.toPx()
            for (k in 0..2) {
                val v = lo + (hi - lo) * (0.15 + 0.35 * k)
                val yy = y(v)
                drawLine(grid, Offset(left, yy), Offset(right, yy), 1f)
                drawContext.canvas.nativeCanvas.drawText(
                    String.format(Locale.ROOT, "%.${decimals}f", v), 0f, yy + paint.textSize / 3, paint,
                )
            }
        }
        if (labels) {
            // Local midnights: a faint line and the day's name, so the axis reads in local time.
            var occupied = left
            for (m in ChartMath.midnights(t0, times.last())) {
                drawLine(Color(0x22FFFFFF), Offset(x(m), 0f), Offset(x(m), bottom), 1f)
                val day = ChartMath.dayLabel(m)
                if (x(m) >= occupied && x(m) + 7f + paint.measureText(day) <= right) {
                    occupied = x(m) + paint.measureText(day) + 7f
                    drawContext.canvas.nativeCanvas.drawText(day, x(m) + 3f, size.height - 2f, paint)
                }
            }
        }
        if (now != null && now in t0..times.last()) {
            drawLine(Color(0x88FFFFFF), Offset(x(now), 0f), Offset(x(now), bottom), 1.5f, pathEffect = PathEffect.dashPathEffect(floatArrayOf(6f, 6f)))
        }
        // Rain amounts and chances stand on zero, so one line of them is filled down to it. Other
        // values have no such floor and stay lines. A gap in the data is a gap in the fill.
        val filled = series.size == 1 && unit in listOf("%", "mm", "in") && lo == 0.0
        for (s in series) {
            if (filled) {
                val shade = Brush.verticalGradient(listOf(Color(s.color).copy(alpha = .34f), Color(s.color).copy(alpha = .05f)), 0f, bottom)
                for (run in ChartMath.runs(s)) {
                    val area = Path()
                    area.moveTo(x(s.times[run.first]), bottom)
                    for (i in run) area.lineTo(x(s.times[i]), y(s.values[i]!!))
                    area.lineTo(x(s.times[run.last]), bottom)
                    area.close()
                    drawPath(area, shade)
                }
            }
            val path = Path()
            var pen = false
            var lone: Offset? = null
            for (i in s.times.indices) {
                val v = s.values.getOrNull(i)
                val tt = s.times[i]
                if (v == null || tt <= 0) {
                    pen = false
                    continue
                }
                val p = Offset(x(tt), y(v))
                if (s.maxGapSeconds != Long.MAX_VALUE) {
                    if (i > 0 && tt - s.times[i - 1] > s.maxGapSeconds) pen = false
                    if (s.times.size < 300 || !pen || i == s.times.lastIndex || s.values[i + 1] == null ||
                        s.times[i + 1] - tt > s.maxGapSeconds) drawCircle(Color(s.color), 2.5f, p)
                }
                if (pen) path.lineTo(p.x, p.y) else path.moveTo(p.x, p.y)
                lone = if (pen) null else p
                pen = true
            }
            drawPath(path, Color(s.color), style = Stroke(width = 2.2f * density / 2f + 1.5f))
            lone?.let { drawCircle(Color(s.color), 2.5f, it) }
        }
        if (cursor != null) {
            val cx = x(cursor)
            // Solid amber is the cursor; the pale dashes are now. They differ in more than colour.
            drawLine(Color.Black, Offset(cx, 0f), Offset(cx, bottom), 5f)
            drawLine(Ink.select, Offset(cx, 0f), Offset(cx, bottom), 2.5f)
            for (s in series) {
                ChartMath.valueAt(s, cursor)?.let { v ->
                    drawCircle(Color.Black, 6.5f, Offset(cx, y(v)))
                    drawCircle(Color(s.color), 5f, Offset(cx, y(v)))
                }
            }
        }
    }
}
