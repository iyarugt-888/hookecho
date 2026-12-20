package io.hookecho.HookEcho.wear

import androidx.compose.ui.unit.sp
import java.time.Instant
import kotlin.math.*

internal data class Pass(val at: Instant, val km: Double)

/** Closest point along the remaining NST forecast segments, in a local tangent plane.
 * Never extend a segment beyond the published track, or backdate a live pass. */
internal fun closestPass(cell: StormCell, scan: Instant?, now: Instant, point: DoubleArray?): Pass? {
    if (point == null || scan == null || now.epochSecond - scan.epochSecond !in 0..900 ||
        cell.towardDeg == null || (cell.speedKt ?: 0f) <= 0f) return null
    val elapsed = now.epochSecond - scan.epochSecond
    val scale = cos(Math.toRadians(point[0]))
    fun x(p: TrackPoint) = ((p.lon - point[1] + 540) % 360 - 180) * scale
    var a = TrackPoint(0, cell.lat, cell.lon)
    var best: Pass? = null
    for (b in cell.track) {
        if (b.minutes <= a.minutes || b.minutes > 60) return null
        val start = 60L * a.minutes
        val span = (b.minutes - a.minutes) * 60L
        if (start + span >= elapsed) {
            val dx = x(b) - x(a)
            val dy = b.lat - a.lat
            val norm = dx * dx + dy * dy
            if (norm > 0 && norm.isFinite()) {
                val fraction = (-(x(a) * dx + (a.lat - point[0]) * dy) / norm)
                    .coerceIn(max(0.0, (elapsed - start).toDouble() / span), 1.0)
                val km = hypot(x(a) + dx * fraction, a.lat - point[0] + dy * fraction) * 111.195
                if (best == null || km < best.km)
                    best = Pass(scan.plusSeconds(start + (span * fraction).roundToLong()), km)
            }
        }
        a = b
    }
    return best
}

internal fun impactRows(sc: StormCells, here: DoubleArray?, now: Instant,
    show: (Double, Double) -> Unit) = buildList<Row> {
    val passes = sc.cells.mapNotNull { cell ->
        closestPass(cell, sc.time, now, here)?.let { cell to it }
    }.sortedWith(compareBy({ it.second.km }, { it.second.at }))
    if (passes.isNotEmpty()) {
        add {
            androidx.wear.compose.material.Text("Est. closest pass", fontSize = 13.sp,
                color = androidx.compose.ui.graphics.Color(0xff65ead1))
        }
        for ((cell, pass) in passes.take(3)) {
            val distance = if (pass.km < 1) "<1" else "~${pass.km.roundToInt()}"
            weatherReading("Cell ${cell.id} · $distance km",
                WatchTime.time(pass.at) + " · show radar") { show(cell.lat, cell.lon) }
        }
        info("Straight segments between forecast positions. Motion may change.")
    }
}
