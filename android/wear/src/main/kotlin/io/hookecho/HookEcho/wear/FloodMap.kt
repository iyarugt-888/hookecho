package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.*
import androidx.compose.ui.unit.dp
import kotlin.math.*

private const val STAGE = "Stage"

@Composable
internal fun FloodMap(
    detail: GaugeInfo,
    levels: List<FloodLevel>,
    index: Int,
    base: Basemap,
    select: (Int) -> Unit,
    back: () -> Unit,
) {
    val g = detail.gauge
    val level = levels[index]
    var controls by remember { mutableStateOf(false) }
    var mode by remember { mutableStateOf(STAGE) }
    var view by remember { mutableStateOf(g.point) }
    var attempt by remember(index) { mutableIntStateOf(0) }
    val tick = rememberTick()
    val steps = remember(mode) { CrownSteps(FRAME_STEP_PX) }
    val (reply, msg) = riverLoad(level.url(g.lid), attempt, 86400, 450) { floodShape(it, g, level) }
    val shape = reply?.value
    BackHandler { if (controls) controls = false else back() }
    if (controls) {
        WeatherMenu(
            "flood-menu",
            buildList<Row> {
                riverHeader(g.lid)
                for (m in listOf(STAGE, ZOOM, EW, NS)) pick(
                    m,
                    if (mode == m) "Selected" else "Crown",
                ) {
                    mode = m
                    controls = false
                }
                pick("Centre gauge", formatPoint(g.point.lat, g.point.lon)) {
                    view = g.point
                    controls = false
                }
                if (shape != null)
                    pick("Fit extent", feet(level.height)) {
                        view =
                            g.point.copy(
                                zoom =
                                    (12 + log2(115.0 / max(1f, shape.extent))).coerceIn(
                                        MapMath.MIN_ZOOM,
                                        WATCH_MAX_ZOOM,
                                    )
                            )
                        controls = false
                    }
                pick("Choose level", "All mapped stages", back)
                pick("Reload", "NOAA CatFIM") {
                    attempt++
                    controls = false
                }
                info("Cursor " + formatPoint(view.lat, view.lon))
                if (g.stage != null) info("Observed ${feet(g.stage)} · ${riverDate(g.time)}")
                if (reply != null) info("Fetched " + riverDate(reply.fetched))
                info(
                    "Modelled extent at gauge stage. No depth or safety information. Unshaded areas may flood."
                )
                detail.impacts
                    .lastOrNull { it.first <= level.height }
                    ?.let { impact ->
                        info("Impact at " + feet(impact.first))
                        impact.second.chunked(70).forEach { info(it) }
                    }
            },
            { controls = false },
        )
        return
    }
    CrownInput({ controls = true }, pinchStep = mapPinchStep(mode)) { px ->
        if (mode == STAGE) {
            val next = (index + steps.feed(px)).coerceIn(levels.indices)
            if (next != index) {
                select(next)
                tick()
            }
        } else view = view.adjust(mode, px)
    }
    FloodFace(g, level, shape, view, base, mode, msg, { view = it }, { controls = true })
}

@Composable
internal fun FloodFace(
    g: Gauge,
    level: FloodLevel,
    shape: FloodShape?,
    view: View,
    base: Basemap,
    mode: String,
    status: String?,
    change: (View) -> Unit,
    menu: () -> Unit,
) {
    val path =
        remember(shape) {
            Path().apply {
                fillType = PathFillType.NonZero
                shape?.rings?.forEach { r ->
                    moveTo(r[0], r[1])
                    for (i in 2 until r.size step 2) lineTo(r[i], r[i + 1])
                    close()
                }
            }
        }
    val factor = 2.0.pow(view.zoom - 12).toFloat()
    Box(Modifier.fillMaxSize()) {
        GeoCanvas(view, base, change, menu) { w, h ->
            val xy = MapMath.toScreen(view, g.point.lat, g.point.lon, w, h)
            val point = Offset(xy[0].toFloat(), xy[1].toFloat())
            translate(point.x, point.y) {
                scale(factor, factor, Offset.Zero) {
                    drawPath(path, Color(0xaa148fe4))
                    drawPath(path, Color(0xff77e4ff), style = Stroke(1.6f / factor))
                }
            }
            drawCircle(Color.Black, 9f, point)
            drawCircle(Color(0xffffcc52), 7f, point)
        }
        Column(
            Modifier.align(Alignment.TopCenter).padding(top = 13.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Caption(g.lid + " · FIM", true)
            Caption("Scenario · " + feet(level.height))
        }
        Column(
            Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Caption(status ?: level.name.replaceFirstChar { it.uppercase() })
            Caption("$mode · Z${decimal(view.zoom)}", true)
        }
    }
}
