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
    val notice: String? = null,
    val hereAt: Instant? = null,
    val areaAt: Instant? = null,
) {
    fun refreshed(point: List<Alert>?, state: List<Alert>?, now: Instant): WatchAlerts {
        val missing = listOfNotNull(if (point == null) "Point" else null, if (state == null) "State" else null)
        return WatchAlerts(
            point ?: here, state ?: area,
            missing.takeIf { it.isNotEmpty() }?.joinToString(" + ", postfix = " unavailable"),
            if (point != null) now else hereAt, if (state != null) now else areaAt,
        )
    }

    fun active(now: Instant): WatchAlerts {
        fun valid(items: List<Alert>, at: Instant?): List<Alert> {
            if (at != null && now >= at.plusSeconds(WARNING_LIFETIME)) return emptyList()
            return items.filter { !it.ended && (it.expires ?: Instant.MAX) > now }
        }
        val stale = listOfNotNull(hereAt, areaAt).any { now >= it.plusSeconds(600) }
        return copy(here = valid(here, hereAt), area = valid(area, areaAt),
            notice = notice ?: if (stale) "Update overdue" else null)
    }

    /** Whether the point was asked about lately: without this an empty [here] says nothing. */
    fun hereKnown(now: Instant): Boolean = hereAt != null && now < hereAt.plusSeconds(WARNING_LIFETIME)

    /** When the last answers came: "Your location checked 3 min ago", or that it was not. */
    fun checkedText(now: Instant): String? {
        fun ago(at: Instant) = java.time.Duration.between(at, now).toMinutes().let { if (it < 1) "just now" else if (it < 60) "$it min ago" else WatchTime.day(at) }
        return if (hereAt != null) "Your location checked ${ago(hereAt)}"
            else areaAt?.let { "State checked ${ago(it)} · your location not checked" }
    }

    /** What to say when nothing is listed. "None" only for a place that was asked about lately, with the time. */
    fun none(now: Instant): String = notice ?: if (hereKnown(now)) "None in force · ${WatchTime.time(hereAt!!)}" else "Your location not checked"

    /** Everything once, "here" first. */
    val all: List<Alert> get() = NwsAlerts.rank(here) + NwsAlerts.rank(area.filter { a -> here.none { it.id == a.id } })

    /** The polygons to draw: every warning with a shape. */
    val drawn: List<Alert> get() = all.filter { it.polygons.isNotEmpty() }
}

/** The alerts list's rows: a header, then one chip per alert ("here" ones marked), or "none". */
fun alertRows(alerts: WatchAlerts, now: Instant, onOpen: (Alert) -> Unit): List<Row> {
    val header: Row = {
        androidx.compose.foundation.layout.Column(
            Modifier.padding(top = 9.dp, bottom = 3.dp),
            horizontalAlignment = androidx.compose.ui.Alignment.CenterHorizontally,
        ) {
            Text("NWS alerts", fontSize = 13.sp)
            alerts.notice?.takeIf { alerts.all.isNotEmpty() }?.let { Text(it, color = Ink.caution, fontSize = 10.sp, textAlign = TextAlign.Center) }
            alerts.checkedText(now)?.let {
                Text(it, color = if (alerts.hereKnown(now)) Ink.quiet else Ink.caution, fontSize = 10.sp, textAlign = TextAlign.Center)
            }
        }
    }
    val all = alerts.all
    if (all.isEmpty()) {
        val none: Row = {
            Text(alerts.none(now), textAlign = TextAlign.Center, modifier = Modifier.padding(12.dp))
        }
        return listOf(header, none)
    }
    return listOf(header) + all.map { a ->
        val atHome = alerts.here.any { it.id == a.id }
        val checked = if (atHome) alerts.hereAt else alerts.areaAt
        val cached = checked != null && now > checked.plusSeconds(300)
        val row: Row = {
            CrownChip(
                onClick = { onOpen(a) },
                label = { Text(a.event, color = Color(NwsAlerts.color(a.event))) },
                secondaryLabel = {
                    Text(
                        (if (cached) "Cached · " else "") + (if (atHome) "Here · " else "") + WatchTime.expiry(a.expires, now) + " · " + a.area,
                        maxLines = 2,
                    )
                },
                colors = rowColors(),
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
        para("${a.severity} · ${WatchTime.expiry(a.expires, now)}", 12),
    )
    if (a.expires?.isAfter(now) == true) rows += para(NwsAlerts.remaining(a.expires, now))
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
internal fun AlertsScreen(alerts: WatchAlerts, onOpen: (Alert) -> Unit, onDismiss: () -> Unit, home: (Home) -> Unit = {}) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        // The caller's clock may be from before the watch slept.
        val now = Instant.now()
        val live = alerts.active(now)
        HomeList(Home.Alerts, live, now, home, alertRows(live, now, onOpen))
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
                        colors = actionColors(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                },
            )
        }
        WatchList(rows)
    }
}
