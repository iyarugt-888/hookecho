package io.hookecho.HookEcho.wear

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.*
import java.io.File
import kotlin.math.*
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

// USGS currently serves the two watch styles through 16. One extra display level
// also keeps the 600 px phone crop inside the v1 minimum span.
internal const val WATCH_MAX_ZOOM = 17.0

internal fun watchZoom(view: View, delta: Double) =
    view.copy(zoom = (view.zoom + delta).coerceIn(MapMath.MIN_ZOOM, WATCH_MAX_ZOOM))

internal fun mapSpan(view: View, width: Int): String {
    val metres = MapMath.metresPerPixel(view.lat, view.zoom) * width
    return when {
        metres < 1000 -> "${metres.roundToInt()} m"
        metres < 10000 -> "${decimal(metres/1000)} km"
        else -> "${(metres/1000).roundToInt()} km"
    }
}

internal data class BaseKey(val style: Basemap, val z: Int, val x: Int, val y: Int) {
    fun parent(levels: Int) = copy(z = z - levels, x = x shr levels, y = y shr levels)
}

internal fun visibleTiles(view: View, size: IntSize) =
    if (size.width == 0 || size.height == 0) emptyList()
    else
        MapMath.tiles(view, size.width, size.height, 16).sortedBy {
            hypot(it.left + it.size / 2 - size.width / 2, it.top + it.size / 2 - size.height / 2)
        }

// Limit disk probes per miss. A higher zoom number is a more detailed tile.
internal fun cachedBase(id: BaseKey, available: (BaseKey) -> Boolean): BaseKey? {
    for (up in 0..minOf(3, id.z)) {
        val key = id.parent(up)
        if (available(key)) return key
    }
    return null
}

private object TileStore {
    private val memory =
        object : LruCache<BaseKey, Bitmap>(12 * 1024 * 1024) {
            override fun sizeOf(key: BaseKey, value: Bitmap) = value.byteCount
        }
    private val slots = Semaphore(2)
    private val diskSlots = Semaphore(2)

    fun held(id: BaseKey): Bitmap? = memory.get(id)

    private fun decode(bytes: ByteArray): Bitmap? {
        val opt = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opt)
        if (opt.outWidth != 256 || opt.outHeight != 256) return null
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    }

    @Synchronized
    private fun write(file: File, bytes: ByteArray) {
        val dir = file.parentFile ?: return
        dir.mkdirs()
        val tmp = File.createTempFile("tile", ".tmp", dir)
        try {
            tmp.writeBytes(bytes)
            check(tmp.renameTo(file))
        } finally {
            tmp.delete()
        }
        var total = 0L
        dir.listFiles()
            ?.sortedByDescending { it.lastModified() }
            ?.forEachIndexed { i, f ->
                total += f.length()
                if (i >= 128 || total > 8 * 1024 * 1024) f.delete()
            }
    }

    // Recover context before starting a potentially slow network request. A cached
    // parent is a temporary backdrop only and never satisfies an exact tile request.
    suspend fun restore(dir: File, id: BaseKey): BaseKey? =
        withContext(Dispatchers.IO) {
            diskSlots.withPermit {
                cachedBase(id) { key ->
                    if (held(key) != null) return@cachedBase true
                    val url = key.style.tileUrl(key.z, key.x, key.y) ?: return@cachedBase false
                    val file = File(dir, digest(url.toByteArray()))
                    val bitmap = runCatching {
                        if (file.length() in 1..262144L &&
                            System.currentTimeMillis() - file.lastModified() in 0..604800000L)
                            decode(file.readBytes())
                        else null
                    }.getOrNull() ?: return@cachedBase false
                    memory.put(key, bitmap)
                    true
                }
            }
        }

    suspend fun load(dir: File, id: BaseKey) =
        withContext(Dispatchers.IO) {
            if (held(id) != null) return@withContext true
            val url = id.style.tileUrl(id.z, id.x, id.y) ?: return@withContext false
            val file = File(dir, digest(url.toByteArray()))
            slots.withPermit {
                ensureActive()
                if (held(id) != null) return@withPermit true
                val bytes =
                    runCatching {
                            Level3.get(url, maxBytes = 262144, connectMs = 4500, readMs = 6500)
                        }
                        .getOrNull() ?: return@withPermit false
                val bmp = decode(bytes) ?: return@withPermit false
                memory.put(id, bmp)
                runCatching { write(file, bytes) }
                true
            }
        }
}

private fun DrawScope.paintTile(
    bitmap: Bitmap,
    left: Double,
    top: Double,
    side: Double,
    dim: ColorFilter,
    part: MapMath.Part? = null,
) {
    val n = bitmap.width / (part?.span ?: 1)
    if (n <= 0) return
    val x = left.roundToInt()
    val y = top.roundToInt()
    drawImage(
        bitmap.asImageBitmap(),
        srcOffset = IntOffset((part?.col ?: 0) * n, (part?.row ?: 0) * n),
        srcSize = IntSize(n, n),
        dstOffset = IntOffset(x, y),
        dstSize = IntSize((left + side).roundToInt() - x, (top + side).roundToInt() - y),
        colorFilter = dim,
        filterQuality = FilterQuality.Low,
    )
}

