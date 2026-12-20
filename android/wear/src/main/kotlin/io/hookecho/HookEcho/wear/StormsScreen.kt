package io.hookecho.HookEcho.wear

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text

/** One line of the storms list: what, where, and the two lines its chip shows. */
data class StormEntry(val lat: Double, val lon: Double, val title: String, val detail: String, val rotation: Rotation?, val cell: StormCell? = null)

/**
 * The storms list, as the full edition's storm table reads on a wrist: rotation first (tornado
 * vortex signatures, then mesocyclones), then cells nearest [from] first. A cell whose forecast
 * track reaches [here] says when.
 */
fun stormEntries(sc: StormCells, site: Site, here: DoubleArray?, unit: SpeedUnit, includeApproach: Boolean = true): List<StormEntry> {
    val from = here ?: doubleArrayOf(site.lat, site.lon)
    fun km(lat: Double, lon: Double) = MapMath.km(from[0], from[1], lat, lon)
    val approach = here?.takeIf { includeApproach }?.let { sc.heading(it[0], it[1]) }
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
        StormEntry(c.lat, c.lon, "Storm ${c.id}$near", "${whereText(doubleArrayOf(c.lat, c.lon), here, site)} · $motion", null, c)
    }
    return spins + cells
}

/** "From your phone · KTLX 0.5° · 2 min ago": the relay section's header. */
fun relayHeader(r: Relayed, now: java.time.Instant): String {
    val age = java.time.Duration.between(r.received, now).toMinutes().coerceAtLeast(0)
    val angle = r.elevationDeg?.let { " %.1f°".format(it) } ?: ""
    return "From your phone · ${r.site}$angle · ${if (age == 0L) "now" else "$age min ago"}"
}

@Composable
fun StormsScreen(
    storms: StormCells?,
    relayed: Relayed? = null,
    site: Site,
    here: DoubleArray?,
    unit: SpeedUnit,
    onShow: (Double, Double) -> Unit,
    onDismiss: () -> Unit,
    phoneCells: Int? = null,
    onPhoneCells: () -> Unit = {},
    now: java.time.Instant = java.time.Instant.now(),
    archive: Boolean = false,
    alerts: WatchAlerts = WatchAlerts(),
    enableTracks: (() -> Unit)? = null,
    failed: Boolean = false,
    inspect: ((StormCell, java.time.Instant) -> Unit)? = null,
    onAlert: (Alert) -> Unit = {},
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val header: Row = { ListHeader { Text("Storms · ${site.id}") } }
        val summary = buildList<Row> {
            if (!archive) {
                for (a in alerts.here) pick(a.event, "Official NWS · home") { onAlert(a) }
                alerts.notice?.let { info(it) }
            }
            if (enableTracks != null) pick("Enable tracks", "Load cells & map overlay", enableTracks)
            if (failed) info(if (storms == null) "NST unavailable · retrying" else "Refresh failed · last scan")
            storms?.time?.let { time ->
                info((if (archive) "Archive · " else "Radar · ") + WatchTime.date(time))
                if (!archive && now.epochSecond - time.epochSecond !in 0..900) info("Outdated track · estimates hidden")
            }
            if (!archive && storms != null) addAll(impactRows(storms, here, now, onShow))
            if (relayed?.marks?.isNotEmpty() == true) info("Experimental detections")
        }
        val entries = storms?.let { stormEntries(it, site, here, unit, includeApproach = false) }.orEmpty()
        // The phone's detections come first: they are the most serious things on the list.
        val fromPhone: List<Row> = relayed?.takeIf { it.marks.isNotEmpty() }?.let { r ->
            val head: Row = { Text(relayHeader(r, java.time.Instant.now()), fontSize = 11.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(4.dp)) }
            listOf(head) + r.marks.sortedWith(compareBy({ it.kind.ordinal }, { -it.tier })).map { m ->
                val row: Row = {
                    CrownChip(
                        onClick = { onShow(m.lat, m.lon) },
                        label = {
                            Text(
                                m.title,
                                color = when (m.kind) {
                                    RelayKind.Tornado -> tierColor(m.tier)
                                    RelayKind.Debris -> Color.White
                                    RelayKind.Couplet -> Color(0xFFFF5252)
                                },
                            )
                        },
                        secondaryLabel = { Text("${whereText(doubleArrayOf(m.lat, m.lon), here, site)} · ${m.detail}", maxLines = 2) },
                        colors = ChipDefaults.secondaryChipColors(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                row
            }
        }.orEmpty()
        // The phone's cells with their trend graphs, a tap away.
        val cellsRow: List<Row> = phoneCells?.let { n ->
            listOf<Row>({
                CrownChip(
                    onClick = onPhoneCells,
                    label = { Text("Cell trends") },
                    secondaryLabel = { Text("$n cells from your phone · graphs") },
                    colors = ChipDefaults.primaryChipColors(),
                    modifier = Modifier.fillMaxWidth(),
                )
            })
        }.orEmpty()
        val body: List<Row> = if (entries.isEmpty() && fromPhone.isEmpty() && (failed || enableTracks != null)) {
            emptyList()
        } else if (entries.isEmpty() && fromPhone.isEmpty()) {
            listOf({
                Text(
                    if (storms == null) "Storm tracks not loaded yet." else "No storm cells tracked.",
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(12.dp),
                )
            })
        } else {
            fromPhone + entries.map { e ->
                val row: Row = {
                    CrownChip(
                        onClick = {
                            val scan = storms?.time
                            if (inspect != null && e.cell != null && scan != null) inspect(e.cell, scan)
                            else onShow(e.lat, e.lon)
                        },
                        label = {
                            Text(
                                if (e.cell != null && storms?.time != null && inspect != null) e.title + " · track" else e.title,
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
        WatchList(listOf(header) + summary + cellsRow + body)
    }
}
