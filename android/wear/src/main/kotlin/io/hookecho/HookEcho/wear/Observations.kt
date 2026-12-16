package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import java.time.Instant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

@Composable
internal fun Observations(
    lat: Double,
    lon: Double,
    now: Instant,
    unit: SpeedUnit,
    dismiss: () -> Unit,
    show: (Double, Double) -> Unit,
    publish: (List<StationReport>) -> Unit = {},
    forecast: (Double, Double) -> Unit,
) {
    val context = LocalContext.current
    val origin = View(lat, lon, 8.0)
    val key = "w" + Integer.toHexString(listOf(lat, lon).hashCode())
    val archive = remember(origin, unit) { StationArchive(context.filesDir, origin, unit) }
    var retry by remember(archive) { mutableIntStateOf(0) }
    var status by remember(archive) { mutableStateOf<String?>("Reading cache…") }
    var batches by remember(archive) { mutableStateOf(emptyList<StationBatch>()) }
    val latest by rememberUpdatedState(now)
    LaunchedEffect(archive, retry) {
        if (batches.isEmpty())
            batches = withContext(Dispatchers.IO) { archive.load(latest.epochSecond) }
        val previous = batches.lastOrNull()
        if (retry == 0 && previous != null && latest.epochSecond - previous.fetched in 0..299) {
            status = null
            return@LaunchedEffect
        }
        val point = JSONObject().put("id", key).put("lat", lat).put("lon", lon)
        PointClient.exchange(context, point, "metar", false, { status = it }) { body ->
            if (body.optString("id") != key) return@exchange false
            val updated =
                withContext(Dispatchers.IO) {
                    archive.merge(batches, body, Instant.now().epochSecond)?.also {
                        runCatching { archive.save(it) }
                    }
                } ?: return@exchange false
            batches = updated
            true
        }
    }
    val data = batches.lastOrNull()?.rows.orEmpty()
    LaunchedEffect(batches) { if (batches.isNotEmpty()) publish(data) }
    // Keep the displayed stations stable if a background reply arrives during inspection.
    var frozen by remember(archive) { mutableStateOf(emptyList<StationBatch>()) }
    var index by remember { mutableIntStateOf(0) }
    var plot by remember { mutableStateOf(false) }
    var detail by remember { mutableStateOf(false) }
    var chart by remember { mutableStateOf<StationField?>(null) }
    val holder = rememberSaveableStateHolder()
    fun back() {
        when {
            chart != null -> chart = null
            detail -> detail = false
            plot -> plot = false
            else -> dismiss()
        }
    }
    BackHandler { back() }
    val fixed = frozen.lastOrNull()?.rows.orEmpty()
    if (detail && index in fixed.indices) {
        val r = fixed[index]
        val history =
            remember(frozen, index, now.epochSecond / 60) {
                stationHistory(frozen, r, now.epochSecond)
            }
        val field = chart
        if (field != null) {
            val lines = remember(field, history, unit) { field.lines(history, unit) }
            if (lines.isNotEmpty()) {
                ChartScreen(
                    r.station,
                    "METAR · past 24h",
                    lines,
                    field.unit(unit),
                    1,
                    null,
                    null,
                    ::back,
                )
                return
            }
        }
        holder.SaveableStateProvider("detail-${r.station}") {
            WeatherMenu(
                "station",
                stationRows(
                    origin,
                    r,
                    history,
                    now,
                    unit,
                    { chart = it },
                    { show(r.point.lat, r.point.lon) },
                    { forecast(r.point.lat, r.point.lon) },
                    ::back,
                ),
                ::back,
            )
        }
        return
    }
    if (plot && index in fixed.indices) {
        StationPlot(origin, fixed, index, now, unit, { index = it }, { detail = true }, ::back)
        return
    }
    val rows =
        buildList<Row> {
            add { ListHeader { Text("NOAA · METAR") } }
            if (data.isNotEmpty())
                pick("Station plot", "Wind · flight rules") {
                    frozen = batches
                    index = 0
                    plot = true
                }
            val refresh: Row = {
                ValueChip(
                    formatPoint(lat, lon),
                    status ?: if (data.isEmpty()) "No reports · retry" else "Refresh nearby",
                ) {
                    retry++
                }
            }
            if (status != null || data.isEmpty()) add(refresh)
            data.forEachIndexed { i, r ->
                add {
                    StationRow(r, now) {
                        frozen = batches
                        index = i
                        detail = true
                    }
                }
            }
            if (status == null && data.isNotEmpty()) add(refresh)
            if (data.isNotEmpty())
                info(
                    "North up · outer ring shows range from the query point. Green VFR, blue MVFR, red IFR, magenta LIFR, grey unknown. Dim marks are stale or future."
                )
            pick("Back", "Exit stations", dismiss)
        }
    holder.SaveableStateProvider("stations") { WeatherMenu("stations", rows, dismiss) }
}

