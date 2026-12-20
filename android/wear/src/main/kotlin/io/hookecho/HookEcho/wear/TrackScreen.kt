package io.hookecho.HookEcho.wear

import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.style.TextAlign
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import io.hookecho.HookEcho.RadarOffer
import java.time.Instant
import kotlinx.coroutines.launch

/** Pin the actual scan. IDs are local to a site and may be reused. */
internal data class TrackSnapshot(val site: Site, val scan: Instant, val cell: StormCell, val archive: Boolean) {
    fun fresh(now: Instant) = !archive && now.epochSecond - scan.epochSecond in 0..900

    fun warnings(alerts: WatchAlerts, now: Instant) =
        if (!fresh(now)) emptyList() else alerts.active(now).drawn.filter {
            NwsAlerts.contains(it, cell.lat, cell.lon)
        }

    fun positions(now: Instant) = when {
        archive -> cell.track
        fresh(now) -> cell.track.filter { scan.plusSeconds(60L * it.minutes) > now }
        else -> emptyList()
    }

    fun offer(sent: Long) = RadarOffer(site.id, cell.lat, cell.lon, 9.0, "REF", 0,
        scan.epochSecond, sent, storm = cell)
}

internal fun TrackSnapshot.trackRows(
    now: Instant, here: DoubleArray?, unit: SpeedUnit, alerts: WatchAlerts,
    show: (Double, Double) -> Unit, alert: (Alert) -> Unit, send: () -> Unit,
    status: String?, back: () -> Unit,
) = buildList<Row> {
    add { ListHeader { Text("${site.id} · ${cell.id}") } }
    val bearing = cell.towardDeg
    val kt = cell.speedKt
    val motion = if (bearing != null && kt != null)
        "${compassName(bearing)} ${formatKnots(kt, unit)}" else "No motion"
    weatherReading("Radar · $motion", whereText(doubleArrayOf(cell.lat, cell.lon), here, site)) {
        show(cell.lat, cell.lon)
    }
    val source = when {
        archive -> "Archive · " + WatchTime.full(scan)
        fresh(now) -> "NST · " + WatchTime.date(scan)
        else -> "Old scan · " + WatchTime.full(scan)
    }
    add { Text(source, fontSize = 11.sp, color = Color(0xffa9d7e9), textAlign = TextAlign.Center) }
    for (a in warnings(alerts, now)) pick(a.event, "NWS · scan location") { alert(a) }
    if (fresh(now)) closestPass(cell, scan, now, here)?.let {
        val distance = if (it.km < 1) "<1" else "~${kotlin.math.round(it.km).toInt()}"
        val estimate = "Est. $distance km · ${WatchTime.time(it.at)}"
        add { Text(estimate, fontSize = 11.sp, color = Color(0xff65ead1), textAlign = TextAlign.Center) }
    }
    status?.let { info(it) }
    pick("Send to phone", "Review scan & track", send)
    val points = positions(now)
    if (points.isNotEmpty()) {
        info("NST estimates · motion may change. Select to center radar.")
        for (p in points) {
            val time = WatchTime.time(scan.plusSeconds(p.minutes * 60L))
            weatherReading("+${p.minutes} min · $time", whereText(doubleArrayOf(p.lat, p.lon), here, site)) {
                show(p.lat, p.lon)
            }
        }
    } else info(if (!archive && !fresh(now)) "Outdated · estimates hidden" else "No further positions")
    pick("Back", "Storms", back)
}

@Composable
internal fun TrackScreen(snapshot: TrackSnapshot, now: Instant, here: DoubleArray?, unit: SpeedUnit,
    alerts: WatchAlerts, show: (Double, Double) -> Unit, alert: (Alert) -> Unit, back: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var status by remember(snapshot) { mutableStateOf<String?>(null) }
    val send = {
        if (status != "Sending…") {
            status = "Sending…"
            scope.launch { status = sendOffer(context, snapshot.offer(System.currentTimeMillis())) }
        }
    }
    WeatherMenu("track", snapshot.trackRows(now, here, unit, alerts, show, alert, send, status, back), back)
}
