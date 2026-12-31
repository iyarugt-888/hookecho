package io.hookecho.HookEcho.wear

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Text

/** What a long press on the map offers for the point pressed. */
enum class MapAction(val label: String) {
    Reading("Reading here"),
    Layers("Map layers"),
    Dashboard("Now (dashboard)"),
    Weather("Phone analysis"),
    PanX("Cursor east/west"),
    PanY("Cursor north/south"),
    Zoom("Zoom"),
    Frames("Scrub scans"),
    Loop("Play / pause"),
    Products("Products"),
    Tilt("Elevation"),
    Sites("Radar sites"),
    Storms("Storm tracks"),
    Cells("Cell trends"),
    Alerts("NWS alerts"),
    Settings("Settings & layers"),
    Centre("Centre here"),
    Today("Today here"),
    Forecast("Forecast here"),
    Models("Models on watch"),
    Observations("METAR here"),
    Rivers("Flood gauges"),
    Places("Saved places"),
    Home("Set location"),
    NearestRadar("Nearest radar"),
    OpenOnPhone("Open on phone"),
    Earlier("1 h earlier"),
    Later("1 h later"),
    Archive("Archive…"),
    Live("Back to live"),
    Switch("REF ↔ VEL"),
    Previous("Previous product"),
    Navigate("Navigate & places"),
    RadarTools("Radar controls"),
    Health("Radar status"),
    Analysis("Weather & tools"),
    EditWheel("Edit quick menu"),
    PhoneView("Phone view"),
    Quick("Quick menu"),
    Close("Close"),
}

/** The menu's options: the archive steps and "Back to live" only while in archive mode. */
fun mapMenuOptions(archive: Boolean): List<MapAction> = MapAction.values().filter {
    when (it) {
        MapAction.Earlier, MapAction.Later, MapAction.Live -> archive
        else -> true
    }
}

/** A long press's menu: where it was pressed, the options, the one the crown is on. */
class MapMenuState(val at: Offset, val lat: Double, val lon: Double, val options: List<MapAction>, val index: Int = 0) {
    fun move(n: Int) = MapMenuState(at, lat, lon, options, (index + n).coerceIn(0, options.size - 1))
    val chosen: MapAction get() = options[index]
}

/** How many options either side of the chosen one the wheel shows. */
private const val WHEEL = 2

/**
 * The long-press menu: a pin where the finger was, and a short wheel of options
 * centred on the one the crown is on (the brightest). Turn the crown to move along it; tap an
 * option to do it (tapping the chosen one, or any other); turn back past the first, or tap the
 * map, to close.
 */
@Composable
fun MapMenu(menu: MapMenuState, onPick: (MapAction) -> Unit, onClose: () -> Unit, onMove: (Int) -> Unit = {}) {
    val move by rememberUpdatedState(onMove)
    Box(Modifier.fillMaxSize().clickable(onClickLabel = "Close the menu", onClick = onClose).semantics {
        // The wheel shows five at a time: without a crown or a drag, these reach the rest.
        customActions = listOf(
            CustomAccessibilityAction("Next commands") { move(WHEEL * 2 + 1); true },
            CustomAccessibilityAction("Previous commands") { move(-(WHEEL * 2 + 1)); true },
        )
    }.pointerInput(Unit) {
        val drag = CrownSteps(20.dp.toPx())
        detectVerticalDragGestures(onDragStart = { drag.reset() }) { change, amount ->
            change.consume()
            val n = drag.feed(-amount)
            if (n != 0) move(n)
        }
    }) {
        val r = with(LocalDensity.current) { 5.dp.toPx() }
        Canvas(Modifier.fillMaxSize()) {
            // The map steps back so the wheel can be read, and the pressed point stays marked on it.
            drawRect(Color(0xF0000000))
            drawCircle(Color.Black, r + 2f, menu.at)
            drawCircle(Ink.text, r, menu.at)
            drawCircle(Color.Black, r / 3, menu.at)
        }
        val rowHeight = if (LocalConfiguration.current.screenHeightDp < 210) 25.dp else 29.dp
        Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally) {
            Text("%.2f, %.2f".format(menu.lat, menu.lon), fontSize = 11.sp, color = Ink.quiet, modifier = Modifier.padding(bottom = 3.dp))
            for (i in (menu.index - WHEEL)..(menu.index + WHEEL)) {
                val a = menu.options.getOrNull(i)
                if (a == null) {
                    Box(Modifier.height(rowHeight))
                    continue
                }
                val chosen = i == menu.index
                val d = Math.abs(i - menu.index)
                Box(
                    Modifier.width(if (chosen) 156.dp else 140.dp).height(rowHeight).clip(RoundedCornerShape(15.dp))
                        .background(if (chosen) Ink.select else Color.Transparent)
                        .clickable(role = Role.Button) { onPick(a) },
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        a.label,
                        fontSize = if (chosen) 15.sp else if (d == 1) 14.sp else 12.sp,
                        fontWeight = if (chosen) FontWeight.Medium else FontWeight.Normal,
                        color = if (chosen) Ink.onSelect else if (d == 1) Ink.text else Ink.quiet,
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                    )
                }
            }
            Text("${menu.index + 1} of ${menu.options.size} · " + if (CrownTune.now.gesture) "↻ ↺ ↻ select" else "tap to select", fontSize = 11.sp, color = Ink.quiet, modifier = Modifier.padding(top = 3.dp))
        }
    }
}
