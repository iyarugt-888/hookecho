package io.hookecho.HookEcho.wear

import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.semantics
import kotlinx.coroutines.launch
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.text.style.TextOverflow
import androidx.wear.compose.material.ToggleChipDefaults
import androidx.wear.compose.material.scrollAway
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
fun WatchList(rows: List<Row>, static: Boolean = false, centre: Int = 1, clock: String? = null,
    /** How far above the middle the first row opens, to show more of what follows it. */
    lift: androidx.compose.ui.unit.Dp = 0.dp,
    /** End with a Back row: the way out that needs no swipe, crown or hardware button. */
    back: Boolean = true,
) {
    if (static) {
        Column(
            Modifier.fillMaxSize().padding(top = if (clock != null) 36.dp else 24.dp, start = 10.dp, end = 10.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            rows.forEachIndexed { i, row ->
                FocusRow(i == centre, row)
            }
        }
        clock?.let { ClockText(null, it) }
        return
    }
    // Opens with [centre] in the middle (the current choice in a picker), a crown turn from either way.
    val list = rememberScalingLazyListState(
        initialCenterItemIndex = centre.coerceIn(0, maxOf(0, rows.size - 1)),
        initialCenterItemScrollOffset = with(androidx.compose.ui.platform.LocalDensity.current) { lift.roundToPx() },
    )
    // The scaling list takes no crown input by itself: CrownScroll routes it there (from the
    // activity, not through focus), with a tick an item.
    val target = remember { RowTarget() }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    val confirmation = remember { PinchConfirmation() }
    val goBack = rememberBack()
    var leaving by remember { androidx.compose.runtime.mutableFloatStateOf(0f) }
    CrownScroll(list, onEdge = { leaving = it }, onPinch = { action ->
        if (!list.isScrollInProgress && rows.isNotEmpty()) {
            when (action) {
                PinchAction.Next, PinchAction.Previous -> {
                    confirmation.clear()
                    val next = (list.centerItemIndex + if (action == PinchAction.Next) 1 else -1).coerceIn(0, rows.size - if (back) 0 else 1)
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
    val gap = if (LocalLook.current.compact) 2.dp else 4.dp
    Scaffold(
        timeText = { clock?.let { shown -> ClockText(list, shown, lift) } },
        positionIndicator = { PositionIndicator(list) },
    ) {
        ScalingLazyColumn(
            state = list,
            // By default the list stops where the second row is centred: a tall one would hold a lifted first row too high.
            autoCentering = androidx.wear.compose.foundation.lazy.AutoCenteringParams(itemIndex = if (lift > 0.dp) 0 else 1),
            modifier = Modifier.fillMaxWidth().semantics { dismiss { goBack(); true } },
            verticalArrangement = Arrangement.spacedBy(gap, Alignment.Top),
        ) {
            rows.forEachIndexed { index, row ->
                item {
                    val focused = list.centerItemIndex == index
                    CompositionLocalProvider(LocalTarget provides if (focused) target else null) {
                        // A heading, a note or the bar has nothing for the crown to select.
                        FocusRow(focused && target.action != null, row)
                    }
                }
            }
            if (back) item {
                CompositionLocalProvider(LocalTarget provides if (list.centerItemIndex == rows.size) target else null) {
                    FocusRow(list.centerItemIndex == rows.size) { ValueChip("Back", "Previous screen", goBack) }
                }
            }
        }
    }
    ExitArc(leaving)
}

/** The time over a list's first screen; it leaves with the first row instead of covering the next. */
@Composable
private fun ClockText(list: androidx.wear.compose.foundation.lazy.ScalingLazyListState?, shown: String, lift: androidx.compose.ui.unit.Dp = 0.dp) {
    androidx.wear.compose.material.TimeText(
        modifier = if (list == null) Modifier else Modifier.scrollAway(list, itemIndex = 0, offset = lift),
        timeTextStyle = androidx.wear.compose.material.TimeTextDefaults.timeTextStyle(color = Ink.quiet),
        timeSource = object : androidx.wear.compose.material.TimeSource {
            override val currentTime: String @Composable get() = shown
        },
    )
}

/** Where the crown is: an amber edge that arrives with the row and leaves with it. */
@Composable
private fun FocusRow(focused: Boolean, row: Row) {
    val edge by androidx.compose.animation.core.animateFloatAsState(
        if (focused) 1f else 0f,
        androidx.compose.animation.core.tween(if (LocalLook.current.still) 0 else Motion.SELECT), label = "selection",
    )
    Box(
        Modifier.fillMaxWidth().padding(horizontal = 6.dp)
            .drawWithContent {
                drawContent()
                if (edge > 0f) {
                    val w = 2.dp.toPx()
                    drawRoundRect(
                        Ink.select, androidx.compose.ui.geometry.Offset(w / 2, w / 2),
                        androidx.compose.ui.geometry.Size(size.width - w, size.height - w),
                        androidx.compose.ui.geometry.CornerRadius(minOf(26.dp.toPx(), size.height / 2)),
                        androidx.compose.ui.graphics.drawscope.Stroke(w), alpha = edge,
                    )
                }
            }
            .padding(3.dp),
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
    icon: (@Composable BoxScope.() -> Unit)? = null,
) {
    CrownAction(onClick)
    Chip(
        onClick = onClick, label = label, secondaryLabel = secondaryLabel, colors = colors, icon = icon,
        modifier = modifier.heightIn(min = if (LocalLook.current.compact) 44.dp else 50.dp),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 5.dp),
    )
}

@Composable
internal fun ValueChip(label: String, value: String, onClick: () -> Unit) = MarkedChip(label, value, null, onClick)

/** A row with a coloured bar at its start: a warning's own colour beside its name, never instead of it. */
@Composable
internal fun MarkedChip(label: String, value: String, mark: Color?, onClick: () -> Unit) {
    CrownChip(
        onClick = onClick,
        label = { Text(label) },
        secondaryLabel = { Text(value, maxLines = 2, overflow = TextOverflow.Ellipsis) },
        icon = mark?.let { tint -> { Box(Modifier.size(5.dp, 26.dp).background(tint, RoundedCornerShape(3.dp))) } },
        colors = rowColors(),
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
internal fun Toggle(label: String, checked: Boolean, note: String? = null, onChange: (Boolean) -> Unit) {
    CrownAction { onChange(!checked) }
    ToggleChip(
        checked = checked,
        onCheckedChange = onChange,
        label = { Text(label) },
        secondaryLabel = note?.let { { Text(it) } },
        toggleControl = { Switch(checked = checked) },
        colors = ToggleChipDefaults.toggleChipColors(
            checkedStartBackgroundColor = Ink.surface, checkedEndBackgroundColor = Ink.surface,
            uncheckedStartBackgroundColor = Ink.surface, uncheckedEndBackgroundColor = Ink.surface,
            checkedToggleControlColor = accentColor,
        ),
        modifier = Modifier.fillMaxWidth().heightIn(min = if (LocalLook.current.compact) 44.dp else 50.dp),
    )
}

/**
 * The radar settings: product, site, loop, frames, speed, opacity, basemap, units, location
 * (automatic, set by hand, or off), warning polygons, alerts and
 * how often the tile and complication refresh. Every chip changes one thing and shows its value;
 * swipe right to go back to the map.
 */
@Composable
internal fun SettingsScreen(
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
    onCrown: () -> Unit = {},
    alerts: WatchAlerts = WatchAlerts(),
    home: ((Home) -> Unit)? = null,
) {
    val groups = settingsGroups(
        settings, site, onChange, onSites, onLocation, onRefreshNow, onAlerts, alertCount, here,
        onStorms = onStorms, stormCount = stormCount, onCentre = onCentre, onCentreSite = onCentreSite,
        onProducts = onProducts,
        relayed = relayed,
        phone = phone,
        onArchive = onArchive,
        tile = tile,
        updates = updates,
        onPinch = onPinch, onCrown = onCrown, onDaily = onDaily,
    )
    // One level down: the group open, by title, kept while a screen it leads to is up.
    var opened by rememberSaveable { mutableStateOf<String?>(null) }
    val group = groups.firstOrNull { it.title == opened }
    if (group != null) {
        androidx.activity.compose.BackHandler { opened = null }
        WeatherMenu("settings-${group.title}", group.rows, { opened = null }, back = true)
        return
    }
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val list = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
        val rows = settingsIndex(groups) { opened = it }
        list.SaveableStateProvider("settings") {
            if (home != null) HomeList(null, alerts, phone.now, home, rows) else WatchList(rows)
        }
    }
}

/** The settings screen: quick moves, then a row a group with what it is set to. */
internal fun settingsIndex(groups: List<SettingsGroup>, open: (String) -> Unit): List<Row> =
    groups.first().rows + listOf<Row>({ ListHeader { Text("Settings") } }) +
        groups.drop(1).map { g -> { ValueChip(g.title, g.now ?: "Open") { open(g.title) } } }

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
 * The phone link's state: "KTLX · 3 detections · 2 min ago", "No markers · KTLX · 4 min ago", or how
 * to start it.
 */
fun phoneLinkText(r: Relayed?, now: java.time.Instant): String {
    if (r == null) return "Nothing yet: open HookEcho on your phone"
    val age = java.time.Duration.between(r.received, now).toMinutes().coerceAtLeast(0)
    val ago = if (age == 0L) "now" else "$age min ago"
    if (!r.fresh(now)) return "Last heard $ago · open HookEcho on your phone"
    return if (r.marks.isEmpty()) "No markers · ${r.site} · $ago" else "${r.site} · ${r.marks.size} detections · $ago"
}

/** What the phone companion rows do; the defaults do nothing (off-device renders). */
/** The forecast tile's settings: the phone's interval, a reading now, the graphs shown. */
data class TileActions(
    val edit: () -> Unit = {},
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
    onCrown: () -> Unit = {},
): List<Row> = settingsGroups(
    settings, site, onChange, onSites, onLocation, onRefreshNow, onAlerts, alertCount, here, onStorms, stormCount, onCentre,
    onCentreSite, onProducts, relayed, phone, onArchive, tile, updates, onDaily, onPinch, onCrown,
).flatMap { it.rows }

/** One part of the settings: a title, what it is set to now, and its rows. */
class SettingsGroup(val title: String, val now: String?, val rows: List<Row>)

/** The settings in their groups. The first, quick moves, shows on the settings screen itself. */
fun settingsGroups(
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
    onCrown: () -> Unit = {},
): List<SettingsGroup> = listOf(
    SettingsGroup("Go to", null, listOf<Row>(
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
        { ValueChip("Forecasts", "HRRR · GFS · environment", phone.forecast) },
        { ValueChip("Cell trends", phone.cellsText ?: "From your phone · none yet", phone.cells) },
    )),
    SettingsGroup("Radar", "${site.id} · ${settings.product.label}", listOf<Row>(
        { ListHeader { Text("Radar") } },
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
            ValueChip("Velocity unit", settings.speedUnit.label) {
                onChange(settings.copy(speedUnit = cycle(SpeedUnit.entries, settings.speedUnit)))
            }
        },
    )),
    SettingsGroup("Map", "${settings.basemap.label} · overlays", listOf<Row>(
        { ListHeader { Text("Map") } },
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
        { Toggle("Warning polygons", settings.warnings) { onChange(settings.copy(warnings = it)) } },
        { Toggle("Storm tracks", settings.storms) { onChange(settings.copy(storms = it)) } },
        { Toggle("Recent map reports", settings.surfaceReports) { onChange(settings.copy(surfaceReports = it)) } },
        { Toggle("Range rings", settings.rings) { onChange(settings.copy(rings = it)) } },
        { Toggle("Colour legend", settings.legend) { onChange(settings.copy(legend = it)) } },
    )),
    SettingsGroup("Location", settings.locationMode.label, listOf<Row>(
        { ListHeader { Text("Location") } },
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
                colors = rowColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        },
        {
            CrownChip(
                onClick = onLocation.locateNow,
                label = { Text("Locate me now") },
                secondaryLabel = { Text("fresh fix · switches to Automatic") },
                colors = rowColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        },
    )),
    SettingsGroup("Alerts", if (alertCount == null) "Check coverage" else if (alertCount == 0) "None in force" else "$alertCount in force", listOf<Row>(
        { ListHeader { Text("Alerts") } },
        {
            ValueChip("NWS alerts", if (alertCount == null) "Check coverage" else if (alertCount == 0) "none in force" else "$alertCount in force", onAlerts)
        },
        {
            Toggle("Warning alerts on watch", settings.notifyWarnings) {
                onChange(settings.copy(notifyWarnings = it))
            }
        },
        {
            Toggle("Experimental tornado buzz", settings.notifyRelay, "The phone's radar guess, not an NWS warning") {
                onChange(settings.copy(notifyRelay = it))
            }
        },
    )),
    SettingsGroup("Phone companion", phoneLinkText(relayed, phone.now), listOf<Row>(
        { ListHeader { Text("Phone companion") } },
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
                colors = actionColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        },
        { Toggle("Show phone detections", settings.relay) { onChange(settings.copy(relay = it)) } },
    )),
    SettingsGroup("Tiles & faces", "Today · HRRR · Radar", listOf<Row>(
        { ListHeader { Text("Tiles & faces") } },
        { ValueChip("Watch tiles", "Today · HRRR · Radar", tile.edit) },
        { ValueChip("Today", "Updates · units · rain", onDaily) },
        {
            val context = androidx.compose.ui.platform.LocalContext.current
            ValueChip("Watch faces", "7 faces · Tabico & Scope") {
                context.startActivity(android.content.Intent(context, FaceGallery::class.java))
            }
        },
        {
            val context = androidx.compose.ui.platform.LocalContext.current
            ValueChip("Complications", "Create weather rules") {
                context.startActivity(android.content.Intent(context, RuleEditor::class.java))
            }
        },
        {
            CrownChip(
                onClick = onRefreshNow,
                label = { Text("Refresh tile now") },
                colors = actionColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        },
    )),
    SettingsGroup("App", "Start screen · look · crown · pinch", listOf<Row>(
        { ListHeader { Text("App") } },
        { ValueChip("Start screen", if(settings.todayLaunch) "Today" else if(settings.dashboard) "Now" else "Radar") {
            onChange(settings.copy(dashboard = !settings.dashboard && !settings.todayLaunch, todayLaunch = settings.dashboard))
        } },
        { ValueChip("Crown", crownText(settings.crown), onCrown) },
        { ValueChip("Pinch gesture", "2× ${settings.pinchDouble.label} · 3× ${settings.pinchTriple.label}", onPinch) },
        { ListHeader { Text("Look") } },
        {
            MarkedChip("Accent", settings.accent.label, Color(settings.accent.argb)) {
                onChange(settings.copy(accent = cycle(Accent.entries, settings.accent)))
            }
        },
        { Toggle("Closer rows", settings.compact) { onChange(settings.copy(compact = it)) } },
        { Toggle("Reduce motion", settings.still) { onChange(settings.copy(still = it)) } },
    )),
    SettingsGroup("Updates", updates.installed.ifEmpty { null }, updateRows(updates)),
    SettingsGroup("Sources", "NOAA · NWS · USGS", listOf<Row>(

        {
            Text(
                "Radar: NOAA NEXRAD Level 3 (Unidata bucket). Alerts: NWS. Map: USGS. No account. " +
                    "To ask which alerts cover you, your location goes to the NWS (api.weather.gov) to about 10 m. " +
                    "Set My location to Off to stop that.",
                fontSize = 10.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            )
        },
    )),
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
                colors = if (current.isEmpty()) actionColors() else rowColors(),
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
                colors = if (current == PHONE_SITE) actionColors() else rowColors(),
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
                colors = if (s.id == current) actionColors() else rowColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        row
    }
}