// Draw retained higher-resolution quadrants while zooming out, even when there
// is no coarser tile. Keep the fallback search bounded to two child levels.
internal fun <T> childTiles(
    id: BaseKey,
    depth: Int,
    fetch: (BaseKey) -> T?,
    paint: (T, Int, Int, Int) -> Unit,
) {
    fun visit(key: BaseKey, n: Int, x: Int, y: Int) {
        for (dy in 0..1) for (dx in 0..1) {
            val child = key.copy(z = key.z + 1, x = key.x * 2 + dx, y = key.y * 2 + dy)
            val tile = fetch(child)
            if (tile != null) paint(tile, n, x * 2 + dx, y * 2 + dy)
            else if (n < (1 shl depth) && child.z < 16) visit(child, n * 2, x * 2 + dx, y * 2 + dy)
        }
    }
    if (id.z < 16 && depth > 0) visit(id, 2, 0, 0)
}

internal typealias TileReader = (Basemap, Int, Int, Int) -> Bitmap?

/** The waits before each try at a tile: quick at first, then once a minute for as long as it is on screen and missing. */
internal fun tileWaits() = sequenceOf(0L, 1200L, 5000L, 20000L) + generateSequence(60_000L) { it }

@Composable
internal fun MapBackdrop(
    view: View,
    style: Basemap,
    fixture: TileReader? = null,
    cached: TileReader? = null,
    version: Int = 0,
) {
    if (style == Basemap.None) {
        Box(Modifier.fillMaxSize().background(Color(0xff07101b)))
        return
    }
    val context = LocalContext.current
    val shown = screenLifecycle()
    val dir = remember(context) { File(context.cacheDir, "usgs-v1") }
    var size by remember { mutableStateOf(IntSize.Zero) }
    val placements = remember(view, size) { visibleTiles(view, size) }
    var revision by remember { mutableIntStateOf(0) }
    val failed = remember { mutableStateMapOf<BaseKey, Boolean>() }
    var retry by remember { mutableIntStateOf(0) }
    if (failed.isNotEmpty()) {
        val host = androidx.compose.ui.platform.LocalView.current
        DisposableEffect(host) {
            val focus =
                android.view.ViewTreeObserver.OnWindowFocusChangeListener { if (it) retry++ }
            host.viewTreeObserver.addOnWindowFocusChangeListener(focus)
            onDispose {
                if (host.viewTreeObserver.isAlive)
                    host.viewTreeObserver.removeOnWindowFocusChangeListener(focus)
            }
        }
    }
    if (fixture == null)
        for (t in placements) {
            val id = BaseKey(style, t.z, t.x, t.y)
            key(id) {
                DisposableEffect(Unit) { onDispose { failed.remove(id) } }
                // Jobs survive fractional zoom, but queued work leaves with its tile.
                LaunchedEffect(retry) {
                    if (TileStore.held(id) != null) {
                        failed.remove(id)
                        revision++
                        return@LaunchedEffect
                    }
                    val restored = TileStore.restore(dir, id)
                    if (restored != null) revision++
                    if (restored == id) {
                        failed.remove(id)
                        return@LaunchedEffect
                    }
                    delay(85)
                    for (wait in tileWaits()) {
                        shown.shownDelay(wait)
                        if (TileStore.load(dir, id)) {
                            failed.remove(id)
                            revision++
                            return@LaunchedEffect
                        }
                        failed[id] = true
                        if (
                            wait == 0L && id.z >= 2 &&
                                MapMath.ancestor(id.z, id.x, id.y, 8) { z, x, y ->
                                    TileStore.held(BaseKey(style, z, x, y))
                                } == null
                        ) {
                            if (TileStore.load(dir, id.parent(2))) revision++
                        }
                    }
                }
            }
        }
    val dim =
        remember(style) {
            ColorFilter.colorMatrix(
                ColorMatrix().apply {
                    if (style == Basemap.Topo) setToScale(.42f, .45f, .5f, 1f)
                    else setToScale(.6f, .6f, .6f, 1f)
                }
            )
        }
    Box(Modifier.fillMaxSize().background(Color(0xff091724)).onSizeChanged { size = it }) {
        Canvas(Modifier.fillMaxSize().graphicsLayer()) {
            @Suppress("UNUSED_EXPRESSION") (revision + version)
            fun lookup(k: BaseKey) =
                if (fixture == null) TileStore.held(k) else cached?.invoke(style, k.z, k.x, k.y)
            for (t in
                placements.ifEmpty {
                    visibleTiles(view, IntSize(this.size.width.toInt(), this.size.height.toInt()))
                }) {
                val id = BaseKey(style, t.z, t.x, t.y)
                val bmp = if (fixture != null) fixture(style, t.z, t.x, t.y) else lookup(id)
                if (bmp != null) {
                    paintTile(bmp, t.left, t.top, t.size, dim)
                    continue
                }
                val parent =
                    MapMath.ancestor(t.z, t.x, t.y, 8) { z, x, y ->
                        lookup(BaseKey(style, z, x, y))
                    }
                if (parent != null)
                    paintTile(parent.first, t.left, t.top, t.size, dim, parent.second)
                else {
                    val grid = Color(0xff203749)
                    for (i in 0..3) {
                        val x = (t.left + i * t.size / 4).toFloat()
                        val y = (t.top + i * t.size / 4).toFloat()
                        drawLine(
                            grid,
                            Offset(x, t.top.toFloat()),
                            Offset(x, (t.top + t.size).toFloat()),
                        )
                        drawLine(
                            grid,
                            Offset(t.left.toFloat(), y),
                            Offset((t.left + t.size).toFloat(), y),
                        )
                    }
                }
                childTiles(id, 2, ::lookup) { part, n, x, y ->
                    val side = t.size / n
                    paintTile(part, t.left + x * side, t.top + y * side, side, dim)
                }
            }
        }
        if (failed.isNotEmpty())
            Box(Modifier.align(Alignment.CenterStart).padding(start = 6.dp)) { Plate { Caption("Map gaps") } }
    }
}
