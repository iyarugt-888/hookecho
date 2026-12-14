package io.hookecho.HookEcho.wear

import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

internal data class StationReport(val station: String, val time: Instant, val km: Double, val summary: String, val raw: String)

internal fun reports(body: JSONObject, lat: Double, lon: Double, unit: SpeedUnit): List<StationReport>? = runCatching {
    require(body.getInt("v") == 1 && kotlin.math.abs(body.getDouble("lat") - lat) < 1e-6 &&
        kotlin.math.abs(body.getDouble("lon") - lon) < 1e-6)
    val stations = body.getJSONArray("stations")
    require(stations.length() <= 8)
    List(stations.length()) { i ->
        val o = stations.getJSONObject(i)
        require(o.getDouble("lat") in -90.0..90.0 && o.getDouble("lon") in -180.0..180.0)
        require(o.getLong("time") in 1L..4102444800L)
        val km = MapMath.km(lat, lon, o.getDouble("lat"), o.getDouble("lon"))
        require(km in 0.0..100.1)
        fun field(name: String) = o.optDouble(name).takeIf { it.isFinite() }
        val direction = field("direction")?.let { compassName(it.toFloat()) }
        val summary = listOfNotNull(
            field("temp_c")?.let { "%.1f°C".format(it) },
            field("dew_c")?.let { "Td %.1f°C".format(it) },
            field("wind_kt")?.let { listOfNotNull(direction, formatKnots(it.toFloat(), unit)).joinToString(" ") },
            field("gust_kt")?.let { "G " + formatKnots(it.toFloat(), unit) },
            o.optString("category").takeIf { it.isNotBlank() },
        ).joinToString(" · ")
        StationReport(o.getString("icao"), Instant.ofEpochSecond(o.getLong("time")), km, summary, o.optString("raw"))
    }
}.getOrNull()

@Composable
internal fun Observations(lat: Double, lon: Double, now: Instant, unit: SpeedUnit, dismiss: () -> Unit) {
    val context = LocalContext.current
    val key = "w" + Integer.toHexString(listOf(lat, lon).hashCode())
    var retry by remember { mutableIntStateOf(0) }
    var status by remember { mutableStateOf<String?>(null) }
    var data by remember(key) { mutableStateOf<List<StationReport>?>(null) }
    var expanded by rememberSaveable(key) { mutableStateOf("") }
    LaunchedEffect(key, retry) {
        val cache = File(context.filesDir, "stations.json")
        val previous = withContext(Dispatchers.IO) { runCatching { JSONObject(cache.readText()) }.getOrNull() }
        data = previous?.let { reports(it, lat, lon, unit) }
        if (retry == 0 && data != null && now.epochSecond - previous!!.optLong("now") in 0..299) return@LaunchedEffect
        val point = JSONObject().put("id", key).put("lat", lat).put("lon", lon)
        PointClient.exchange(context, point, "metar", false, { status = it }) { body ->
            if (body.optString("id") != key) return@exchange false
            val result = reports(body, lat, lon, unit) ?: return@exchange false
            data = result
            withContext(Dispatchers.IO) { runCatching { cache.writeText(body.toString()) } }
            true
        }
    }
    SwipeToDismissBox(onDismissed = dismiss) { behind ->
        if (behind) return@SwipeToDismissBox
        val rows = mutableListOf<Row>(
            { ListHeader { Text("NOAA · METAR") } },
        )
        for (r in data.orEmpty()) {
            rows += {
                StationRow(r, now) {
                    expanded = if (expanded == r.station) "" else r.station
                }
            }
            if (expanded == r.station) rows += {
                Text(r.raw.ifBlank { "Raw report unavailable" }, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 14.dp))
            }
        }
        val refresh: Row = {
            ValueChip(formatPoint(lat, lon), status ?: if (data.isNullOrEmpty()) "No reports · retry" else "Refresh nearby") { retry++ }
        }
        rows.add(if (status != null || data.isNullOrEmpty()) 1 else rows.size, refresh)
        WatchList(rows)
    }
}

@Composable
internal fun StationRow(report: StationReport, now: Instant, expand: () -> Unit) {
    val minutes = (now.epochSecond - report.time.epochSecond) / 60
    val recent = report.time <= now && minutes in 0..90
    val age = if (recent) "${minutes}m" else "stale"
    val time = DateTimeFormatter.ofPattern("HH:mm'Z'").withZone(ZoneOffset.UTC).format(report.time)
    CrownAction(expand)
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(18.dp)).background(Color(0xFF202124))
        .clickable(onClick = expand).padding(horizontal = 14.dp, vertical = 7.dp)) {
        Text("${report.station} · %.0f km".format(report.km), fontSize = 14.sp)
        Text("$time · $age", fontSize = 11.sp, color = if (recent) Color(0xFF95CBFF) else Color(0xFFFFC94D))
        Text(report.summary.ifBlank { "Open raw report" }, fontSize = 12.sp)
    }
}
