package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.*
import androidx.wear.compose.material.*
import java.time.Instant
import kotlin.math.*
import kotlinx.coroutines.delay
import org.json.JSONObject

private const val TIME = "Time"
private const val TILT = "Tilt"
private const val EW = "Pan E/W"
private const val NS = "Pan N/S"
private const val ZOOM = "Zoom"

private fun View.adjust(mode: String, px: Float) =
    when (mode) {
        EW -> MapMath.pan(this, -px * 0.5, 0.0)
        NS -> MapMath.pan(this, 0.0, -px * 0.5)
        else -> MapMath.zoomBy(this, -px / 420.0)
    }

@Composable
internal fun Caption(value: String, accent: Boolean = false) {
    Text(
        value,
        fontSize = 11.sp,
        textAlign = TextAlign.Center,
        color = if (accent) Color(0xff79edff) else Color.White,
        modifier = Modifier.background(Color(0xdc040b12)).padding(horizontal = 3.dp),
    )
}

@Composable
private fun GeoCanvas(
    view: View,
    base: Basemap,
    change: (View) -> Unit,
    menu: () -> Unit,
    layer: DrawScope.(Int, Int) -> Unit,
) {
    var version by remember { mutableIntStateOf(0) }
    val tiles = remember { BasemapTiles { version++ } }
    DisposableEffect(Unit) { onDispose { tiles.close() } }
    val current by rememberUpdatedState(view)
    val tap by rememberUpdatedState(menu)
    Canvas(
        Modifier.fillMaxSize()
            .background(Color(0xff07101b))
            .pointerInput(Unit) { detectTapGestures { tap() } }
            .pointerInput(Unit) {
                detectTransformGestures { _, pan, scale, _ ->
                    change(
                        MapMath.zoomBy(
                            MapMath.pan(current, pan.x.toDouble(), pan.y.toDouble()),
                            log2(scale.toDouble()),
                        )
                    )
                }
            }
    ) {
        val w = size.width.toInt()
        val h = size.height.toInt()
        @Suppress("UNUSED_EXPRESSION") version
        if (base != Basemap.None)
            for (t in MapMath.tiles(view, w, h)) {
                val tile = tiles.get(base, t.z, t.x, t.y) ?: continue
                val side = ceil(t.size).toInt()
                drawImage(
                    tile.asImageBitmap(),
                    dstOffset = IntOffset(t.left.roundToInt(), t.top.roundToInt()),
                    dstSize = IntSize(side, side),
                    alpha = .53f,
                )
            }
        layer(w, h)
        for (c in listOf(Color.Black, Color.White)) {
            val d = if (c == Color.Black) 5f else 2f
            drawLine(c, center - Offset(17f, 0f), center + Offset(17f, 0f), d)
            drawLine(c, center - Offset(0f, 17f), center + Offset(0f, 17f), d)
        }
    }
}

@Composable
internal fun AreaMap(start: View, base: Basemap, feature: JSONObject, back: () -> Unit) {
    var view by remember { mutableStateOf(start) }
    var mode by remember { mutableStateOf(ZOOM) }
    var controls by remember { mutableStateOf(false) }
    BackHandler(enabled = controls) { controls = false }
    if (controls) {
        WeatherMenu(
            "area",
            buildList {
                for (m in listOf(ZOOM, EW, NS)) pick(m, "SPC outline") {
                    mode = m
                    controls = false
                }
                pick("Back", "SPC detail", back)
            },
        ) {
            controls = false
        }
        return
    }
    CrownInput({ controls = true }) { view = view.adjust(mode, it) }
    val path =
        remember(feature, view) {
            val rings = feature.getJSONArray("rings")
            Path().apply {
                for (i in 0 until rings.length()) {
                    val r = rings.getJSONArray(i)
                    for (j in 0 until r.length()) {
                        val p = r.getJSONArray(j)
                        val xy =
                            MapMath.toScreen(view, p.getDouble(1) / 1e4, p.getDouble(0) / 1e4, 0, 0)
                        if (j == 0) moveTo(xy[0].toFloat(), xy[1].toFloat())
                        else lineTo(xy[0].toFloat(), xy[1].toFloat())
                    }
                    close()
                }
            }
        }
    val rgb = feature.getJSONArray("color")
    Box(Modifier.fillMaxSize()) {
        GeoCanvas(view, base, { view = it }, { controls = true }) { _, _ ->
            val area = Path().apply { addPath(path, center) }
            drawPath(area, Color(rgb.getInt(0), rgb.getInt(1), rgb.getInt(2)), style = Stroke(4f))
            val xy =
                MapMath.toScreen(
                    view,
                    start.lat,
                    start.lon,
                    size.width.toInt(),
                    size.height.toInt(),
                )
            drawCircle(Color.Yellow, 6f, Offset(xy[0].toFloat(), xy[1].toFloat()))
        }
        Column(Modifier.align(Alignment.BottomCenter).padding(bottom = 21.dp)) {
            Caption("SPC · $mode", true)
        }
    }
}

