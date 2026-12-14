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
import java.time.Instant

/**
 * NWS alerts for the watch: the ones in force at "me" first (from the point query, so zone-based
 * alerts with no polygon count too), then the rest of the site's state, most serious first.
 */
data class WatchAlerts(
    /** In force at the home point. */
    val here: List<Alert> = emptyList(),
    /** In force in the site's state (warnings with polygons are drawn on the map). */
    val area: List<Alert> = emptyList(),
) {
    /** Everything once, "here" first. */
    val all: List<Alert> get() = NwsAlerts.rank(here) + NwsAlerts.rank(area.filter { a -> here.none { it.id == a.id } })

    /** The polygons to draw: every warning with a shape. */
    val drawn: List<Alert> get() = all.filter { it.polygons.isNotEmpty() }
}

/** The alerts list's rows: a header, then one chip per alert ("here" ones marked), or "none". */
fun alertRows(alerts: WatchAlerts, now: Instant, onOpen: (Alert) -> Unit): List<Row> {
    val header: Row = { ListHeader { Text("NWS alerts") } }
    val all = alerts.all
    if (all.isEmpty()) {
        val none: Row = {
            Text("No alerts in force.", textAlign = TextAlign.Center, modifier = Modifier.padding(12.dp))
        }
        return listOf(header, none)
    }
    return listOf(header) + all.map { a ->
        val atHome = alerts.here.any { it.id == a.id }
        val row: Row = {
            CrownChip(
                onClick = { onOpen(a) },
                label = { Text(a.event, color = Color(NwsAlerts.color(a.event))) },
                secondaryLabel = {
                    Text(
                        (if (atHome) "Here · " else "") + NwsAlerts.remaining(a.expires, now) + " · " + a.area,
                        maxLines = 2,
                    )
                },
                colors = ChipDefaults.secondaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        row
    }
}

/** One alert's text: headline, area, expiry, then the NWS description and instructions. */
fun alertDetailRows(a: Alert, now: Instant): List<Row> {
    fun para(s: String, size: Int = 12): Row = {
        Text(s, fontSize = size.sp, textAlign = TextAlign.Start, modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp))
    }
    val rows = mutableListOf<Row>(
        { ListHeader { Text(a.event, color = Color(NwsAlerts.color(a.event))) } },
        para("${a.severity} · ${NwsAlerts.remaining(a.expires, now)}", 12),
    )
    if (a.headline.isNotBlank()) rows += para(a.headline, 13)
    if (a.area.isNotBlank()) rows += para(a.area, 11)
    // Long products are split so the list scrolls them a paragraph at a time.
    a.description.split("\n\n").map { it.replace('\n', ' ').trim() }.filter { it.isNotEmpty() }
        .forEach { rows += para(it, 11) }
    if (a.instruction.isNotBlank()) rows += para(a.instruction.replace('\n', ' '), 11)
    rows += para("Source: National Weather Service (api.weather.gov)", 9)
    return rows
}

@Composable
fun AlertsScreen(alerts: WatchAlerts, onOpen: (Alert) -> Unit, onDismiss: () -> Unit) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        WatchList(alertRows(alerts, Instant.now(), onOpen))
    }
}

@Composable
fun AlertScreen(alert: Alert, onShow: (() -> Unit)?, onDismiss: () -> Unit) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val rows = alertDetailRows(alert, Instant.now()).toMutableList()
        // A warning with a shape can be looked at: right under its title, a crown turn away.
        if (onShow != null) {
            rows.add(
                2,
                {
                    CrownChip(
                        onClick = onShow,
                        label = { Text("Show on map") },
                        colors = ChipDefaults.primaryChipColors(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                },
            )
        }
        WatchList(rows)
    }
}
