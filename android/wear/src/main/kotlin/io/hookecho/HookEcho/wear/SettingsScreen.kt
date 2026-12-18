package io.hookecho.HookEcho.wear

import kotlinx.coroutines.launch
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.Color
import androidx.wear.compose.material.ChipColors
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.PositionIndicator
import androidx.wear.compose.material.Scaffold
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Switch
import androidx.wear.compose.material.Text
import androidx.wear.compose.material.ToggleChip

/** Next value in [choices] after [current] (wrapping), for the tap-to-cycle chips. */
fun <T> cycle(choices: List<T>, current: T): T =
    choices[(choices.indexOf(current) + 1).mod(choices.size)]

/** One row of a watch list. */
typealias Row = @Composable () -> Unit

/**
 * A list of [rows] on the round screen: a scaling, crown-scrollable list on the watch; a plain
 * column when [static] (an off-device render, whose single frame never runs the scaling list's
 * first-scroll effect, so it would show nothing). The rows are the same either way.
 */
@Composable
fun WatchList(rows: List<Row>, static: Boolean = false, centre: Int = 1) {
    if (static) {
        Column(
            Modifier.fillMaxSize().padding(top = 24.dp, start = 10.dp, end = 10.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            rows.forEachIndexed { i, row ->
                FocusRow(i == centre, row)
            }
        }
        return
    }
    // Opens with [centre] in the middle (the current choice in a picker), a crown turn from either way.
    val list = rememberScalingLazyListState(initialCenterItemIndex = centre.coerceIn(0, maxOf(0, rows.size - 1)))
    // The scaling list takes no crown input by itself: CrownScroll routes it there (from the
    // activity, not through focus), with a tick an item.
    val target = remember { RowTarget() }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    val confirmation = remember { PinchConfirmation() }
    CrownScroll(list, onPinch = { action ->
        if (!list.isScrollInProgress && rows.isNotEmpty()) {
            when (action) {
                PinchAction.Next, PinchAction.Previous -> {
                    confirmation.clear()
                    val next = (list.centerItemIndex + if (action == PinchAction.Next) 1 else -1).coerceIn(rows.indices)
                    scope.launch { list.animateScrollToItem(next) }
                }
                PinchAction.Select -> target.action?.let { selected ->
                    if (confirmation.confirm(selected, PinchGuard.serial, android.os.SystemClock.elapsedRealtime())) selected()
                    else android.widget.Toast.makeText(context, "Repeat pinch to select", android.widget.Toast.LENGTH_SHORT).show()
                }
                else -> Unit
            }
        }
    }, onSelect = {
        if (!list.isScrollInProgress) target.action?.invoke()
    })
    Scaffold(positionIndicator = { PositionIndicator(list) }) {
        ScalingLazyColumn(
            state = list,
            modifier = Modifier.fillMaxWidth(),
        ) {
            rows.forEachIndexed { index, row ->
                item {
                    val focused = list.centerItemIndex == index
                    CompositionLocalProvider(LocalTarget provides if (focused) target else null) {
                        FocusRow(focused, row)
                    }
                }
            }
        }
    }
}

@Composable
private fun FocusRow(focused: Boolean, row: Row) {
    Box(
        Modifier.fillMaxWidth().padding(horizontal = 6.dp)
            .then(if (focused) Modifier.border(1.dp, Color(0xFFFFC94D), RoundedCornerShape(22.dp)) else Modifier)
            .padding(2.dp),
        contentAlignment = Alignment.Center,
    ) { row() }
}

@Composable
internal fun CrownChip(
    onClick: () -> Unit,
    label: @Composable RowScope.() -> Unit,
    colors: ChipColors,
    modifier: Modifier,
    secondaryLabel: (@Composable RowScope.() -> Unit)? = null,
) {
    CrownAction(onClick)
    Chip(onClick = onClick, label = label, secondaryLabel = secondaryLabel, colors = colors, modifier = modifier)
}

@Composable
internal fun ValueChip(label: String, value: String, onClick: () -> Unit) {
    CrownChip(
        onClick = onClick,
        label = { Text(label) },
        secondaryLabel = { Text(value) },
        colors = ChipDefaults.secondaryChipColors(),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
internal fun Toggle(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    CrownAction { onChange(!checked) }
    ToggleChip(
        checked = checked,
        onCheckedChange = onChange,
        label = { Text(label) },
        toggleControl = { Switch(checked = checked) },
        modifier = Modifier.fillMaxWidth(),
    )
}

/**
 * The radar settings: product, site, loop, frames, speed, opacity, basemap, units, location
 * (automatic, set by hand, or off), warning polygons, alerts and
 * how often the tile and complication refresh. Every chip changes one thing and shows its value;
 * swipe right to go back to the map.
 */
@Composable
fun SettingsScreen(
    settings: WatchSettings,
    site: Site,
    onChange: (WatchSettings) -> Unit,
    onSites: () -> Unit,
    onLocation: LocationActions,
    onAlerts: () -> Unit,
    alertCount: Int?,
    here: DoubleArray?,
    onRefreshNow: () -> Unit,
    onDismiss: () -> Unit,
    onStorms: () -> Unit = {},
    stormCount: Int? = null,
    onCentre: () -> Unit = {},
    onCentreSite: () -> Unit = {},
    onProducts: () -> Unit = {},
    relayed: Relayed? = null,
    phone: PhoneActions = PhoneActions(),
    onArchive: () -> Unit = {},
    tile: TileActions = TileActions(),
    updates: UpdateUi = UpdateUi(),
    onDaily: () -> Unit = {},
    onPinch: () -> Unit = {},
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        WatchList(
            settingsRows(
                settings, site, onChange, onSites, onLocation, onRefreshNow, onAlerts, alertCount, here,
                onStorms = onStorms, stormCount = stormCount, onCentre = onCentre, onCentreSite = onCentreSite,
                onProducts = onProducts,
                relayed = relayed,
                phone = phone,
                onArchive = onArchive,
                tile = tile,
                updates = updates,
                onPinch = onPinch, onDaily = onDaily,
            ),
        )
    }
}

/** What the location rows can do; the activity wires them to permissions and the OS. */
class LocationActions(
    /** Switch mode; Automatic asks for permission and a fresh fix. */
    val setMode: (LocationMode) -> Unit = {},
    /** Use the map's centre as the point set by hand (and switch to Manual). */
    val setToMapCentre: () -> Unit = {},
    /** Get a fresh fix now (Automatic). */
    val locateNow: () -> Unit = {},
)

/**
 * The phone link's state: "KTLX · 3 detections · 2 min ago", "Quiet · KTLX · 4 min ago", or how
 * to start it.
 */
fun phoneLinkText(r: Relayed?, now: java.time.Instant): String {
    if (r == null) return "Nothing yet: open HookEcho on your phone"
    val age = java.time.Duration.between(r.received, now).toMinutes().coerceAtLeast(0)
    val ago = if (age == 0L) "now" else "$age min ago"
    if (!r.fresh(now)) return "Last heard $ago · open HookEcho on your phone"
    return if (r.marks.isEmpty()) "Quiet · ${r.site} · $ago" else "${r.site} · ${r.marks.size} detections · $ago"
}

/** What the phone companion rows do; the defaults do nothing (off-device renders). */
/** The forecast tile's settings: the phone's interval, a reading now, the graphs shown. */
data class TileActions(
    val every: () -> Unit = {},
    val now: () -> Unit = {},
    val toggle: (String) -> Unit = {},
)

/** The phone's background forecast intervals, hours (0 off): the phone's own choices. */
val FORECAST_EVERY = listOf(0, 1, 2, 4, 6, 8, 12)

fun everyLabel(h: Int) = if (h == 0) "Off" else "Every $h h"

data class PhoneActions(
    val now: java.time.Instant = java.time.Instant.now(),
    /** Ask the Data Layer for the phone's latest relay now. */
    val refresh: () -> Unit = {},
    /** Centre the watch map where the phone's map is. */
    val showPhoneView: () -> Unit = {},
    /** Ask the phone to open the watch's current view. */
    val openHere: () -> Unit = {},
    /** The HRRR forecast here, read by the phone. */
    val forecast: () -> Unit = {},
    /** The phone's storm cells with their trend graphs. */
    val cells: () -> Unit = {},
    /** "12 cells · KTLX", or null with nothing from the phone. */
    val cellsText: String? = null,
)

/** "47.61, -122.33" or "not set". */
fun formatPoint(lat: Double, lon: Double): String =
    if (lat.isNaN() || lon.isNaN()) "not set" else "%.2f, %.2f".format(lat, lon)

/** The settings rows, in order. */
fun settingsRows(
    settings: WatchSettings,
    site: Site,
    onChange: (WatchSettings) -> Unit,
    onSites: () -> Unit,
    onLocation: LocationActions,
    onRefreshNow: () -> Unit,
    onAlerts: () -> Unit = {},
    alertCount: Int? = 0,
    here: DoubleArray? = null,
    onStorms: () -> Unit = {},
    /** Cells plus rotations tracked; null when storm tracks are off or not fetched yet. */
    stormCount: Int? = null,
    onCentre: () -> Unit = {},
    onCentreSite: () -> Unit = {},
    onProducts: () -> Unit = {},
    relayed: Relayed? = null,
    phone: PhoneActions = PhoneActions(),
    onArchive: () -> Unit = {},
    tile: TileActions = TileActions(),
    updates: UpdateUi = UpdateUi(),
    onDaily: () -> Unit = {},
    onPinch: () -> Unit = {},
): List<Row> = listOf<Row>(
    // Quick moves first, so a turn or two of the crown reaches them.
    { ListHeader { Text("Go to") } },
    { ValueChip("My location", if (here != null) "Centre the map on me" else "Not known · centres on the radar", onCentre) },
    { ValueChip("Radar ${site.id}", "Centre the map on the radar", onCentreSite) },
    {
        ValueChip(
            "Storm cells",
            when {
                !settings.storms -> "Storm tracks are off"
                stormCount == null -> "Loading…"
                stormCount == 0 -> "None tracked"
                else -> "$stormCount tracked · list"
            },
            onStorms,
        )
    },
    {
        ValueChip(
            "Archive",
            settings.archive?.let { "Showing ${ArchiveTime.captionText(it)}" } ?: "Live · pick any date and time",
            onArchive,
        )
    },
    // The phone's graphs: forecast lines and cell trends it computes, drawn here.
    { ValueChip("Forecasts", "HRRR · GFS · environment", phone.forecast) },
    { ValueChip("Cell trends", phone.cellsText ?: "From your phone · none yet", phone.cells) },
    { ListHeader { Text("Radar settings") } },
    {
        ValueChip("Product", "${settings.product.label} (${settings.code})", onProducts)
    },
    {
        if (settings.product.tilted) {
            ValueChip("Tilt", "${tiltLabel(settings.shownTilt)} of ${settings.product.tilts}") {
                onChange(settings.copy(tilt = (settings.shownTilt + 1) % settings.product.tilts))
            }
        } else {
            ValueChip("Tilt", "Whole volume (no tilts)") {}
        }
    },
    {
        ValueChip(
            "Site",
            when (settings.site) {
                "" -> "Nearest · ${site.id}"
                PHONE_SITE -> "Same as phone · ${site.id}"
                else -> "${site.id} · ${site.city}"
            },
            onSites,
        )
    },
    { ValueChip("Start screen", if(settings.todayLaunch) "Today" else if(settings.dashboard) "Dashboard" else "Radar") {
        onChange(settings.copy(dashboard = !settings.dashboard && !settings.todayLaunch, todayLaunch = settings.dashboard))
    } },
    { ValueChip("Today", "Updates · units · rain", onDaily) },
    {
        val context = androidx.compose.ui.platform.LocalContext.current
        ValueChip("Watch faces", "7 faces · Tabico & Scope") {
            context.startActivity(android.content.Intent(context, FaceGallery::class.java))
        }
    },
    { ValueChip("Pinch gesture", "2× ${settings.pinchDouble.label} · 3× ${settings.pinchTriple.label}", onPinch) },
    { Toggle("Loop", settings.loop) { onChange(settings.copy(loop = it)) } },
    {
        ValueChip("Frames", "${settings.frames}") {
            onChange(settings.copy(frames = cycle(WatchSettings.FRAME_CHOICES, settings.frames)))
        }
    },
    {
        ValueChip("Loop speed", "${settings.frameMs} ms a frame") {
            onChange(settings.copy(frameMs = cycle(WatchSettings.SPEED_CHOICES, settings.frameMs)))
        }
    },
    {
        ValueChip("Radar opacity", "${(settings.opacity * 100).toInt()}%") {
            onChange(settings.copy(opacity = cycle(WatchSettings.OPACITY_CHOICES, settings.opacity)))
        }
    },
    {
        ValueChip("Basemap", settings.basemap.label) {
            onChange(settings.copy(basemap = cycle(Basemap.entries, settings.basemap)))
        }
    },
    {
        ValueChip("Velocity unit", settings.speedUnit.label) {
            onChange(settings.copy(speedUnit = cycle(SpeedUnit.entries, settings.speedUnit)))
        }
    },
    {
        ValueChip(
            "My location",
            when (settings.locationMode) {
                LocationMode.Auto -> "Automatic · " + (here?.let { formatPoint(it[0], it[1]) } ?: "no fix yet")
                LocationMode.Manual -> "Set by hand · " + formatPoint(settings.homeLat, settings.homeLon)
                LocationMode.Off -> "Off"
            },
        ) { onLocation.setMode(cycle(LocationMode.entries, settings.locationMode)) }
    },
    {
        CrownChip(
            onClick = onLocation.setToMapCentre,
            label = { Text("Set location here") },
            secondaryLabel = { Text("the map's centre · or long-press the map") },
            colors = ChipDefaults.secondaryChipColors(),
            modifier = Modifier.fillMaxWidth(),
        )
    },
    {
        CrownChip(
            onClick = onLocation.locateNow,
            label = { Text("Locate me now") },
            secondaryLabel = { Text("fresh fix · switches to Automatic") },
            colors = ChipDefaults.secondaryChipColors(),
            modifier = Modifier.fillMaxWidth(),
        )
    },
    { Toggle("Warning polygons", settings.warnings) { onChange(settings.copy(warnings = it)) } },
    { Toggle("Storm tracks", settings.storms) { onChange(settings.copy(storms = it)) } },
    { Toggle("Recent map reports", settings.surfaceReports) { onChange(settings.copy(surfaceReports = it)) } },
    { Toggle("Range rings", settings.rings) { onChange(settings.copy(rings = it)) } },
    { ListHeader { Text("Forecast tile") } },
    { ValueChip("Phone reads the HRRR", everyLabel(settings.forecastEveryH) + " · select to change", tile.every) },
    { ValueChip("Read one now", "Your phone reads it and sends it", tile.now) },
) + ForecastTile.PRODUCTS.map { (slug, name) ->
    val row: Row = { Toggle("Graph: $name", slug in settings.tileProducts) { tile.toggle(slug) } }
    row
} + listOf<Row>(
    { ListHeader { Text("Phone companion") } },
    // Tap the state to ask the Data Layer for the phone's latest at once.
    { ValueChip("Phone link", phoneLinkText(relayed, phone.now) + " · select to check", phone.refresh) },
    {
        ValueChip(
            "Phone shows",
            relayed?.let { phoneShowsText(it) }?.ifEmpty { null } ?: "Nothing yet",
            phone.showPhoneView,
        )
    },
    { ValueChip("Phone detections", relayed?.counts ?: "none yet", onStorms) },
    { Toggle("Follow phone's map", settings.followPhone) { onChange(settings.copy(followPhone = it)) } },
    {
        CrownChip(
            onClick = phone.openHere,
            label = { Text("Open this map on phone") },
            secondaryLabel = { Text("${site.id} at the watch's view") },
            colors = ChipDefaults.primaryChipColors(),
            modifier = Modifier.fillMaxWidth(),
        )
    },
    { Toggle("Show phone detections", settings.relay) { onChange(settings.copy(relay = it)) } },
    {
        Toggle("Tornado alerts from phone", settings.notifyRelay) {
            onChange(settings.copy(notifyRelay = it))
        }
    },
    { Toggle("Colour legend", settings.legend) { onChange(settings.copy(legend = it)) } },
    {
        Toggle("Warning alerts on watch", settings.notifyWarnings) {
            onChange(settings.copy(notifyWarnings = it))
        }
    },
    {
        ValueChip("NWS alerts", if (alertCount == null) "Check coverage" else if (alertCount == 0) "none in force" else "$alertCount in force", onAlerts)
    },
    {
        ValueChip("Tile refresh", "every ${settings.refreshMin} min") {
            onChange(settings.copy(refreshMin = cycle(WatchSettings.REFRESH_CHOICES, settings.refreshMin)))
        }
    },
    {
        CrownChip(
            onClick = onRefreshNow,
            label = { Text("Refresh tile now") },
            colors = ChipDefaults.primaryChipColors(),
            modifier = Modifier.fillMaxWidth(),
        )
    },
) + updateRows(updates) + listOf<Row>(
    {
        Text(
            "Radar: NOAA NEXRAD Level 3 (Unidata bucket). Alerts: NWS. Map: USGS. No account; " +
                "nothing leaves the watch but the data requests.",
            fontSize = 10.sp,
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
        )
    },
)

/** Pick a site: "nearest" first, then the sites around the watch (or the map), nearest first. */
@Composable
fun SitesScreen(
    sites: List<Site>,
    around: DoubleArray,
    current: String,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
    phoneSite: String? = null,
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        // Opens on the chosen site (when it is among the 30 listed), else on "Nearest to me".
        val listed = Sites.nearest(sites, around[0], around[1], 30)
        val at = listed.indexOfFirst { it.id == current }
        val centre = when {
            current == PHONE_SITE -> 2
            current.isEmpty() || at < 0 -> 1
            else -> at + 3
        }
        WatchList(siteRows(sites, around, current, phoneSite, onPick), centre = centre)
    }
}

/** The site picker's rows: "nearest to me", then the 30 sites nearest [around]. */
fun siteRows(
    sites: List<Site>,
    around: DoubleArray,
    current: String,
    phoneSite: String? = null,
    onPick: (String) -> Unit,
): List<Row> {
    val header: List<Row> = listOf(
        { ListHeader { Text("Site") } },
        {
            CrownChip(
                onClick = { onPick("") },
                label = { Text("Nearest to me") },
                secondaryLabel = { Text(if (current.isEmpty()) "selected" else "follows the watch") },
                colors = if (current.isEmpty()) ChipDefaults.primaryChipColors() else ChipDefaults.secondaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        },
        {
            CrownChip(
                onClick = { onPick(PHONE_SITE) },
                label = { Text("Same as phone") },
                secondaryLabel = {
                    Text(
                        when {
                            phoneSite == null -> "when HookEcho runs on the phone"
                            current == PHONE_SITE -> "selected · $phoneSite"
                            else -> "follows the phone · $phoneSite"
                        },
                    )
                },
                colors = if (current == PHONE_SITE) ChipDefaults.primaryChipColors() else ChipDefaults.secondaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        },
    )
    return header + Sites.nearest(sites, around[0], around[1], 30).map { s ->
        val km = MapMath.km(around[0], around[1], s.lat, s.lon)
        val row: Row = {
            CrownChip(
                onClick = { onPick(s.id) },
                label = { Text("${s.id} · ${s.city}") },
                secondaryLabel = { Text("${s.state} · %.0f km".format(km)) },
                colors = if (s.id == current) ChipDefaults.primaryChipColors() else ChipDefaults.secondaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        row
    }
}
