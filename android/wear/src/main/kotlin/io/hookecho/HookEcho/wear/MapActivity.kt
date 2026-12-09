package io.hookecho.HookEcho.wear

import android.Manifest
import android.graphics.Bitmap
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.rotary.onRotaryScrollEvent
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Button
import androidx.wear.compose.material.ButtonDefaults
import androidx.wear.compose.material.MaterialTheme
import androidx.wear.compose.material.Text
import androidx.wear.compose.material.TimeText
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.time.Duration
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import kotlin.math.pow

/**
 * The watch's radar: a round, pannable map with the latest loop on it.
 *
 * Drag pans, the crown zooms (double tap zooms in), a tap reads the gate under the finger in the
 * product's own units. The two buttons at the bottom pause the loop and open the radar settings.
 * Swipe-to-dismiss is off for this activity (a pan would close it); the crown press leaves, and
 * the settings screens swipe away as usual.
 */
class MapActivity : ComponentActivity() {
    private val radar by lazy { Radar() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val sites = loadSites(this)
        // The tile and complication stay fresh from first launch, not only after a settings change.
        RefreshWorker.schedule(this, WatchSettings.load(this).refreshMin, replace = false)
        val askLocation = registerForActivityResult(ActivityResultContracts.RequestPermission()) { }
        setContent {
            MaterialTheme {
                WatchApp(
                    sites = sites,
                    radar = radar,
                    load = { WatchSettings.load(this) },
                    save = { s ->
                        WatchSettings.save(this, s)
                        RefreshWorker.schedule(this, s.refreshMin)
                    },
                    position = { lastPosition(this) },
                    askLocation = { askLocation.launch(Manifest.permission.ACCESS_COARSE_LOCATION) },
                    refreshNow = { RefreshWorker.runNow(this) },
                )
            }
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        radar.close()
    }
}

private enum class Screen { Map, Settings, Sites }

@Composable
private fun WatchApp(
    sites: List<Site>,
    radar: Radar,
    load: () -> WatchSettings,
    save: (WatchSettings) -> Unit,
    position: () -> DoubleArray?,
    askLocation: () -> Unit,
    refreshNow: () -> Unit,
) {
    var settings by remember { mutableStateOf(load()) }
    val update: (WatchSettings) -> Unit = { s ->
        settings = s
        save(s)
    }
    var screen by remember { mutableStateOf(Screen.Map) }
    val here = remember(settings.useLocation) { if (settings.useLocation) position() else null }
    val site = remember(settings.site, here, sites) {
        sites.firstOrNull { it.id == settings.site }
            ?: here?.let { Sites.nearest(sites, it[0], it[1], 1).firstOrNull() }
            ?: sites.firstOrNull { it.id == "KTLX" } ?: sites.first()
    }
    var view by remember(site.id) {
        mutableStateOf(
            if (!settings.lat.isNaN() && settings.site == site.id) View(settings.lat, settings.lon, settings.zoom)
            else View(site.lat, site.lon, settings.zoom),
        )
    }

    BackHandler(enabled = screen != Screen.Map) {
        screen = if (screen == Screen.Sites) Screen.Settings else Screen.Map
    }
    when (screen) {
        Screen.Map -> MapScreen(
            settings = settings,
            site = site,
            here = here,
            radar = radar,
            view = view,
            onPan = { dx, dy -> view = MapMath.pan(view, dx, dy) },
            onZoom = { dz -> view = MapMath.zoomBy(view, dz) },
            onViewSettled = { update(settings.copy(lat = it.lat, lon = it.lon, zoom = it.zoom, site = settings.site)) },
            onSettings = { screen = Screen.Settings },
            onToggleLoop = { update(settings.copy(loop = !settings.loop)) },
        )
        Screen.Settings -> SettingsScreen(
            settings = settings,
            site = site,
            onChange = update,
            onSites = { screen = Screen.Sites },
            onLocation = { on ->
                if (on) askLocation()
                update(settings.copy(useLocation = on))
            },
            onRefreshNow = refreshNow,
            onDismiss = { screen = Screen.Map },
        )
        Screen.Sites -> SitesScreen(
            sites = sites,
            around = here ?: doubleArrayOf(view.lat, view.lon),
            current = settings.site,
            onPick = { id ->
                // A new site recentres the map on it; "nearest" keeps following the watch.
                update(settings.copy(site = id, lat = Double.NaN, lon = Double.NaN))
                screen = Screen.Map
            },
            onDismiss = { screen = Screen.Settings },
        )
    }
}

/** Radar rasters are drawn at half the screen's resolution: a quarter of the work, still sharp. */
private const val RASTER_SCALE = 2

@Composable
private fun MapScreen(
    settings: WatchSettings,
    site: Site,
    here: DoubleArray?,
    radar: Radar,
    view: View,
    onPan: (Double, Double) -> Unit,
    onZoom: (Double) -> Unit,
    onViewSettled: (View) -> Unit,
    onSettings: () -> Unit,
    onToggleLoop: () -> Unit,
) {
    var size by remember { mutableStateOf(IntSize.Zero) }
    var loop by remember { mutableStateOf<Loop?>(null) }
    var dataVersion by remember { mutableIntStateOf(0) }
    var frame by remember { mutableIntStateOf(0) }
    var tilesVersion by remember { mutableIntStateOf(0) }
    var reading by remember { mutableStateOf<Pair<Offset, String>?>(null) }
    var status by remember { mutableStateOf("Loading ${site.id}…") }
    val tiles = remember { BasemapTiles { tilesVersion++ } }
    DisposableEffect(Unit) { onDispose { tiles.close() } }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }

