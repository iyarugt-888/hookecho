package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import io.hookecho.HookEcho.PointLink
import java.io.File
import java.time.Instant
import kotlin.math.log2
import kotlinx.coroutines.*
import org.json.JSONObject

internal data class LocalFrame(val key: WeatherKey, val valid: Long, val generated: Long) {
    val title
        get() =
            when (key.source) {
                "l2" -> "${key.site} ${key.field.uppercase()}"
                "goes" -> "NOAA · ${key.satelliteId.uppercase()} IR"
                "storm", "mrms" -> "MRMS · ${fields[key.field]}"
                else -> "${modelNames[key.source]} · ${fields[key.field]}"
            }

    val date
        get() = WatchTime.date(Instant.ofEpochSecond(valid))

    val group
        get() = key.copy(lead = 0)
}

// Read existing cache files without allocating bitmaps. Never invent a missing run or viewport.
internal fun localFrame(b: JSONObject, now: Long): LocalFrame? =
    runCatching {
            if (!b.has("pixels") || b.getLong("requestedRun") == 0L) return@runCatching null
            val zoom =
                if (b.has("_watchZoom")) b.getDouble("_watchZoom")
                else log2(600.0 / (256 * b.getDouble("span")))
            require(zoom in MapMath.MIN_ZOOM..WATCH_MAX_ZOOM)
            val key =
                WeatherKey(
                    View(b.getDouble("lat"), b.getDouble("lon"), zoom),
                    b.getString("site"),
                    b.getString("source"),
                    b.getString("field"),
                    run = b.getLong("requestedRun"),
                    lead = b.getInt("lead"),
                    size = b.getInt("size"),
                    east = b.getInt("east"),
                    north = b.getInt("north"),
                )
            require(
                key.field in fields &&
                    PointLink.valid(key.request(), key.service) &&
                    key.matches(b, now)
            )
            LocalFrame(key, b.getLong("valid"), b.getLong("now"))
        }
        .getOrNull()

internal fun localSeries(items: List<LocalFrame>): List<List<LocalFrame>> =
    items
        .sortedByDescending { it.generated }
        .groupBy { it.group }
        .values
        .map { series ->
            series
                .distinctBy { if (it.key.source == "l2") it.key.lead.toLong() else it.valid }
                .sortedWith(compareBy({ it.valid }, { it.key.lead }))
        }

private fun File.readBody(): JSONObject {
    require(length() in 1..PointLink.MAX_FRAME.toLong())
    return JSONObject(readText())
}

internal fun scanFrames(dir: File, now: Long): List<List<LocalFrame>> {
    val entries =
        dir.listFiles()
            ?.filter { it.name.length == 64 }
            ?.sortedByDescending { it.lastModified() }
            ?.take(40)
            .orEmpty()
    return localSeries(
        entries.mapNotNull { f ->
            runCatching {
                    val meta = localFrame(f.readBody(), now) ?: return@runCatching null
                    meta.takeIf { f.name == digest(it.key.toString().toByteArray()) }
                }
                .getOrNull()
        }
    )
}

