package io.hookecho.HookEcho.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.*
import androidx.wear.compose.material.Text
import java.time.Instant
import kotlin.math.*

internal data class MapReport(
    val point: View,
    val label: String,
    val detail: String,
    val priority: Int,
)

internal data class ReportPin(val at: Offset, val report: MapReport)

// These observations are independent of the radar scan. Never carry a forecast stage onto live
// radar.
internal fun mapReports(gauges: List<Gauge>, stations: List<StationReport>, now: Instant) =
    buildList {
        for (g in gauges) {
            if (
                g.stage == null ||
                    g.time == null ||
                    now.epochSecond - g.time !in 0..7200 ||
                    g.category == "obs_not_current"
            )
                continue
            val rank = listOf("action", "minor", "moderate", "major").indexOf(g.category) + 1
            add(
                MapReport(
                    g.point,
                    decimal(g.stage) + " ft",
                    "NWPS ${g.lid} · ${feet(g.stage)}\n${g.label(now.epochSecond)}\n${riverDate(g.time)}",
                    rank,
                )
            )
        }
        for (s in stations) {
            if (!s.recent(now) || s.temp == null) continue
            add(
                MapReport(
                    s.point,
                    "${s.temp.roundToInt()}°C",
                    "METAR ${s.station}\n${decimal(s.temp)}°C · Td ${decimal(s.dew?:Double.NaN)}°C\n${riverDate(s.time.epochSecond)}",
                    0,
                )
            )
        }
    }

internal fun projectReports(
    reports: List<MapReport>,
    view: View,
    size: IntSize,
    density: Float,
): List<ReportPin> {
    val mid = Offset(size.width / 2f, size.height / 2f)
    val pins = mutableListOf<ReportPin>()
    val visible =
        reports
            .mapNotNull {
                val (x, y) =
                    MapMath.toScreen(view, it.point.lat, it.point.lon, size.width, size.height)
                val at = Offset(x.toFloat(), y.toFloat())
                if (
                    (at - mid).getDistance() > min(mid.x, mid.y) - 32 * density ||
                        at.y < 78 * density ||
                        at.y > size.height - 68 * density
                )
                    null
                else ReportPin(at, it)
            }
            .sortedWith(
                compareByDescending<ReportPin> { it.report.priority }
                    .thenBy { (it.at - mid).getDistance() }
            )
    for (p in visible) {
        if (
            pins.none {
                abs(it.at.x - p.at.x) < 50 * density && abs(it.at.y - p.at.y) < 31 * density
            }
        )
            pins.add(p)
        if (pins.size == 4) break
    }
    return pins
}

@Composable
internal fun ReportLayer(pins: List<ReportPin>) {
    for (p in pins) {
        val tint = if (p.report.priority > 0) Color(0xffffcc80) else Color(0xffb3e5fc)
        Column(
            Modifier.offset {
                    IntOffset(
                        p.at.x.roundToInt() - 25.dp.roundToPx(),
                        p.at.y.roundToInt() - 18.dp.roundToPx(),
                    )
                }
                .width(50.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                Modifier.height(16.dp)
                    .background(Color(0xdd001222), CircleShape)
                    .padding(horizontal = 3.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(p.report.label, color = tint, fontSize = 10.sp, maxLines = 1)
            }
            Spacer(Modifier.size(4.dp).background(tint, CircleShape))
        }
    }
}
