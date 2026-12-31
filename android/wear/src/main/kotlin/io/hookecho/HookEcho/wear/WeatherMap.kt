package io.hookecho.HookEcho.wear

import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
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
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import org.json.JSONObject

private const val TIME = "Time"
private const val TILT = "Tilt"
internal const val EW = "Pan E/W"
internal const val NS = "Pan N/S"
internal const val ZOOM = "Zoom"

internal fun mapPinchStep(mode: String) = if (mode == ZOOM) -210f else FRAME_STEP_PX

internal fun View.adjust(mode: String, px: Float) =
    when (mode) {
        EW -> MapMath.pan(this, -px * 0.5, 0.0)
        NS -> MapMath.pan(this, 0.0, -px * 0.5)
        else -> watchZoom(this, -px / 420.0)
    }

@Composable
internal fun Caption(value: String, accent: Boolean = false) {
    Text(
        value,
        fontSize = 11.sp,
        textAlign = TextAlign.Center,
        lineHeight = 13.sp,
        color = if (accent) accentColor else Ink.text,
    )
}

@Composable
internal fun GeoCanvas(
    view: View,
    base: Basemap,
    change: (View) -> Unit,
    menu: () -> Unit,
    layer: DrawScope.(Int, Int) -> Unit,
) {
    MapBackdrop(view, base)
    val current by rememberUpdatedState(view)
    val tap by rememberUpdatedState(menu)
    Canvas(
        Modifier.fillMaxSize()
            .semantics {
                contentDescription = "Map, centre " + formatPoint(current.lat, current.lon)
                onClick("Open map controls") { tap(); true }
            }
            .pointerInput(Unit) { detectTapGestures { tap() } }
            .pointerInput(Unit) {
                detectTransformGestures { _, pan, scale, _ ->
                    change(
                        watchZoom(
                            MapMath.pan(current, pan.x.toDouble(), pan.y.toDouble()),
                            log2(scale.toDouble()),
                        )
                    )
                }
            }
    ) {
        val w = size.width.toInt()
        val h = size.height.toInt()
        layer(w, h)
        for (c in listOf(Color.Black, Color.White)) {
            val d = if (c == Color.Black) 5f else 2f
            drawLine(c, center - Offset(17f, 0f), center + Offset(17f, 0f), d)
            drawLine(c, center - Offset(0f, 17f), center + Offset(0f, 17f), d)
        }
    }
}

@Composable
internal fun AreaMap(start: View, base: Basemap, feature: JSONObject, back: () -> Unit, agency: String = "SPC") {
    var view by remember { mutableStateOf(start) }
    var mode by remember { mutableStateOf(ZOOM) }
    var controls by remember { mutableStateOf(false) }
    BackHandler(enabled = controls) { controls = false }
    if (controls) {
        WeatherMenu(
            "area",
            buildList {
                for (m in listOf(ZOOM, EW, NS)) pick(m, "$agency outline") {
                    mode = m
                    controls = false
                }
                pick("Back", "$agency detail", back)
            },
            { controls = false },
        )
        return
    }
    CrownInput({ controls = true }, pinchStep = mapPinchStep(mode)) { view = view.adjust(mode, it) }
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
            Caption("$agency · $mode", true)
        }
    }
}

internal fun WeatherKey.loopKeys(count: Int, available: List<Int>? = null): List<WeatherKey> {
    val direction = if (history) -1 else 1
    return (0 until count).map { move(direction * it, available = available) }.distinct().sortedBy { it.lead }
}

