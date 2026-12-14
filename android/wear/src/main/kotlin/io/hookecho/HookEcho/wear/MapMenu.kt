package io.hookecho.HookEcho.wear

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Text

/** What a long press on the map offers for the point pressed. */
enum class MapAction(val label: String) {
    Reading("Reading here"),
    Centre("Centre here"),
    Forecast("HRRR forecast here"),
    Home("Set as my location"),
    NearestRadar("Nearest radar"),
    OpenOnPhone("Open on phone"),
    Earlier("1 h earlier"),
    Later("1 h later"),
    Archive("Archive…"),
    Live("Back to live"),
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
 * The long-press menu: a pin where the finger was, and on the right a short wheel of options
 * centred on the one the crown is on (the brightest). Turn the crown to move along it; tap an
 * option to do it (tapping the chosen one, or any other); turn back past the first, or tap the
 * map, to close.
 */
@Composable
fun MapMenu(menu: MapMenuState, onPick: (MapAction) -> Unit, onClose: () -> Unit) {
    Box(Modifier.fillMaxSize().clickable(onClick = onClose)) {
        val r = with(LocalDensity.current) { 6.dp.toPx() }
        Canvas(Modifier.fillMaxSize()) {
            drawCircle(Color.Black, r + 2f, menu.at)
            drawCircle(Color(0xFFFFC94D), r, menu.at)
            drawCircle(Color.Black, r / 3, menu.at)
        }
        Column(
            Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 10.dp)
                .widthIn(max = 132.dp)
                .background(Color(0xE6101214), RoundedCornerShape(16.dp))
                .padding(horizontal = 8.dp, vertical = 6.dp),
            horizontalAlignment = Alignment.End,
        ) {
            Text("%.2f, %.2f".format(menu.lat, menu.lon), fontSize = 9.sp, color = Color(0xFF9E9E9E), modifier = Modifier.padding(bottom = 2.dp))
            for (i in (menu.index - WHEEL)..(menu.index + WHEEL)) {
                val a = menu.options.getOrNull(i)
                if (a == null) {
                    Text(" ", fontSize = 12.sp)
                    continue
                }
                val chosen = i == menu.index
                val d = Math.abs(i - menu.index)
                Text(
                    a.label,
                    fontSize = if (chosen) 14.sp else 12.sp,
                    fontWeight = if (chosen) FontWeight.Bold else FontWeight.Normal,
                    color = if (chosen) Color.Black else Color.White,
                    textAlign = TextAlign.End,
                    maxLines = 1,
                    modifier = Modifier
                        .alpha(if (d == 0) 1f else if (d == 1) 0.75f else 0.4f)
                        .background(if (chosen) Color(0xFFFFC94D) else Color.Transparent, RoundedCornerShape(8.dp))
                        .clickable { onPick(a) }
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                )
            }
            Text("${menu.index + 1}/${menu.options.size} · crown", fontSize = 9.sp, color = Color(0xFF9E9E9E), modifier = Modifier.padding(top = 2.dp))
        }
        Box(Modifier.size(0.dp))
    }
}