    // Fetch, then keep the loop fresh while the map is open (a super-res scan lands every few
    // minutes; checking every two costs one listing request).
    LaunchedEffect(site.id, settings.velocity, settings.frames) {
        loop = null
        status = "Loading ${site.id}…"
        while (true) {
            val changed = withContext(Dispatchers.IO) { radar.load(site, settings.velocity, settings.frames) }
            if (changed) dataVersion++
            radar.problem?.let { status = it }
            delay(120_000)
        }
    }
    // Re-rasterise once the view has been still for a moment; until then the last loop is drawn
    // moved and scaled to the new view, so panning and zooming stay smooth.
    LaunchedEffect(view, size, dataVersion) {
        if (size.width == 0 || dataVersion == 0) return@LaunchedEffect
        delay(150)
        val l = withContext(Dispatchers.Default) {
            radar.render(view, size.width, size.height, RASTER_SCALE)
        }
        if (l != null) {
            loop = l
            frame = frame.coerceAtMost(l.frames.size - 1)
            status = ""
        }
        onViewSettled(view)
    }
    LaunchedEffect(loop?.frames?.size, settings.loop, settings.frameMs) {
        val n = loop?.frames?.size ?: return@LaunchedEffect
        if (!settings.loop || n < 2) {
            frame = n - 1
            return@LaunchedEffect
        }
        while (true) {
            delay(if (frame == n - 1) settings.frameMs * 3L else settings.frameMs.toLong())
            frame = (frame + 1) % n
        }
    }
    LaunchedEffect(reading) {
        if (reading != null) {
            delay(4000)
            reading = null
        }
    }

    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            .onSizeChanged { size = it }
            .onRotaryScrollEvent {
                onZoom(-it.verticalScrollPixels / 180.0)
                true
            }
            .focusRequester(focus)
            .focusable()
            .pointerInput(site.id) {
                detectDragGestures { change, drag ->
                    change.consume()
                    onPan(drag.x.toDouble(), drag.y.toDouble())
                }
            }
            .pointerInput(loop, frame, view, settings.velocity, settings.speedUnit) {
                detectTapGestures(
                    onDoubleTap = { onZoom(1.0) },
                    onTap = { p ->
                        val l = loop ?: return@detectTapGestures
                        val ll = MapMath.fromScreen(view, p.x.toDouble(), p.y.toDouble(), size.width, size.height)
                        val at = MapMath.toScreen(l.view, ll[0], ll[1], size.width, size.height)
                        val raw = radar.reading(
                            frame,
                            (at[0] / RASTER_SCALE).toInt(),
                            (at[1] / RASTER_SCALE).toInt(),
                        )
                        val km = MapMath.km(site.lat, site.lon, ll[0], ll[1])
                        reading = p to "${formatReading(raw, l.velocity, settings.speedUnit)}\n%.0f km from ${site.id}".format(km)
                    },
                )
            },
    ) {
        MapFace(settings, site, here, view, loop, frame, { s, z, x, y -> tiles.get(s, z, x, y) }, tilesVersion, reading, status, onSettings, onToggleLoop)
    }
}

/**
 * Everything the map draws, with no effects of its own: the basemap, the radar frame (moved and
 * scaled from the view it was rendered for), the site and position markers, the gate reading, the
 * caption and the two buttons. Split out so it can be rendered off-device (`MapFaceScreenshotTest`).
 */
