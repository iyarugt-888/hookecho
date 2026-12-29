package io.hookecho.HookEcho.wear

import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import androidx.wear.compose.material.SwipeToDismissBox
import java.time.Instant
import kotlin.math.*


internal fun flightColor(category: String?) =
    when (category) {
        "VFR" -> Color(0xff60e68d)
        "MVFR" -> Color(0xff69afff)
        "IFR" -> Color(0xffff6666)
        "LIFR" -> Color(0xffff77ef)
        else -> Color.LightGray
    }

// Shaft points to the source. Match wxdata::metar::barb_segments at 5 kt resolution.
internal fun windBarb(speed: Double?, direction: Double?): List<Pair<Offset, Offset>> = buildList {
    if (speed == null || speed < 2.5 || direction == null) return@buildList
    val a = Math.toRadians(direction)
    val along = Offset(sin(a).toFloat(), -cos(a).toFloat())
    val across = Offset(along.y, -along.x)
    val steps = (speed / 5).roundToInt()
    val step = min(.16f, .85f / (steps / 10 * 1.3f + steps % 10 / 2 + steps % 2))
    var d = 1f
    add(Offset.Zero to along)
    repeat(steps / 10) {
        val flag = along * d + across * .45f
        add(along * d to flag)
        d -= step
        add(flag to along * d)
        d -= step * .3f
    }
    repeat(steps % 10 / 2) {
        add(along * d to along * (d + step * .5f) + across * .45f)
        d -= step
    }
    if (steps % 2 != 0) add(along * d to along * (d + step * .25f) + across * .225f)
}

internal fun stationOffset(origin: View, r: StationReport, radius: Double): Offset {
    val a = Math.toRadians((measure(origin, r.point).bearing ?: 0).toDouble())
    return Offset(sin(a).toFloat(), -cos(a).toFloat()) * (r.km / radius).toFloat()
}

@Composable
internal fun StationPlot(
    origin: View,
    rows: List<StationReport>,
    selected: Int,
    now: Instant,
    unit: SpeedUnit,
    move: (Int) -> Unit,
    open: () -> Unit,
    back: () -> Unit,
) {
    val tick = rememberTick()
    val steps = remember { CrownSteps(FRAME_STEP_PX) }
    val exit = remember { EdgeExit() }
    val buzz = rememberExitBuzz()
    CrownInput(open) { px ->
        if (px < 0 && selected == 0) {
            if (exit.push(px)) {
                buzz()
                CrownBus.quiet()
                back()
            }
        } else {
            exit.reset()
            val next = (selected + steps.feed(px)).coerceIn(rows.indices)
            if (next != selected) {
                move(next)
                tick()
            }
        }
    }
    SwipeToDismissBox(onDismissed = back) { behind ->
        if (!behind)
            StationFace(origin, rows, selected, now, unit) { i ->
                if (i == selected) open()
                else {
                    move(i)
                    tick()
                }
            }
    }
}

@Composable
internal fun StationFace(
    origin: View,
    rows: List<StationReport>,
    selected: Int,
    now: Instant,
    unit: SpeedUnit,
    tap: (Int) -> Unit,
) {
    val r = rows[selected]
    val radius =
        remember(rows) {
            listOf(10, 25, 50, 100).firstOrNull { it >= rows.maxOf { v -> v.km } } ?: 100
        }
    val offsets =
        remember(origin, rows) { rows.map { stationOffset(origin, it, radius.toDouble()) } }
    val barbs = remember(rows) { rows.map { windBarb(it.speed, it.direction) } }
    val latest by rememberUpdatedState(tap)
    Box(Modifier.fillMaxSize()) {
        Canvas(
            Modifier.fillMaxSize().semantics {
                contentDescription = "Station plot, ${r.station} selected"
                onClick("Open ${r.station}") { latest(selected); true }
            }.pointerInput(offsets) {
                detectTapGestures { p ->
                    val centre = Offset(size.width / 2f, size.height / 2f)
                    val scale = min(size.width, size.height) * .244f
                    val i =
                        offsets.indices.minBy { (centre + offsets[it] * scale - p).getDistance() }
                    if ((centre + offsets[i] * scale - p).getDistance() < 24.dp.toPx()) latest(i)
                }
            }
        ) {
            val scale = min(size.width, size.height) * .244f
            val grid = Color(0xff496176)
            for (f in listOf(.5f, 1f)) drawCircle(grid, scale * f, style = Stroke(1.5f))
            drawLine(grid, center - Offset(scale, 0f), center + Offset(scale, 0f), 1.5f)
            drawLine(grid, center - Offset(0f, scale), center + Offset(0f, scale), 1.5f)
            for (i in rows.indices.filter { it != selected } + selected) {
                val ob = rows[i]
                val p = center + offsets[i] * scale
                val color = flightColor(ob.category).copy(alpha = if (ob.recent(now)) 1f else .48f)
                val len = scale * .29f
                for ((a, b) in barbs[i]) {
                    drawLine(Color.Black, p + a * len, p + b * len, 5f)
                    drawLine(color, p + a * len, p + b * len, 2.5f)
                }
                drawCircle(Color.Black, 5.dp.toPx(), p)
                drawCircle(color, 3.5.dp.toPx(), p)
                if (ob.speed != null && ob.speed < 2.5) drawCircle(Color.Black, 2.dp.toPx(), p)
                if (i == selected)
                    drawCircle(Color(0xffffce61), 6.dp.toPx(), p, style = Stroke(1.3.dp.toPx()))
            }
        }
        Column(
            Modifier.align(Alignment.TopCenter).padding(top = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Caption("${r.station} · ${r.category?:"—"}", true)
            Caption("${WatchTime.time(r.time)} · ${r.age(now)}")
        }
        Column(
            Modifier.align(Alignment.BottomCenter).padding(bottom = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Caption(r.windLabel(unit))
            Caption("N ↑ · $radius km · ${selected+1}/${rows.size}", true)
        }
    }
}
