package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.*
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import java.util.Locale
import kotlin.math.*

internal data class RangeBearing(val km: Double, val bearing: Int?) {
    fun label(unit: String): String {
        val scale =
            when (unit) {
                "mi" -> 1.609344
                "nmi" -> 1.852
                else -> 1.0
            }
        val distance = String.format(Locale.US, "%.2f %s", km / scale, unit)
        return if (bearing == null) distance else "$distance · $bearing°T"
    }
}

// Spherical inverse, using the same Earth radius as MapMath.km. At coincident
// and antipodal points the initial azimuth is undefined.
internal fun measure(from: View, to: View): RangeBearing {
    val a = Math.toRadians(from.lat)
    val b = Math.toRadians(to.lat)
    val delta = Math.toRadians(to.lon - from.lon)
    val east = sin(delta) * cos(b)
    val north = cos(a) * sin(b) - sin(a) * cos(b) * cos(delta)
    val dot = sin(a) * sin(b) + cos(a) * cos(b) * cos(delta)
    val length = hypot(east, north)
    return RangeBearing(
        6371.0 * atan2(length, dot),
        if (length < 1e-12) null else (Math.toDegrees(atan2(east, north)) + 360).roundToInt() % 360,
    )
}

@Composable
internal fun FrameRuler(frame: WeatherResult, start: View, base: Basemap, exit: () -> Unit) {
    var anchor by remember { mutableStateOf(start) }
    var view by remember { mutableStateOf(start) }
    var mode by remember { mutableStateOf(EW) }
    var controls by remember { mutableStateOf(false) }
    var unit by remember { mutableStateOf("km") }
    BackHandler { if (controls) controls = false else exit() }
    if (controls) {
        WeatherMenu(
            "measure",
            buildList<Row> {
                add { ListHeader { Text("Measure") } }
                for (m in listOf(EW, NS, ZOOM)) pick(m, if (m == mode) "Selected" else "Endpoint") {
                    mode = m
                    controls = false
                }
                pick("Start here", formatPoint(view.lat, view.lon)) {
                    anchor = view
                    controls = false
                }
                pick("Distance", unit) {
                    unit =
                        when (unit) {
                            "km" -> "mi"
                            "mi" -> "nmi"
                            else -> "km"
                        }
                }
                pick("Reset", "Original centre") {
                    anchor = start
                    view = start
                    controls = false
                }
                pick("Done", "Back to map", exit)
                info("From " + formatPoint(anchor.lat, anchor.lon))
                info("To " + formatPoint(view.lat, view.lon))
                info("Initial bearing from true north. The weather frame stays fixed.")
            },
            { controls = false },
        )
        return
    }
    CrownInput({ controls = true }, pinchStep = mapPinchStep(mode)) { view = view.adjust(mode, it) }
    WeatherFace(
        frame.key.copy(view = view),
        base,
        frame,
        mode,
        null,
        null,
        { view = it },
        { controls = true },
        rulerOrigin = anchor,
        rulerUnit = unit,
    )
}
