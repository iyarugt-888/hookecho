package io.hookecho.HookEcho.wear

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text

/** One line of the storms list: what, where, and the two lines its chip shows. */
data class StormEntry(val lat: Double, val lon: Double, val title: String, val detail: String, val rotation: Rotation?)

/**
 * The storms list, as the full edition's storm table reads on a wrist: rotation first (tornado
 * vortex signatures, then mesocyclones), then cells nearest [from] first. A cell whose forecast
 * track reaches [here] says when.
 */
fun stormEntries(sc: StormCells, site: Site, here: DoubleArray?, unit: SpeedUnit): List<StormEntry> {
    val from = here ?: doubleArrayOf(site.lat, site.lon)
    fun km(lat: Double, lon: Double) = MapMath.km(from[0], from[1], lat, lon)
    val approach = here?.let { sc.heading(it[0], it[1]) }
    val spins = sc.rotations.sortedWith(compareBy<Rotation>({ !it.tornadic }, { km(it.lat, it.lon) })).map { r ->
        StormEntry(r.lat, r.lon, if (r.tornadic) "TVS · ${r.kind}" else "Mesocyclone · ${r.kind}", whereText(doubleArrayOf(r.lat, r.lon), here, site), r)
    }
    val cells = sc.cells.sortedBy { km(it.lat, it.lon) }.map { c ->
        val toward = c.towardDeg
        val kt = c.speedKt
        val motion = if (toward != null && kt != null) {
            "moving ${compassName(toward)} ${formatKnots(kt, unit)}"
        } else {
            "new, no motion yet"
        }
        val near = approach?.takeIf { it.cell.id == c.id }?.let { if (it.minutes == 0) " · at you" else " · near you in ${it.minutes} min" } ?: ""
        StormEntry(c.lat, c.lon, "Storm ${c.id}$near", "${whereText(doubleArrayOf(c.lat, c.lon), here, site)} · $motion", null)
    }
    return spins + cells
}

@Composable
fun StormsScreen(
    storms: StormCells?,
    site: Site,
    here: DoubleArray?,
    unit: SpeedUnit,
    onShow: (Double, Double) -> Unit,
    onDismiss: () -> Unit,
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val header: Row = { ListHeader { Text("Storms · ${site.id}") } }
        val entries = storms?.let { stormEntries(it, site, here, unit) }.orEmpty()
        val rows: List<Row> = if (entries.isEmpty()) {
            listOf(header, {
                Text(
                    if (storms == null) "Storm tracks not loaded yet." else "No storm cells tracked.",
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(12.dp),
                )
            })
        } else {
            listOf(header) + entries.map { e ->
                val row: Row = {
                    Chip(
                        onClick = { onShow(e.lat, e.lon) },
                        label = {
                            Text(
                                e.title,
                                color = when {
                                    e.rotation?.tornadic == true -> Color(0xFFFF1744)
                                    e.rotation != null -> Color(0xFFFFEA00)
                                    else -> Color(0xFFFF4FD8)
                                },
                            )
                        },
                        secondaryLabel = { Text(e.detail, maxLines = 2) },
                        colors = ChipDefaults.secondaryChipColors(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                row
            }
        }
        WatchList(rows)
    }
}