@Composable
fun MapFace(
    settings: WatchSettings,
    site: Site,
    here: DoubleArray?,
    view: View,
    loop: Loop?,
    frame: Int,
    tile: (Basemap, Int, Int, Int) -> Bitmap?,
    tilesVersion: Int,
    reading: Pair<Offset, String>?,
    status: String,
    onSettings: () -> Unit,
    onToggleLoop: () -> Unit,
    // Fixed only by the screenshot test, so its image does not depend on the wall clock.
    now: Instant? = null,
    clockText: String? = null,
) {
    Box(Modifier.fillMaxSize()) {
            Canvas(Modifier.fillMaxSize()) {
                val w = size.width.toInt()
                val h = size.height.toInt()
                if (w == 0) return@Canvas
                @Suppress("UNUSED_EXPRESSION") tilesVersion
                val dim = if (settings.basemap == Basemap.Topo) {
                    ColorFilter.colorMatrix(ColorMatrix().apply { setToScale(0.42f, 0.45f, 0.5f, 1f) })
                } else {
                    ColorFilter.colorMatrix(ColorMatrix().apply { setToScale(0.6f, 0.6f, 0.6f, 1f) })
                }
                for (t in MapMath.tiles(view, w, h)) {
                    val bmp = tile(settings.basemap, t.z, t.x, t.y) ?: continue
                    drawImage(
                        bmp.asImageBitmap(),
                        dstOffset = IntOffset(t.left.toInt(), t.top.toInt()),
                        dstSize = IntSize(Math.ceil(t.size).toInt() + 1, Math.ceil(t.size).toInt() + 1),
                        colorFilter = dim,
                        filterQuality = FilterQuality.Low,
                    )
                }
                loop?.let { l ->
                    val img = l.frames.getOrNull(frame.coerceIn(0, l.frames.size - 1)) ?: return@let
                    val f = 2.0.pow(view.zoom - l.view.zoom)
                    val c = MapMath.toScreen(view, l.view.lat, l.view.lon, w, h)
                    val dw = w * f
                    val dh = h * f
                    drawImage(
                        img.asImageBitmap(),
                        dstOffset = IntOffset((c[0] - dw / 2).toInt(), (c[1] - dh / 2).toInt()),
                        dstSize = IntSize(dw.toInt(), dh.toInt()),
                        alpha = settings.opacity,
                        filterQuality = FilterQuality.Low,
                    )
                }
                val s = MapMath.toScreen(view, site.lat, site.lon, w, h)
                drawCircle(Color.White, 4.dp.toPx(), Offset(s[0].toFloat(), s[1].toFloat()))
                drawCircle(Color.Black, 4.dp.toPx(), Offset(s[0].toFloat(), s[1].toFloat()), style = Stroke(1.5f))
                here?.let {
                    val m = MapMath.toScreen(view, it[0], it[1], w, h)
                    drawCircle(Color(0xFF4FC3F7), 5.dp.toPx(), Offset(m[0].toFloat(), m[1].toFloat()))
                    drawCircle(Color.White, 5.dp.toPx(), Offset(m[0].toFloat(), m[1].toFloat()), style = Stroke(2f))
                }
                reading?.let { (p, _) ->
                    drawCircle(Color.White, 7.dp.toPx(), p, style = Stroke(2f))
                }
            }
            if (clockText == null) {
                TimeText()
            } else {
                TimeText(
                    timeSource = object : androidx.wear.compose.material.TimeSource {
                        override val currentTime: String
                            @Composable get() = clockText
                    },
                )
            }
            reading?.let { (_, text) ->
                Text(
                    text,
                    Modifier
                        .align(Alignment.TopCenter)
                        .padding(top = 34.dp)
                        .background(Color(0xCC000000), RoundedCornerShape(10.dp))
                        .padding(horizontal = 10.dp, vertical = 4.dp),
                    fontSize = 13.sp,
                    textAlign = TextAlign.Center,
                    color = Color.White,
                )
            }
            Column(
                Modifier.align(Alignment.BottomCenter).padding(bottom = 10.dp).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    status.ifEmpty { caption(site, settings.velocity, loop?.times?.getOrNull(frame), now ?: Instant.now()) },
                    fontSize = 11.sp,
                    color = Color.White,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .background(Color(0x99000000), RoundedCornerShape(8.dp))
                        .padding(horizontal = 8.dp, vertical = 2.dp),
                )
                Spacer(Modifier.height(4.dp))
                Row(horizontalArrangement = Arrangement.Center) {
                    Button(
                        onClick = onToggleLoop,
                        modifier = Modifier.size(ButtonDefaults.ExtraSmallButtonSize),
                        colors = ButtonDefaults.secondaryButtonColors(),
                    ) { Text(if (settings.loop) "❚❚" else "▶", fontSize = 12.sp) }
                    Spacer(Modifier.width(8.dp))
                    Button(
                        onClick = onSettings,
                        modifier = Modifier.size(ButtonDefaults.ExtraSmallButtonSize),
                        colors = ButtonDefaults.secondaryButtonColors(),
                    ) { Text("⚙", fontSize = 14.sp) }
                }
            }
    }
}

private val hhmm = DateTimeFormatter.ofPattern("HH:mm'Z'").withZone(ZoneOffset.UTC)

/** "KTLX · REF · 21:04Z · 3 min" — what, which product, when, and how old. */
fun caption(site: Site, velocity: Boolean, time: Instant?, now: Instant = Instant.now()): String {
    val product = if (velocity) "VEL" else "REF"
    if (time == null) return "${site.id} · $product"
    val age = Duration.between(time, now).toMinutes().coerceAtLeast(0)
    return "${site.id} · $product · ${hhmm.format(time)} · ${age} min"
}
