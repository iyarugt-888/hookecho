package io.hookecho.HookEcho.wear

import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.isFinite
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import kotlin.math.*
import org.json.JSONObject

private val warm = Color(0xffff9261)
private val cool = Color(0xff4ef8d1)

@Composable
internal fun ProfilePlot(
    page: String,
    b: JSONObject,
    motion: StormVector? = null,
    back: () -> Unit,
) {
    val section = page == "section"
    val hodo = page == "hodograph"
    val thermal = page == "thermal"
    val a = b.getJSONArray(if (section) "section" else "levels")
    val count = if (section) 97 else a.length()
    var index by remember { mutableIntStateOf(if (section) 48 else 0) }
    val steps = remember { CrownSteps(42f) }
    val tick = rememberTick()
    fun move(n: Int) {
        if (n != 0) {
            index = (index + n).coerceIn(0, count - 1)
            tick()
        }
    }
    CrownInput(back, pinchStep = 42f) { move(steps.feed(it)) }
    val levels =
        remember(b) {
            if (section) emptyList()
            else List(count) { i -> DoubleArray(6) { a.getJSONArray(i).optDouble(it) } }
        }
    val top = levels.maxOfOrNull { it[1] }?.coerceAtLeast(1000.0) ?: 1.0
    fun speed(i: Int) = hypot(levels[i][4], levels[i][5]) * 1.943844
    val movers = remember(levels) { if (hodo) SoundingAnalysis(levels).movers else null }
    val peakWind = levels.indices.map { speed(it) }.filter { it.isFinite() }.maxOrNull() ?: 0.0
    val peakMotion =
        listOfNotNull(movers?.left, movers?.right, motion).maxOfOrNull { it.speed * 1.943844 }
            ?: 0.0
    val windMax = ceil(maxOf(peakWind, peakMotion, 10.0) / 10) * 10

    val title =
        when (page) {
            "section" -> "W → E · dBZ"
            "thermal" -> "T / Td · °C"
            "winds" -> "Wind · kt"
            else -> "u / v · kt"
        }
    Box(
        Modifier.fillMaxSize()
            .background(Color(0xff071420))
            .semantics { onClick("Back") { back(); true } }
            .pointerInput(Unit) { detectTapGestures { back() } }
            .pointerInput(Unit) {
                detectDragGestures { _, delta ->
                    move(steps.feed(if (section) delta.x * 3 else -delta.y * 3))
                }
            }
    ) {
        Column(
            Modifier.align(Alignment.TopCenter).padding(top = 13.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Caption(title, true)
            Caption(stamp(b.getLong("valid")))
            if (hodo) Caption("R ●  L ○ · 10 kt rings")
        }
        Canvas(Modifier.align(Alignment.Center).fillMaxWidth(.75f).fillMaxHeight(.47f)) {
            val w = size.width
            val h = size.height
            val grid = Color(0xff304658)
            if (!hodo)
                for (i in 0..4) {
                    drawLine(grid, Offset(0f, i * h / 4), Offset(w, i * h / 4))
                    drawLine(grid, Offset(i * w / 4, 0f), Offset(i * w / 4, h))
                }
            if (section) {
                for (i in 0 until a.length()) {
                    val row = a.getJSONArray(i)
                    for (j in 0..96) {
                        val cell = row.optJSONArray(j) ?: continue
                        val z = cell.optDouble(0)
                        val dbz = cell.optDouble(1)
                        if (z !in 0.0..60.0 || !dbz.isFinite()) continue
                        drawCircle(
                            when {
                                dbz >= 60 -> Color.Magenta
                                dbz >= 50 -> Color.Red
                                dbz >= 40 -> Color.Yellow
                                dbz >= 20 -> cool
                                else -> Color(0xff528bdd)
                            },
                            2.4f,
                            Offset(w * j / 96, h * (1 - z.toFloat() / 60)),
                        )
                    }
                }
                drawLine(Color.White, Offset(w * index / 96, 0f), Offset(w * index / 96, h), 2f)
            } else {
                fun point(i: Int, col: Int): Offset {
                    val v = levels[i]
                    if (hodo)
                        return center +
                            Offset(v[4].toFloat(), -v[5].toFloat()) *
                                (h * .47f * 1.943844f / windMax.toFloat())
                    val x = if (thermal) (v[col] + 100) / 150 else speed(i) / windMax
                    return Offset(
                        w * x.toFloat().coerceIn(0f, 1f),
                        h * (1 - (v[1] / top).toFloat()),
                    )
                }
                val scale = h * .47f / windMax.toFloat()
                if (hodo) {
                    for (knots in 10..minOf(windMax.toInt(), 300) step 10) drawCircle(
                        grid,
                        knots * scale,
                        center,
                        style = Stroke(1.5f),
                    )
                    drawLine(Color.Gray, Offset(0f, h / 2), Offset(w, h / 2))
                    drawLine(Color.Gray, Offset(w / 2, 0f), Offset(w / 2, h))
                }
                for (c in 2..(if (thermal) 3 else 2)) {
                    val color = if (c == 2 && thermal) warm else cool
                    for (i in 1 until count) {
                        val p = point(i - 1, c)
                        val q = point(i, c)
                        if (!p.isFinite || !q.isFinite) continue
                        if (!hodo) drawLine(color, p, q, 3f)
                        else {
                            val z0 = levels[i - 1][1]
                            val z1 = levels[i][1]
                            if (z1 <= z0) continue
                            var from = p
                            var z = z0
                            for (boundary in listOf(1000.0, 3000.0, 6000.0, 9000.0)) {
                                if (boundary <= z0 || boundary >= z1) continue
                                val to = p + (q - p) * ((boundary - z0) / (z1 - z0)).toFloat()
                                drawLine(bandColor(z), from, to, 4f)
                                from = to
                                z = boundary
                            }
                            drawLine(bandColor(z), from, q, 4f)
                        }
                    }
                    val p = point(index, c)
                    if (p.isFinite) {
                        if (!hodo) drawLine(Color.White, Offset(0f, p.y), Offset(w, p.y))
                        drawCircle(if (hodo) Color.White else color, 6f, p)
                    }
                }
                if (hodo) {
                    fun marker(v: StormVector) =
                        center + Offset(v.u.toFloat(), -v.v.toFloat()) * (scale * 1.943844f)
                    movers?.let {
                        drawCircle(Color(0xffffac43), 6f, marker(it.right))
                        drawCircle(Color(0xffffac43), 7f, marker(it.left), style = Stroke(3f))
                    }
                    motion?.let {
                        val p = marker(it)
                        drawCircle(cool, 11f, p, style = Stroke(2f))
                        drawLine(cool, p - Offset(15f, 0f), p + Offset(15f, 0f), 2f)
                        drawLine(cool, p - Offset(0f, 15f), p + Offset(0f, 15f), 2f)
                    }
                }
            }
        }
        Column(
            Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (section) {
                val peak =
                    (0 until a.length())
                        .mapNotNull { a.getJSONArray(it).optJSONArray(index) }
                        .filter { it.optDouble(0) in 0.0..60.0 }
                        .maxByOrNull { it.optDouble(1) }
                Caption(
                    if (peak == null) "No beam sample"
                    else "${decimal(peak.getDouble(1))} @ ${decimal(peak.getDouble(0))} kft"
                )
                Caption("${decimal((index-48)*1.25)} km E", true)
            } else {
                val v = levels[index]
                Caption("${v[1].toInt()} m · ${v[0].toInt()} hPa")
                Caption(
                    when {
                        thermal -> "${decimal(v[2])} / ${decimal(v[3])}"
                        hodo -> "${decimal(v[4]*1.943844)} / ${decimal(v[5]*1.943844)}"
                        !speed(index).isFinite() -> "Wind unavailable"
                        else ->
                            "${decimal(speed(index))} kt" +
                                if (speed(index) < .5) ""
                                else
                                    " · ${((Math.toDegrees(atan2(-v[4],-v[5]))+360).roundToInt()%360)}°"
                    },
                    true,
                )
            }
        }
    }
}
