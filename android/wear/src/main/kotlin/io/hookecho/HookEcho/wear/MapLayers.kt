package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.*
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import java.time.Instant
import kotlin.math.pow

/** The main map keeps the camera and the last radar scan while the phone supplies a grid. */
internal class RadarContext(
    val here: DoubleArray?,
    val opacity: Float,
    val scan: Loop?,
    val camera: (View) -> Unit,
    val layers: () -> Unit,
)

internal fun radarComparison(key: WeatherKey, scan: Loop?, now: Long): Instant? {
    if (
        scan == null ||
            (key.observed && !key.satellite) ||
            key.field == "refc" ||
            scan.product != Product.Reflectivity ||
            scan.view != key.view ||
            scan.site.id != key.site ||
            scan.times.size != scan.frames.size
    )
        return null
    return scan.times.lastOrNull()?.takeIf { now - it.epochSecond in 0..900 }
}

internal fun DrawScope.drawScan(loop: Loop, frame: Int, view: View, alpha: Float) {
    val image = loop.frames.getOrNull(frame) ?: return
    val scale = 2.0.pow(view.zoom - loop.view.zoom)
    val centre =
        MapMath.toScreen(
            view,
            loop.view.lat,
            loop.view.lon,
            size.width.toInt(),
            size.height.toInt(),
        )
    val w = maxOf(1.0, loop.width * scale)
    val h = maxOf(1.0, loop.height * scale)
    drawImage(
        image.asImageBitmap(),
        dstOffset = IntOffset((centre[0] - w / 2).toInt(), (centre[1] - h / 2).toInt()),
        dstSize = IntSize(w.toInt(), h.toInt()),
        alpha = alpha,
        filterQuality = FilterQuality.Low,
    )
}

internal fun layerRows(
    source: String?,
    shortcut: MapShortcut?,
    previous: WeatherKey?,
    archive: Boolean,
    choose: (String) -> Unit,
    show: (MapShortcut) -> Unit,
    resume: () -> Unit,
    radar: () -> Unit,
) =
    buildList<Row> {
        add {
            ListHeader { Text(if (source == null) "Map layers" else if (source == "storm") "MRMS storms" else modelNames[source] ?: "MRMS") }
        }
        if (source == null) {
            pick("HRRR radar", "Simulated · hourly") { show(MapShortcut("hrrr", "refc")) }
            pick(if (archive) "Archive radar" else "Radar only", "Standalone", radar)
            if (previous != null)
                pick(
                    "Resume " + (if (previous.satellite) "GOES" else modelNames[previous.source] ?: "MRMS"),
                    fields.getValue(previous.field) + " · " + previous.positionLabel(),
                    resume,
                )
            if (shortcut != null && shortcut.id != "hrrr/refc")
                pick("★ " + shortcut.name, fields.getValue(shortcut.field)) { show(shortcut) }
            for ((id, name) in modelNames) {
                if (id == "hrrr15") pick(name, "Simulated radar") { show(MapShortcut(id, "refc")) }
                else pick(name, "Forecast fields") { choose(id) }
            }
            pick("GOES infrared", "NOAA · 5 min scans") { show(MapShortcut("goes", "ir")) }
            pick("Storm analysis", "Lightning · hail · tops") { choose("storm") }
            pick("MRMS mosaic", "Radar · rain · totals") { choose("mrms") }
            info(
                "Phone data · large downloads possible. Forecasts use their own time, independent of radar archive."
            )
        } else {
            for (field in mapProducts(source)) pick(
                fields.getValue(field),
                when {
                    source == "storm" -> stormLayers.getValue(field).description
                    field in rainFields -> rainDescription(field)
                    source == "mrms" -> "Observed mosaic"
                    field == "refc" -> "Simulated radar"
                    else -> "Forecast"
                },
            ) {
                show(MapShortcut(source, field))
            }
        }
    }

@Composable
internal fun MapLayers(
    view: View,
    site: String,
    settings: WatchSettings,
    here: DoubleArray?,
    scan: Loop?,
    previous: WeatherKey?,
    save: (WeatherKey) -> Unit,
    camera: (View) -> Unit,
    radar: () -> Unit,
    quick: Boolean = false,
) {
    val context = LocalContext.current
    val prefs = remember {
        context.getSharedPreferences(ANALYSIS_PREFS, android.content.Context.MODE_PRIVATE)
    }
    var shortcut by remember {
        mutableStateOf(MapShortcut.parse(prefs.getString("shortcut", null)))
    }
    var source by remember { mutableStateOf<String?>(null) }
    var active by remember { mutableStateOf(
        if (quick) previous?.copy(view = view, site = site) ?: WeatherKey(view, site, "hrrr", "refc")
        else null
    ) }
    var selecting by remember { mutableStateOf(!quick) }
    fun back() {
        when {
            !selecting -> radar()
            source != null -> source = null
            active != null -> selecting = false
            else -> radar()
        }
    }
    BackHandler { back() }
    if (selecting) {
        fun load(k: WeatherKey) {
            active = k.copy(view = view, site = site)
            source = null
            selecting = false
        }
        val rows =
            layerRows(
                source,
                shortcut,
                previous,
                settings.archive != null,
                { source = it },
                { load(it.open(view, site)) },
                { previous?.let(::load) },
                radar,
            )
        WeatherMenu(source ?: "layers", rows, ::back)
        return
    }
    val current = active ?: return
    WeatherMap(
        current,
        settings.basemap,
        null,
        shortcut,
        { next ->
            shortcut = next
            prefs.edit().putString("shortcut", next?.id).apply()
        },
        radar,
        RadarContext(here, settings.opacity, scan, { camera(it) }, { selecting = true }),
    ) { selected ->
        active = selected
        save(selected)
    }
}

/** Candidate leads for the pinned cycle. Only the selected lead requests a frame. */
internal fun WeatherKey.timeline(available: List<Int>? = null): List<WeatherKey> =
    if (run == 0L || (!storm && !satellite && !accumulation && source !in modelNames)) emptyList()
    else (available ?: (range step step).toList()).map { copy(lead = it) }

internal fun timeRows(selected: WeatherKey, available: List<Int>? = null, choose: (WeatherKey) -> Unit) =
    buildList<Row> {
        for (candidate in selected.timeline(available)) {
            val valid = candidate.run + candidate.lead * 60L
            val marker = if (candidate.lead == selected.lead) " · Selected" else ""
            pick(stamp(valid), candidate.positionLabel() + marker) { choose(candidate) }
        }
        info(if (available != null) "Published hours only · reopen Run for updates." else if (selected.storm) "MRMS · nearest scan within 90 seconds." else if (selected.satellite) "Approximate scan midpoints. Gaps are possible." else if (selected.accumulation) "Pass 2 · estimated totals ending at the listed times." else "Availability varies by run. Only the selected frame is requested.")
    }