internal fun WeatherKey.loopKeys(count: Int): List<WeatherKey> {
    val direction = if (source == "mrms") -1 else 1
    return (0 until count).map { move(direction * it) }.distinct().sortedBy { it.lead }
}

@Composable
internal fun WeatherMap(
    initial: WeatherKey,
    base: Basemap,
    cuts: List<Pair<Int, Double>>,
    back: () -> Unit,
) {
    val context = LocalContext.current
    val window = LocalView.current
    var visible by remember { mutableStateOf(window.hasWindowFocus()) }
    DisposableEffect(window) {
        val listener = android.view.ViewTreeObserver.OnWindowFocusChangeListener { visible = it }
        window.viewTreeObserver.addOnWindowFocusChangeListener(listener)
        onDispose {
            if (window.viewTreeObserver.isAlive)
                window.viewTreeObserver.removeOnWindowFocusChangeListener(listener)
        }
    }
    var key by remember { mutableStateOf(initial) }
    var page by remember { mutableStateOf("") }
    var mode by remember {
        mutableStateOf(if (initial.source != "l2") TIME else if (cuts.size > 1) TILT else ZOOM)
    }
    var current by remember { mutableStateOf<WeatherResult?>(null) }
    var status by remember { mutableStateOf<String?>(null) }
    var detail by remember { mutableStateOf<JSONObject?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var playing by remember { mutableStateOf(false) }
    var interval by remember { mutableLongStateOf(900L) }
    val frames = remember { mutableStateListOf<WeatherResult>() }
    val selected = current?.takeIf { it.key == key }?.let { key.pinned(it.body) } ?: key
    val tick = rememberTick()
    val steps = remember(mode) { CrownSteps(FRAME_STEP_PX) }
    fun controls() {
        playing = false
        page = "controls"
    }
    fun close() {
        page = if (page == "controls") "" else "controls"
    }
    fun change(next: WeatherKey) {
        playing = false
        frames.clear()
        status = null
        key = next
        page = ""
    }
    fun stopLoop() {
        if (playing) {
            playing = false
            status = null
            current?.let { key = it.key }
            frames.clear()
        }
    }
    BackHandler(enabled = page.isNotEmpty() || playing) { if (playing) stopLoop() else close() }
    LaunchedEffect(visible) { if (!visible) stopLoop() }
    LaunchedEffect(key, attempt, visible, playing) {
        if (!visible || playing || current?.key == key) return@LaunchedEffect
        status = "Loading…"
        delay(400)
        fetchWeather(context, key, status = { status = it }) { current = it }
    }
    LaunchedEffect(playing, visible) {
        if (!playing || !visible) return@LaunchedEffect
        val start = selected
        val chosen = current ?: return@LaunchedEffect
        frames.clear()
        val sequence =
            start.loopKeys(
                when (start.size) {
                    384 -> 3
                    256 -> 6
                    else -> 12
                }
            )
        for (next in if (start.source == "mrms") sequence.reversed() else sequence) {
            if (next == start) frames.add(chosen)
            else {
                val before = frames.size
                fetchWeather(context, next, true, { status = it }) { frame ->
                    if (frames.none { it.body.getLong("valid") == frame.body.getLong("valid") }) {
                        if (start.source == "mrms") frames.add(0, frame) else frames.add(frame)
                    }
                }
                if (before == frames.size && status != null) break
            }
        }
        if (frames.size < 2) {
            playing = false
            if (status == null) status = "No adjacent frames"
        } else {
            var i = 0
            while (true) {
                current = frames[i]
                delay(interval)
                i = (i + 1) % frames.size
            }
        }
    }
    LaunchedEffect(page) {
        if (page !in listOf("probe", "cycles")) return@LaunchedEffect
        detail = null
        val q =
            if (page == "probe") selected.copy(service = "map-probe")
            else key.copy(service = "map-manifest", run = 0, lead = 0)
        fetchWeather(context, q, status = { status = it }) { detail = it.body }
    }
    if (page.isNotEmpty()) {
        val rows =
            buildList<Row> {
                add { ListHeader { Text(if (page == "controls") "Map controls" else page) } }
                when (page) {
                    "controls" -> {
                        val modes =
                            when {
                                key.source != "l2" -> listOf(TIME)
                                cuts.size > 1 -> listOf(TILT)
                                else -> emptyList()
                            }
                        for (m in modes + listOf(ZOOM, EW, NS)) pick(
                            m,
                            if (mode == m) "Selected" else "Crown",
                        ) {
                            mode = m
                            page = ""
                        }
                        if (selected.run != 0L && current?.key == key) {
                            if (key.field !in listOf("etop", "vil"))
                                pick("Probe", formatPoint(key.view.lat, key.view.lon)) {
                                    page = "probe"
                                }
                            if (key.source != "l2" && selected.loopKeys(2).size > 1)
                                pick("Play loop", "Unmetered phone") {
                                    page = ""
                                    playing = true
                                }
                        }
                        if (!key.observed)
                            pick("Run", if (selected.run == 0L) "Latest" else stamp(selected.run)) {
                                page = "cycles"
                            }
                        if (key.source != "l2")
                            pick("Speed", "$interval ms") {
                                interval =
                                    when (interval) {
                                        900L -> 450L
                                        450L -> 1500L
                                        else -> 900L
                                    }
                            }
                        pick("Resolution", "${key.size} px") {
                            change(
                                selected.copy(
                                    size =
                                        when (key.size) {
                                            192 -> 256
                                            256 -> 384
                                            else -> 192
                                        }
                                )
                            )
                        }
                        pick("Retry", "Same request") {
                            current = null
                            attempt++
                            page = ""
                        }
                        if (key.source != "l2")
                            pick("Latest", "Reset timeline") {
                                current = null
                                attempt++
                                change(key.copy(run = 0, lead = 0))
                            }
                        pick("Back", "Product list", back)
                    }
                    "cycles" -> {
                        info("UTC · availability varies")
                        val a = detail?.optJSONArray("cycles")
                        if (a != null)
                            for (i in 0 until a.length()) {
                                val cycle = a.getJSONArray(i)
                                val run = cycle.getLong(0)
                                pick(
                                    stamp(run),
                                    if (key.source == "hrrr15") "15 min · 18 h"
                                    else "Up to ${cycle.getInt(1)} h",
                                ) {
                                    val next = key.copy(run = run)
                                    change(next.copy(lead = selected.lead.coerceIn(next.range)))
                                }
                            }
                    }
                    "probe" ->
                        detail?.let { b ->
                            info(
                                if (b.optBoolean("folded")) "Range folded"
                                else "${decimal(b.optDouble("value"))} ${b.optString("unit")}"
                            )
                            info(formatPoint(key.view.lat, key.view.lon))
                            if (b.has("km")) {
                                info(
                                    "${decimal(b.getDouble("az"))}° · ${decimal(b.getDouble("km"))} km"
                                )
                                info("Scan ${stamp(b.getLong("run"))}")
                                if (b.optLong("at") > 0)
                                    info("Gate ${stamp(b.getLong("at") / 1000)}")
                            } else info("Valid ${stamp(b.getLong("valid"))}")
                        }
                }
                status?.let { info(it) }
                pick("Return", "Map") { page = "" }
            }
        WeatherMenu(page, rows, ::close)
        return
    }
    CrownInput({
        stopLoop()
        controls()
    }) { px ->
        stopLoop()
        val target = current?.takeIf { it.key == key }?.let { key.pinned(it.body) } ?: key
        if (mode == TIME || mode == TILT) {
            val n = steps.feed(px)
            if (n != 0) {
                tick()
                val next = target.move(n, cuts.map { it.first })
                if (next != target) change(next)
            }
        } else change(target.copy(view = target.view.adjust(mode, px)))
    }
    WeatherFace(
        key,
        base,
        current,
        mode,
        status,
        if (playing) frames.size else null,
        { change(selected.copy(view = it)) },
        {
            stopLoop()
            controls()
        },
    )
}

@Composable
internal fun WeatherFace(
    key: WeatherKey,
    base: Basemap,
    frame: WeatherResult?,
    mode: String,
    status: String?,
    loopSize: Int?,
    change: (View) -> Unit,
    controls: () -> Unit,
) {
    val b = frame?.body
    val label =
        when (key.source) {
            "l2" -> key.site
            "mrms" -> "MRMS"
            else -> "FCST " + modelNames.getValue(key.source).replace(" 15 min", "15")
        }
    Box(Modifier.fillMaxSize()) {
        val latest by rememberUpdatedState(change)
        GeoCanvas(key.view, base, { latest(it) }, controls) { w, h ->
            if (frame != null && frame.image != null) {
                val src = frame.key.view
                val p = MapMath.toScreen(key.view, src.lat, src.lon, w, h)
                val side = (frame.key.span * MapMath.world(key.view.zoom)).roundToInt()
                drawImage(
                    frame.image.asImageBitmap(),
                    dstOffset =
                        IntOffset(p[0].roundToInt() - side / 2, p[1].roundToInt() - side / 2),
                    dstSize = IntSize(side, side),
                    alpha = .87f,
                )
            }
        }
        Column(
            Modifier.align(Alignment.TopCenter).padding(top = 14.dp).fillMaxWidth(.73f),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Caption(label, true)
            Caption(
                if (key.source == "l2")
                    key.field.uppercase() +
                        (b?.takeIf { it.has("angle") }
                            ?.let { " ${decimal(it.optDouble("angle"))}°" } ?: "")
                else fields.getValue(key.field)
            )
            if (b != null) {
                val valid = b.getLong("valid")
                val flag =
                    when {
                        loopSize == null && frame.key != key -> "Prior "
                        key.observed && Instant.now().epochSecond - valid > 900 -> "Old "
                        frame.cached -> "Saved "
                        else -> ""
                    }
                Caption(flag + stamp(valid))
            }
        }
        Column(
            Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp).fillMaxWidth(.74f),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            status?.let { Caption(it) }
            if (frame != null && b != null) {
                Canvas(Modifier.fillMaxWidth(.8f).height(4.dp)) {
                    val dx = size.width / 254f
                    for (i in 2..255) drawRect(
                        Color(frame.palette[i]),
                        Offset((i - 2) * dx, 0f),
                        Size(dx + 1, size.height),
                    )
                }
                Caption("${b.get("min")}  ${b.optString("unit")}  ${b.get("max")}")
                if (!key.observed) Caption("Run " + stamp(b.getLong("run")))
                if (key.field == "srv") Caption("${key.east} E · ${key.north} N m/s")
            }
            Caption(if (loopSize != null) "Loop · $loopSize" else mode, true)
        }
    }
}