internal fun MutableList<Row>.savedRow(title: String, date: String, point: String, open: () -> Unit) {
    add {
        CrownChip(
            onClick = open,
            label = { Text(title, fontSize = 12.sp) },
            secondaryLabel = {
                Text("$date\n$point", fontSize = 11.sp, color = Color(0xffa9d7e9))
            },
            colors = ChipDefaults.secondaryChipColors(),
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

internal fun recentRows(series: List<List<LocalFrame>>?, open: (List<LocalFrame>) -> Unit) =
    buildList<Row> {
        add { ListHeader { Text("Recent maps") } }
        if (series == null) info("Reading cache…")
        else if (series.isEmpty()) info("No frames saved yet. Open a phone map first.")
        else
            for (frames in series) {
                val f = frames.last()
                val point = formatPoint(f.key.view.lat, f.key.view.lon)
                val count = if (frames.size == 1) "" else " · ×${frames.size}"
                savedRow(f.title, "${f.date}$count", point) { open(frames) }
            }
        info("Offline · local time · cache may be cleared by the system")
    }

internal fun cacheFiles(dir: File): List<File> {
    val digest = Regex("[0-9a-f]{64}")
    return dir.listFiles().orEmpty().filter { it.isFile && digest.matches(it.name) }
}

@Composable
internal fun RecentMaps(back: () -> Unit) {
    val context = LocalContext.current
    val dir = remember { File(context.cacheDir, "weather-v1") }
    var series by remember { mutableStateOf<List<List<LocalFrame>>?>(null) }
    var group by remember { mutableStateOf<List<LocalFrame>?>(null) }
    val holder = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
    var bytes by remember { mutableLongStateOf(0L) }
    var confirm by remember { mutableStateOf(false) }
    var clear by remember { mutableIntStateOf(0) }
    var working by remember { mutableStateOf(false) }
    LaunchedEffect(clear) {
        working = true
        val result = withContext(Dispatchers.IO) {
            if (clear > 0) cacheFiles(dir).forEach { it.delete() }
            scanFrames(dir, Instant.now().epochSecond) to cacheFiles(dir).sumOf { it.length() }
        }
        series = result.first
        bytes = result.second
        working = false
    }
    val selected = group
    if (selected == null) {
        holder.SaveableStateProvider("recent") {
            WeatherMenu(
                "recent",
                recentRows(series) { group = it } +
                    buildList<Row> {
                        if (!working && bytes > 0L) {
                            if (confirm) {
                                pick("Cancel", "Keep maps") { confirm = false }
                                pick("Confirm clear", "All offline phone maps") {
                                    confirm = false
                                    group = null
                                    series = null
                                    clear++
                                }
                            } else pick("Clear map cache", "${decimal(bytes / 1048576.0)} MiB · phone maps") { confirm = true }
                        }
                        pick("Back", "Phone analysis", back)
                    },
                back,
            )
        }
    } else {
        OfflineMap(selected, dir) { group = null }
    }
}

@Composable
private fun OfflineMap(series: List<LocalFrame>, dir: File, exit: () -> Unit) {
    var index by remember { mutableIntStateOf(series.lastIndex) }
    val meta = series[index]
    var view by remember { mutableStateOf(meta.key.view) }
    var frame by remember { mutableStateOf<WeatherResult?>(null) }
    var status by remember { mutableStateOf<String?>("Reading cache…") }
    var controls by remember { mutableStateOf(false) }
    var playing by remember { mutableStateOf(false) }
    var mode by remember { mutableStateOf(if (series.size > 1) "Frames" else EW) }
    val tick = rememberTick()
    val steps = remember(mode) { CrownSteps(FRAME_STEP_PX) }
    val window = androidx.compose.ui.platform.LocalView.current
    fun back() {
        when {
            controls -> controls = false
            playing -> playing = false
            else -> exit()
        }
    }
    BackHandler { back() }
    // Match the live map memory budget. Cache only the active series and release it on exit.
    val decoded = remember {
        android.util.LruCache<Int, WeatherResult>(
            when (meta.key.size) {
                384 -> 3
                256 -> 6
                else -> 12
            }
        )
    }
    LaunchedEffect(index) {
        decoded.get(index)?.let {
            frame = it
            status = null
            return@LaunchedEffect
        }
        status = "Reading cache…"
        val loaded =
            withContext(Dispatchers.IO) {
                runCatching {
                        val b = File(dir, digest(meta.key.toString().toByteArray())).readBody()
                        require(localFrame(b, Instant.now().epochSecond) == meta)
                        WeatherResult(meta.key, b, true)
                    }
                    .getOrNull()
            }
        if (loaded != null) decoded.put(index, loaded)
        frame = loaded
        status = if (loaded == null) "Frame unavailable" else null
        if (loaded == null) playing = false
    }
    LaunchedEffect(playing, index, status) {
        if (playing && status == null) {
            delay(1100)
            if (window.hasWindowFocus()) index = (index + 1) % series.size else playing = false
        }
    }
    var measuring by remember { mutableStateOf(false) }
    if (measuring && frame != null) {
        FrameRuler(requireNotNull(frame), view, Basemap.None) { measuring = false }
        return
    }
    if (controls) {
        val rows =
            buildList<Row> {
                add { ListHeader { Text("Offline") } }
                if (frame?.key == meta.key) pick("Measure", "Distance · bearing") {
                    controls = false
                    measuring = true
                }
                if (series.size > 1) {
                    pick("Frames", "${index+1} of ${series.size}") {
                        mode = "Frames"
                        controls = false
                    }
                    if (frame != null)
                        pick("Play", "Saved frames only") {
                            mode = "Frames"
                            playing = true
                            controls = false
                        }
                }
                for (m in listOf(EW, NS, ZOOM)) pick(m, "Offline map") {
                    mode = m
                    controls = false
                }
                pick("Recenter", formatPoint(meta.key.view.lat, meta.key.view.lon)) {
                    view = meta.key.view
                    controls = false
                }
                info(meta.title)
                info("Cursor " + formatPoint(view.lat, view.lon))
                info("Valid ${meta.date}")
                if (!meta.key.observed)
                    info("Run ${WatchTime.date(Instant.ofEpochSecond(meta.key.run))}")
                info("Saved data · no live updates")
                pick("Back", "Recent maps", exit)
            }
        WeatherMenu("offline", rows, ::back)
        return
    }
    fun menu() {
        playing = false
        controls = true
    }
    CrownInput(::menu, pinchStep = mapPinchStep(mode)) { px ->
        playing = false
        if (mode == "Frames") {
            val next = (index + steps.feed(px)).coerceIn(series.indices)
            if (next != index) {
                index = next
                tick()
            }
        } else view = view.adjust(mode, px)
    }
    WeatherFace(
        meta.key.copy(view = view),
        Basemap.None,
        frame?.takeIf { it.key == meta.key },
        mode,
        status,
        null,
        {
            playing = false
            view = it
        },
        ::menu,
        offlinePosition = "${index+1}/${series.size}",
    )
}