@Composable
internal fun WeatherMap(
    initial: WeatherKey,
    base: Basemap,
    volume: JSONObject?,
    shortcut: MapShortcut?,
    setShortcut: (MapShortcut?) -> Unit,
    back: () -> Unit,
    radar: RadarContext? = null,
    rememberLayer: (WeatherKey) -> Unit = {},
) {
    val context = LocalContext.current
    val preferences = remember {
        context.getSharedPreferences(ANALYSIS_PREFS, android.content.Context.MODE_PRIVATE)
    }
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
    var key by remember {
        mutableStateOf(
            initial.copy(
                size = preferences.getInt("size", 256).takeIf { it in listOf(192, 256, 384) } ?: 256
            )
        )
    }
    val activeCuts = remember(key.field, volume) { cuts(volume, key.field) }
    val products = remember(key.source, volume) { mapProducts(key.source, volume) }
    var page by remember { mutableStateOf("") }
    var mode by remember {
        mutableStateOf(
            if (initial.source != "l2") TIME else if (activeCuts.size > 1) TILT else ZOOM
        )
    }
    var current by remember { mutableStateOf<WeatherResult?>(null) }
    var status by remember { mutableStateOf<String?>(null) }
    var detailStatus by remember { mutableStateOf<String?>(null) }
    var detail by remember { mutableStateOf<JSONObject?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    var playing by remember { mutableStateOf(false) }
    var interval by remember {
        mutableLongStateOf(preferences.getLong("speed", 900L).coerceIn(450L, 1500L))
    }
    var loopTarget by remember { mutableIntStateOf(0) }
    var pingPong by remember { mutableStateOf(preferences.getBoolean("bounce", false)) }
    val frames = remember { mutableStateListOf<WeatherResult>() }
    val selected = current?.takeIf { it.key == key }?.let { key.pinned(it.body) } ?: key
    // Older cached images can have shorter inventories. Never shrink a known cycle
    // when scrubbing back to a cached frame, or carry hours across run boundaries.
    val inventory = remember(key.source) { mutableStateMapOf<Long, List<Int>>() }
    LaunchedEffect(current) {
        val frame = current ?: return@LaunchedEffect
        val pinned = frame.key.pinned(frame.body)
        val hours = pinned.published(frame.body.optJSONArray("published")) ?: return@LaunchedEffect
        inventory[pinned.run] = (inventory[pinned.run].orEmpty() + hours).distinct().sorted()
    }
    val available = inventory[selected.run]
    var compareRadar by remember(key.view, key.field) { mutableStateOf(false) }
    LaunchedEffect(selected) {
        if (radar != null) {
            radar.camera(selected.view)
            rememberLayer(selected)
        }
    }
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
        val held = frames.firstOrNull { it.key.pinned(it.body) == next }
        if (held != null) current = held else if (next.copy(lead = key.lead) != key) frames.clear()
        status = null
        key = next
        page = ""
    }
    fun stopLoop() {
        if (playing) {
            playing = false
            status = null
            current?.let { key = it.key }
        }
    }
    BackHandler(enabled = page.isNotEmpty() || playing) { if (playing) stopLoop() else close() }
    LaunchedEffect(visible) { if (!visible) stopLoop() }
    LaunchedEffect(key, attempt, visible, playing) {
        if (
            !visible ||
                playing ||
                current?.key == key ||
                current?.let { it.key.pinned(it.body) == key } == true
        )
            return@LaunchedEffect
        status = "Loading…"
        delay(400)
        fetchWeather(context, key, status = { status = it }) { current = it }
    }
    LaunchedEffect(playing, visible) {
        if (!playing || !visible) return@LaunchedEffect
        status = null
        val start = selected
        val chosen = current ?: return@LaunchedEffect
        frames.clear()
        val sequence =
            start.loopKeys(
                when (start.size) {
                    384 -> 3
                    256 -> 6
                    else -> 12
                }, available
            )
        loopTarget = sequence.size
        // Keep frames in arrival order. New MRMS scans are fetched backwards, so
        // playback steps backwards through the list to keep time increasing.
        launch {
            val cursor = LoopCursor(start.history)
            snapshotFlow { frames.size }.first { it >= 2 }
            while (playing && frames.size >= 2) {
                current = frames[cursor.advance(frames.size, pingPong)]
                delay(interval)
            }
        }
        for (next in if (start.history) sequence.reversed() else sequence) {
            if (next == start) frames.add(chosen)
            else {
                val before = frames.size
                fetchWeather(context, next, true, { status = it }) { frame ->
                    if (frames.none { it.body.getLong("valid") == frame.body.getLong("valid") }) {
                        frames.add(frame)
                    }
                }
                if (before == frames.size && status != null) break
            }
        }
        if (frames.size < 2) {
            playing = false
            if (status == null) status = "No adjacent frames"
        } else loopTarget = frames.size
    }
    LaunchedEffect(page, visible) {
        if (!visible || page !in listOf("probe", "cycles")) return@LaunchedEffect
        detail = null
        val q =
            if (page == "probe") selected.copy(service = "map-probe")
            else key.copy(service = "map-manifest", run = 0, lead = 0)
        fetchWeather(context, q, status = { detailStatus = it }) { detail = it.body }
    }
    if (page == "ruler") {
        val frozen = remember { requireNotNull(current) }
        FrameRuler(frozen, key.view, base) { page = "" }
        return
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
                                activeCuts.size > 1 -> listOf(TILT)
                                else -> emptyList()
                            }
                        for (m in modes + listOf(ZOOM, EW, NS)) pick(
                            m,
                            if (mode == m) "Selected" else "Crown",
                        ) {
                            mode = m
                            page = ""
                        }
                        if ((!selected.observed || selected.accumulation || selected.storm || selected.satellite) && selected.run > 0L)
                            pick(if (selected.accumulation) "Ending times" else "Valid times", "Jump to local time") { page = "Valid times" }
                        if (radar != null) {
                            pick("Map layers", "Switch source", radar.layers)
                            pick("Return to radar", "Keep map position", back)
                            val observed = radarComparison(key, radar.scan, Instant.now().epochSecond)
                            if (observed != null) pick(
                                if (compareRadar) "Hide radar" else "Overlay radar",
                                "REF · " + WatchTime.time(observed)
                            ) {
                                compareRadar = !compareRadar
                                page = ""
                            }
                        }
                        if (key.storm) {
                            info(stormLayers.getValue(key.field).description)
                            info(if (key.field == "lightning") "Yellow = cloud-to-ground activity in a 5 min grid. Blank areas do not mean safe."
                                else "MRMS estimates, not warnings. Map shows pixel peaks. Probe reads one grid cell.")
                        }
                        if (key.satellite) {
                            info("NOAA ABI · brightness temperature. High clouds may appear displaced from radar.")
                            info("CONUS sector · about 4 MB per scan on phone. Alaska and Guam unavailable.")
                        }
                        if (key.rainfall) info(if (key.accumulation) "Pass 2 · delayed estimate. Time marks end of interval." else "MRMS estimated rate · liquid equivalent")
                        if (products.size > 1)
                            pick("Product", fields.getValue(key.field)) { page = "products" }
                        if (
                            selected.run != 0L &&
                                current?.let { it.key.pinned(it.body) == selected } == true
                        ) {
                            current?.stormTarget?.let { target ->
                                pick(if (key.field == "lightning") "Nearest CG" else "Frame peak",
                                    measure(selected.view, target).label("km")) {
                                    mode = EW
                                    change(selected.copy(view = target))
                                }
                            }
                            pick("Measure", "Distance · bearing") { page = "ruler" }
                            if (key.field !in listOf("etop", "vil"))
                                pick("Probe", formatPoint(key.view.lat, key.view.lon)) {
                                    page = "probe"
                                }
                            if (key.source != "l2" && selected.loopKeys(2, available).size > 1)
                                pick("Play loop", "Unmetered phone") {
                                    page = ""
                                    playing = true
                                }
                        }
                        if (key.source != "l2")
                            pick("Playback", if (pingPong) "Bounce" else "Repeat") {
                                pingPong = !pingPong
                                preferences.edit().putBoolean("bounce", pingPong).apply()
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
                                preferences.edit().putLong("speed", interval).apply()
                            }
                        pick("Resolution", "${key.size} px") {
                            val size =
                                when (key.size) {
                                    192 -> 256
                                    256 -> 384
                                    else -> 192
                                }
                            preferences.edit().putInt("size", size).apply()
                            change(selected.copy(size = size))
                        }
                        if (key.source != "l2") {
                            val pin = MapShortcut(key.source, key.field)
                            if (pin == shortcut)
                                pick("Unpin shortcut", "Phone analysis") { setShortcut(null) }
                            else
                                pick(
                                    if (shortcut == null) "Pin shortcut" else "Replace shortcut",
                                    fields.getValue(key.field),
                                ) {
                                    if (shortcut == null) setShortcut(pin) else page = "replace"
                                }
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
                        if (radar == null) pick("Back", "Product list", back)
                    }
                    "replace" -> {
                        pick("Cancel", "Keep shortcut", ::close)
                        pick("Confirm", fields.getValue(key.field)) {
                            setShortcut(MapShortcut(key.source, key.field))
                            close()
                        }
                    }
                    "products" -> {
                        for (product in products) {
                            val next = selected.switchField(product, volume)
                            val tilt =
                                cuts(volume, product).firstOrNull { it.first == next.lead }?.second
                            pick(
                                fields.getValue(product),
                                when {
                                    product == key.field -> "Selected"
                                    tilt != null -> "${decimal(tilt)}°"
                                    else -> next.positionLabel()
                                },
                            ) {
                                if (mode == TILT && cuts(volume, product).size <= 1) mode = ZOOM
                                if (product != key.field) current = null
                                change(next)
                            }
                        }
                    }
                    "Valid times" -> addAll(timeRows(selected, available) { next ->
                        mode = TIME
                        change(next)
                    })
                    "cycles" -> {
                        info("Local · availability varies")
                        val a = detail?.optJSONArray("cycles")
                        if (a != null)
                            for (i in 0 until a.length()) {
                                val cycle = a.getJSONArray(i)
                                val run = cycle.getLong(0)
                                val next = key.copy(run = run)
                                val hours = next.published(cycle.optJSONArray(2))
                                pick(
                                    stamp(run),
                                    if (hours != null) {
                                        val label = if (key.source == "hrrr" && run % 21600L == 0L) "48 h run" else if (key.source == "hrrr15") "15 min" else "Hourly"
                                        "$label · to +${hours.last() / 60} h"
                                    } else if (key.source == "hrrr15") "15 min · 18 h"
                                    else "Up to ${cycle.getInt(1)} h",
                                ) {
                                    if (hours != null) inventory[run] = hours
                                    change(next.copy(lead = hours?.minByOrNull { kotlin.math.abs(it - selected.lead) }
                                        ?: selected.lead.coerceIn(next.range)))
                                }
                            }
                    }
                    "probe" ->
                        detail?.let { b ->
                            info(
                                if (b.optBoolean("folded")) "Range folded"
                                else if (b.isNull("value")) "No sample"
                                else if (key.storm && key.field == "lightning") "CG activity · 5 min"
                                else if (key.rainfall) "%.2f %s".format(b.getDouble("value"), b.getString("unit"))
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
                            } else if (key.accumulation) {
                                info(fields.getValue(key.field) + " · Pass 2")
                                info("Ending " + stamp(b.getLong("valid")))
                            } else info("Valid ${stamp(b.getLong("valid"))}")
                        }
                }
                (if (page == "cycles" || page == "probe") detailStatus else status)?.let { info(it) }
                pick("Return", "Map") { page = "" }
            }
        val centre = if (page == "Valid times") 1 + selected.timeline(available).indexOf(selected).coerceAtLeast(0) else 1
        WeatherMenu(page, rows, ::close, centre)
        return
    }
    CrownInput({
        stopLoop()
        controls()
    }, pinchStep = mapPinchStep(mode)) { px ->
        stopLoop()
        val target = current?.takeIf { it.key == key }?.let { key.pinned(it.body) } ?: key
        if (mode == TIME || mode == TILT) {
            val n = steps.feed(px)
            if (n != 0) {
                tick()
                val next = target.move(n, activeCuts.map { it.first }, inventory[target.run])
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
        { view ->
            val displayed = if (playing) current?.let { it.key.pinned(it.body) } else null
            change((displayed ?: selected).copy(view = view))
        },
        {
            stopLoop()
            controls()
        },
        loopTarget,
        radar = radar,
        compareRadar = compareRadar,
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
    loopTarget: Int = 0,
    offlinePosition: String? = null,
    rulerOrigin: View? = null,
    rulerUnit: String = "km",
    radar: RadarContext? = null,
    compareRadar: Boolean = false,
    previewTime: Instant? = null,
) {
    val b = frame?.body
    var now by remember { mutableLongStateOf((previewTime ?: Instant.now()).epochSecond) }
    LaunchedEffect(Unit) {
        while (previewTime == null) {
            delay(60000L - System.currentTimeMillis() % 60000L)
            now = Instant.now().epochSecond
        }
    }
    val observed = if (compareRadar && frame != null && frame.key.view == key.view)
        radarComparison(key, radar?.scan, now) else null
    val ageFlag = frame?.let { it.key.freshness(it.body, now, it.cached) }.orEmpty()
    val label =
        when (key.source) {
            "l2" -> key.site
            "goes" -> if ((frame?.key ?: key).satelliteId == "goes18") "NOAA GOES-18" else "NOAA GOES-19"
            "storm", "mrms" -> "MRMS"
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
                    alpha = if (observed != null) .52f else radar?.opacity ?: .87f,
                )
            }
            if (observed != null) radar?.scan?.let { drawScan(it, it.frames.lastIndex, key.view, .92f) }
            radar?.here?.let {
                val p = MapMath.toScreen(key.view, it[0], it[1], w, h)
                val at = Offset(p[0].toFloat(), p[1].toFloat())
                drawCircle(Color(0xff4fc3f7), 4.dp.toPx(), at)
                drawCircle(Color.White, 4.dp.toPx(), at, style = Stroke(2f))
            }
            rulerOrigin?.let { origin ->
                val p = MapMath.toScreen(key.view, origin.lat, origin.lon, w, h)
                val point = Offset(p[0].toFloat(), p[1].toFloat())
                for (color in listOf(Color.Black, Color.Yellow)) {
                    val width = if (color == Color.Black) 5f else 2f
                    drawLine(color, point, center, width)
                    drawCircle(color, 8f, point, style = Stroke(width))
                }
            }
        }
        Plate(Modifier.align(Alignment.TopCenter).padding(top = 12.dp).widthIn(max = 150.dp)) {
            val flag = when {
                frame == null -> ""
                rulerOrigin == null && offlinePosition == null && loopSize == null &&
                    frame.key != key && frame.key.pinned(frame.body) != key -> "Prior "
                !key.observed && ageFlag != "Saved " -> "Valid "
                else -> ageFlag
            }
            Caption(label, true)
            Caption(
                if (key.source == "l2")
                    key.field.uppercase() +
                        (b?.takeIf { it.has("angle") }
                            ?.let { " ${decimal(it.optDouble("angle"))}°" } ?: "")
                else if (frame?.key?.rainfall == true) flag + fields.getValue(frame.key.field)
                else fields.getValue(key.field)
            )
            if (b != null) {
                val prefix = when {
                    frame.key.accumulation -> "End "
                    frame.key.rainfall -> ""
                    else -> flag
                }
                Caption(prefix + stamp(b.getLong("valid")))
                if (observed != null) Caption("Obs REF · " + WatchTime.time(observed), true)
            }
        }
        Plate(Modifier.align(Alignment.BottomCenter).padding(bottom = 12.dp).widthIn(max = 156.dp)) {
            if (frame != null && b != null && mode in listOf(EW, NS)) {
                Caption(frame.key.sampleLabel(frame.indices, key.view, b), true)
            }
            status?.let { Caption(it) }
            if (status != null && b != null && !key.observed) {
                val prefix = if (ageFlag == "Old run ") ageFlag else "Run "
                Caption(prefix + stamp(b.getLong("run")))
            }
            if (rulerOrigin != null) {
                if (b != null && !key.observed) {
                    val prefix = if (ageFlag == "Old run ") ageFlag else "Run "
                    Caption(prefix + stamp(b.getLong("run")))
                }
                Caption(measure(rulerOrigin, key.view).label(rulerUnit), true)
            } else if (frame != null && b != null && status == null) {
                Canvas(Modifier.width(112.dp).height(5.dp)) {
                    val dx = size.width / 254f
                    for (i in 2..255) drawRect(
                        Color(frame.palette[i]),
                        Offset((i - 2) * dx, 0f),
                        Size(dx + 1, size.height),
                    )
                }
                Caption(if (frame.key.storm && frame.stormTarget == null) "No plotted cells"
                    else if (frame.key.field == "lightning") "CG · 5 min"
                    else if (frame.key.rainfall) "Log · 0.25–${b.getInt("max")} ${b.getString("unit")}"
                    else "${b.get("min")}  ${b.optString("unit")}  ${b.get("max")}")
                if (!key.observed) {
                    val prefix = if (ageFlag == "Old run ") ageFlag else "Run "
                    Caption(prefix + stamp(b.getLong("run")))
                }
                if (key.field == "srv") Caption("${key.east} E · ${key.north} N m/s")
            }
            val position =
                if (loopSize != null && frame != null) frame.key.pinned(frame.body)
                else if (frame?.key == key) key.pinned(frame.body) else key
            Caption(
                when {
                    rulerOrigin != null -> "Ruler " + mode.removePrefix("Pan ")
                    offlinePosition != null -> if (mode=="Frames") "Saved $offlinePosition" else "Saved · $mode"
                    loopSize != null -> "▶ $loopSize/$loopTarget"
                    mode == TIME && position.run == 0L -> TIME
                    mode == TIME -> position.positionLabel()
                    else -> mode
                },
                true,
            )
        }
    }
}