internal fun stationRows(
    origin: View,
    r: StationReport,
    history: List<StationReport>,
    now: Instant,
    unit: SpeedUnit,
    chart: (StationField) -> Unit,
    show: () -> Unit,
    forecast: () -> Unit,
    back: () -> Unit,
) =
    buildList<Row> {
        add { ListHeader { Text("${r.station} · METAR") } }
        add {
            Column(Modifier.fillMaxWidth(.86f).padding(vertical = 5.dp)) {
                Text(
                    "${reportClock.format(r.time)} · ${r.age(now)}",
                    fontSize = 12.sp,
                    color = if (r.recent(now)) Color(0xFF95CBFF) else Color(0xFFFFC94D),
                )
                val temperatures =
                    listOfNotNull(
                        r.temp?.let { "${decimal(it)}°C" },
                        r.dew?.let { "Td ${decimal(it)}°C" },
                    )
                if (temperatures.isNotEmpty())
                    Text(temperatures.joinToString(" · "), fontSize = 13.sp)
                r.humidity?.let {
                    Text("RH ${decimal(it)}% · Δ ${decimal(r.temp!!-r.dew!!)}°C", fontSize = 12.sp)
                }
                Text(r.windLabel(unit), fontSize = 12.sp)
                r.category?.let { Text(it, color = flightColor(it), fontSize = 12.sp) }
            }
        }
        info(measure(origin, r.point).label("km") + " from query")
        info(
            "Observed " +
                java.time.format.DateTimeFormatter.ofPattern("MMM d HH:mm'Z'")
                    .withZone(java.time.ZoneOffset.UTC)
                    .format(r.time)
        )
        for (field in StationField.values()) {
            val lines = field.lines(history, unit)
            if (lines.any { it.values.filterNotNull().size >= 2 })
                pick(field.title, "24h · saved reports") { chart(field) }
        }
        info("Charts use reports collected here. Gaps over 90 min are left open.")
        pick("Show on radar", formatPoint(r.point.lat, r.point.lon), show)
        pick("Forecast here", r.station, forecast)
        info("Raw METAR")
        r.raw
            .ifBlank { "Raw report unavailable" }
            .chunked(80)
            .forEach { part ->
                add {
                    Text(part, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 12.dp))
                }
            }
        pick("Back", "Stations", back)
    }

@Composable
internal fun StationRow(report: StationReport, now: Instant, expand: () -> Unit) {
    val age = report.age(now)
    val recent = report.recent(now)
    val time = reportClock.format(report.time)
    CrownAction(expand)
    Column(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(Color(0xFF202124))
            .clickable(onClick = expand)
            .padding(horizontal = 14.dp, vertical = 7.dp)
    ) {
        Text("${report.station} · %.0f km".format(report.km), fontSize = 14.sp)
        Text(
            "$time · $age",
            fontSize = 11.sp,
            color = if (recent) Color(0xFF95CBFF) else Color(0xFFFFC94D),
        )
        Text(report.summary.ifBlank { "Open raw report" }, fontSize = 12.sp)
    }
}
