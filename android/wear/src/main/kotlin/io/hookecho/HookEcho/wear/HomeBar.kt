package io.hookecho.HookEcho.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Icon
import androidx.wear.compose.material.Text
import java.time.Instant

/** The four places everything else is under. Each is one tap from the others, and two from the radar. */
internal enum class Home(val label: String, val icon: ImageVector) {
    Now("Now", Glyphs.Clock),
    Radar("Radar", Glyphs.Sweep),
    Alerts("Alerts", Glyphs.Warning),
    Tools("Tools", Glyphs.Grid),
}

/** What the Alerts button says aloud: how many, and whether any is here, or that here was not checked. */
internal fun homeAlertsText(alerts: WatchAlerts, now: Instant): String = when {
    alerts.here.isNotEmpty() -> "Alerts, ${alerts.here.size} at your location, ${alerts.all.size} in all"
    alerts.all.isNotEmpty() -> "Alerts, ${alerts.all.size} in the state, " + if (alerts.hereKnown(now)) "none at your location" else "your location not checked"
    else -> "Alerts, " + alerts.none(now)
}

/**
 * The top of every top-level screen: Now, Radar, Alerts, Tools, with [current] filled. Alerts takes
 * the warning's own colour while one covers you, so danger shows whatever the screen is about.
 */
@Composable
internal fun HomeBar(current: Home?, alerts: WatchAlerts, now: Instant, go: (Home) -> Unit) {
    val here = alerts.here.firstOrNull()
    // Large text grows these labels only as far as the circle they sit in; the spoken name is whole.
    val label = with(LocalDensity.current) { minOf(10.sp.toPx(), 11.dp.toPx()).toSp() }
    Row(horizontalArrangement = Arrangement.spacedBy(1.dp)) {
        for (place in Home.entries) {
            val on = place == current
            val warned = place == Home.Alerts && here != null
            val ink = if (warned) Color.Black else if (on) accentColor else Ink.text
            Column(
                // The outer two hang lower, along the curve of the screen: level, a 192 dp round cuts them.
                Modifier.padding(top = if (place.ordinal == 0 || place.ordinal == Home.entries.lastIndex) 7.dp else 0.dp)
                    .weight(1f, fill = false).size(40.dp).clip(CircleShape)
                    .background(if (warned) Color(NwsAlerts.color(here!!.event)) else if (on) Ink.raised else Ink.surface)
                    .clickable { go(place) }
                    .clearAndSetSemantics {
                        contentDescription = if (place == Home.Alerts) homeAlertsText(alerts, now) else place.label
                        selected = on
                        role = Role.Tab
                        onClick { go(place); true }
                    },
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(place.icon, null, Modifier.size(15.dp), ink)
                Text(place.label, color = ink, fontSize = label, lineHeight = label * 1.1f, maxLines = 1, fontWeight = if (on) FontWeight.Medium else FontWeight.Normal)
            }
        }
    }
}

/** How far a list that starts with the bar is lifted, so that the bar opens under the time and the rest gets the screen. */
@Composable
internal fun homeLift(): Dp = (LocalConfiguration.current.screenHeightDp / 2f - 46).dp

/** A list under the bar. */
@Composable
internal fun HomeList(current: Home?, alerts: WatchAlerts, now: Instant, go: (Home) -> Unit, rows: List<Row>, static: Boolean = false) =
    WatchList(listOf<Row>({ HomeBar(current, alerts, now, go) }) + rows, static = static, centre = if (static) 1 else 0, clock = WatchTime.time(now), lift = homeLift())
