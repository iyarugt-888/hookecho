package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.DailyPoint
import io.hookecho.HookEcho.RadarOffer
import android.Manifest
import android.graphics.Bitmap
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Button
import androidx.wear.compose.material.ButtonDefaults
import androidx.wear.compose.material.MaterialTheme
import androidx.wear.compose.material.Text
import androidx.wear.compose.material.TimeText
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.time.Duration
import java.time.Instant

abstract class CrownActivity : ComponentActivity() {
    private val rim = RimCrown()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        CrownTune.now = WatchSettings.load(this).crown
    }

    /** Every crown turn goes to the screen on top ([CrownBus]), whatever Compose has focused. */
    override fun dispatchGenericMotionEvent(ev: android.view.MotionEvent): Boolean {
        if (ev.action == android.view.MotionEvent.ACTION_SCROLL &&
            ev.isFromSource(android.view.InputDevice.SOURCE_ROTARY_ENCODER)
        ) {
            val px = -ev.getAxisValue(android.view.MotionEvent.AXIS_SCROLL) *
                android.view.ViewConfiguration.get(this).scaledVerticalScrollFactor
            PinchGuard.input()
            if (CrownBus.dispatch(px)) return true
        }
        return super.dispatchGenericMotionEvent(ev)
    }

    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean {
        PinchGuard.input()
        return rimTurn(ev) || super.dispatchTouchEvent(ev)
    }

    /** True when the touch is a turn along the rim, which the screen underneath must not see. */
    private fun rimTurn(ev: android.view.MotionEvent): Boolean {
        val w = window.decorView.width
        val h = window.decorView.height
        when (ev.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN -> {
                rim.end()
                if (CrownTune.now.rim) rim.down(ev.x, ev.y, w, h)
            }
            android.view.MotionEvent.ACTION_MOVE -> {
                val before = rim.claimed
                val px = rim.move(ev.x, ev.y, w, h)
                if (rim.claimed && !before) {
                    // What had the touch so far has to let go of it: no tap, press or pan follows.
                    val cancel = android.view.MotionEvent.obtain(ev).apply { action = android.view.MotionEvent.ACTION_CANCEL }
                    super.dispatchTouchEvent(cancel)
                    cancel.recycle()
                }
                if (px != null && px != 0f) CrownBus.dispatch(px)
                return rim.claimed
            }
            android.view.MotionEvent.ACTION_UP, android.view.MotionEvent.ACTION_CANCEL ->
                return rim.claimed.also { rim.end() }
        }
        return rim.claimed
    }
}

/**
 * The watch's radar: a round, pannable map with the latest loop on it.
 *
 * Drag pans; the crown zooms while the loop plays and steps frames once it is paused (a tap on
 * the caption swaps the two; a tick under the finger each step); double tap zooms in. A tap reads
 * the gate under the finger in the product's own units and how far it is from you, a long press
 * opens point commands (as does rocking the crown, for who has turned that on). NWS warning polygons are drawn over the radar. The buttons at the
 * bottom pause the loop, open the alerts (when any are in force) and open the settings, whose
 * "Go to" rows centre the map on you, the radar or a storm from the storms list. Every list
 * screen scrolls with the crown ([CrownBus]).
 * Swipe-to-dismiss is off for this activity (a pan would close it); system buttons retain their OS behavior, and
 * the settings screens swipe away as usual.
 */
class MapActivity : CrownActivity() {
    private val radar by lazy { Radar() }
    /** Bumped when the forecast tile opens the app, so it shows the forecast screen. */
    private val openAlerts = mutableIntStateOf(0)
    /** Bumped each time the app is looked at again: its timers stand still while the watch sleeps. */
    private val resumed = mutableIntStateOf(0)
    private val openTemperature = mutableIntStateOf(0)
    private val openToday = mutableIntStateOf(0)
    private val openForecast = mutableIntStateOf(0)

    private val mapLaunch = mutableStateOf(0 to "")
    private fun route(intent: android.content.Intent?) {
        when (val target = intent?.getStringExtra(EXTRA_SCREEN)) {
            SCREEN_FORECAST -> openForecast.intValue++
            SCREEN_TEMPERATURE -> openTemperature.intValue++
            SCREEN_TODAY -> openToday.intValue++
            SCREEN_ALERTS -> openAlerts.intValue++
            "rules", "layers", "tiles", "dashboard", SCREEN_RADAR, SCREEN_RAIN, SCREEN_GAUGES, SCREEN_PRECIP ->
                mapLaunch.value = (mapLaunch.value.first + 1) to target
            else -> if (target?.startsWith("pin/") == true) mapLaunch.value = (mapLaunch.value.first + 1) to target
        }
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        route(intent)
    }

    companion object {
        /** Which screen a launch opens on: [SCREEN_FORECAST] from the forecast tile. */
        const val EXTRA_SCREEN = "screen"
        const val SCREEN_TEMPERATURE = "temperature"
        const val SCREEN_RADAR = "radar"
        const val SCREEN_PRECIP = "precip"
        const val SCREEN_RAIN = "rain"
        const val SCREEN_GAUGES = "gauges"
        const val SCREEN_TODAY = "today"
        const val SCREEN_ALERTS = "alerts"
        fun alertsIntent(context: android.content.Context) = android.content.Intent(context, MapActivity::class.java)
            .setAction("${context.packageName}.alerts")
            .putExtra(EXTRA_SCREEN, SCREEN_ALERTS)
            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK or android.content.Intent.FLAG_ACTIVITY_SINGLE_TOP)
        const val SCREEN_FORECAST = "forecast"
    }
    /** Bumped when the permission dialog is answered, so Automatic tries for a fix again. */
    private val locationAnswered = mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val sites = loadSites(this)
        // The tile and complication stay fresh from first launch, not only after a settings change.
        RefreshWorker.schedule(this, WatchSettings.load(this).refreshMin, replace = false)
        // Settle an update a killed process left half done, and catch up with the phone's build.
        runCatching { WatchUpdater.resume(applicationContext) }
        val askLocation = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
            locationAnswered.value++
        }
        // Warning alerts are on by default; ask once for leave to post them (Android 13 and later).
        val askNotify = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}
        if (android.os.Build.VERSION.SDK_INT >= 33 && WatchSettings.load(this).notifyWarnings &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED &&
            savedInstanceState == null
        ) {
            askNotify.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        // A rebuilt activity still holds the intent that first opened it: following it again would
        // throw away where the person went from there.
        if (savedInstanceState == null) route(intent)
        setContent {
            WatchApp(
                sites = sites,
                radar = radar,
                load = { WatchSettings.load(this) },
                save = { s ->
                    WatchSettings.save(this, s)
                    RefreshWorker.schedule(this, s.refreshMin)
                },
                position = { autoPosition(this) },
                fresh = { freshFix(this) },
                askLocation = {
                    askLocation.launch(
                        arrayOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION),
                    )
                },
                refreshNow = { RefreshWorker.runNow(this) },
                locationAnswered = locationAnswered.intValue,
                openForecast = openForecast.intValue,
                openAlerts = openAlerts.intValue,
                resumed = resumed.intValue,
                openTemperature = openTemperature.intValue,
                mapLaunch = mapLaunch.value,
                openToday = openToday.intValue,
            )
        }
    }

    override fun onResume() {
        super.onResume()
        resumed.intValue++
    }

    override fun onDestroy() {
        super.onDestroy()
        radar.close()
    }
}

private enum class Screen { Wheel, Tools, PhoneView, Today, Map, Dashboard, Places, Place, Observations, Rivers, Rain, Pinch, Crown, Tiles, Settings, Sites, Alerts, Alert, Storms, Track, Products, PhoneCells, PhoneCell, CellTrend, Forecast, ForecastChart, Comparison, Archive, Weather, Models }

@Composable
private fun WatchApp(
    sites: List<Site>,
    radar: Radar,
    load: () -> WatchSettings,
    save: (WatchSettings) -> Unit,
    position: () -> DoubleArray?,
    fresh: suspend () -> DoubleArray?,
    askLocation: () -> Unit,
    refreshNow: () -> Unit,
    locationAnswered: Int,
    openForecast: Int = 0,
    openAlerts: Int = 0,
    resumed: Int = 0,
    openTemperature: Int = 0,
    mapLaunch: Pair<Int, String> = 0 to "",
    openToday: Int = 0,
) {
    val context = LocalContext.current
    var settings by remember { mutableStateOf(load()) }
    HookTheme(settings.look()) {
    val tileScope = rememberCoroutineScope()
    val update: (WatchSettings) -> Unit = { s ->
        val radarChanged = Snapshot.sourceChanged(settings, s)
        val unitsChanged = settings.speedUnit != s.speedUnit
        val dailyChanged = settings.rainThreshold != s.rainThreshold || settings.fahrenheit != s.fahrenheit || unitsChanged
        val tileChanged = settings.tileMetric != s.tileMetric || settings.tileHours != s.tileHours ||
            settings.tilePlots != s.tilePlots || settings.radarPanel != s.radarPanel || settings.tileProducts != s.tileProducts
        val accentChanged = settings.accent != s.accent
        settings = if (s.product == settings.product) s else s.copy(previousProduct = settings.product)
        save(settings)
        // Invalidate the host's old reading even when a replacement needs connectivity.
        if (radarChanged) refreshNow()
        if (radarChanged || unitsChanged) tileScope.launch(Dispatchers.IO) {
            RefreshWorker.notifySurfaces(context)
        }
        if (dailyChanged || accentChanged) PinTile.refresh(context)
        if (dailyChanged || tileChanged) TodayStore.refresh(context)
        if (tileChanged) tileScope.launch(Dispatchers.IO) {
            androidx.wear.tiles.TileService.getUpdater(context).requestUpdate(RadarTileService::class.java)
            runCatching { ForecastTile.refresh(context) }
        }
    }
    val history = androidx.compose.runtime.saveable.rememberSaveable(
        saver = androidx.compose.runtime.saveable.listSaver<RouteHistory<Screen>, String>(
            { it.path.map(Screen::name) },
            // A name this version does not know is skipped, not guessed at.
            { names -> RouteHistory(Screen.Map).apply { restore(names.mapNotNull { n -> Screen.entries.firstOrNull { it.name == n } }) } },
        ),
    ) {
        RouteHistory(Screen.Map).apply {
            if (openAlerts + openTemperature + openForecast + openToday + mapLaunch.first == 0) {
                if (settings.todayLaunch) open(Screen.Today) else if (settings.dashboard) open(Screen.Dashboard)
            }
        }
    }
    var screen by remember { mutableStateOf(history.current) }
    fun open(next: Screen) { screen = history.open(next) }
    val dismiss: () -> Unit = { screen = history.back() }
    // The watch's own position (Automatic): the last known one at once, then a fresh fix.
    var fix by remember { mutableStateOf(position()) }
    var locating by remember { mutableIntStateOf(0) }
    LaunchedEffect(settings.locationMode, locating, locationAnswered) {
        if (settings.locationMode != LocationMode.Auto) return@LaunchedEffect
        fresh()?.let { fix = it }
    }
    val here = settings.home(fix)
    var selectedTrack by remember { mutableStateOf<TrackSnapshot?>(null) }
    var opened by remember { mutableStateOf<Alert?>(null) }
    // What outlives the activity is which one, never what it said: see RouteRestore.kt.
    var trackKey by rememberSaveable { mutableStateOf<String?>(null) }
    var openedId by rememberSaveable { mutableStateOf<String?>(null) }
    fun openAlert(a: Alert) { opened = a; openedId = a.id; open(Screen.Alert) }
    LaunchedEffect(settings.crown) { CrownTune.now = settings.crown }
    val scope = rememberCoroutineScope()
    // Keep the latest phone detections and recheck their age every minute.
    val relayed by Relay.latest.collectAsState()
    var gauges by remember { mutableStateOf(emptyList<Gauge>()) }
    var stations by remember { mutableStateOf(emptyList<StationReport>()) }
    var clock by remember { mutableStateOf(Instant.now()) }
    /** The phone's last table has been read from storage, so a missing cell really is missing. */
    var phoneRead by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        withContext(Dispatchers.IO) { Relay.load(context) }
        withContext(Dispatchers.IO) { PhoneData.load(context) }
        phoneRead = true
        // Catch up at once from the Data Layer, in case the listener missed the latest.
        Relay.pull(context)
        PhoneData.pull(context)
    }
    // Behind the watch face only the warnings below keep their own time.
    val shown = screenLifecycle()
    LaunchedEffect(shown) {
        while (true) {
            shown.shownDelay(60_000L - System.currentTimeMillis() % 60_000L)
            clock = Instant.now()
        }
    }
    val relay = relayed?.takeIf { settings.archive == null && settings.relay && it.fresh(clock) }
    val relayMarks = relay?.marks.orEmpty()
    // "Same as phone" follows the radar HookEcho on the phone last relayed.
    val phoneSite = relayed?.takeIf { it.fresh(clock) }?.site
    val site = remember(settings.site, here, sites, phoneSite) {
        sites.firstOrNull { it.id == wantedSite(settings.site, phoneSite) }
            ?: here?.let { Sites.nearest(sites, it[0], it[1], 1).firstOrNull() }
            ?: sites.firstOrNull { it.id == "KTLX" } ?: sites.first()
    }
    // NWS alerts: at "me" and across the site's state, every five minutes while the app is open.
    val pointUrl = here?.let { NwsAlerts.pointUrl(it[0], it[1]) }
    var feed by remember(site.state, pointUrl) { mutableStateOf(WatchAlerts(notice = "Checking NWS…")) }
    var alertsAnswered by remember(site.state, pointUrl) { mutableStateOf(false) }
    val alerts = remember(feed, clock) { feed.active(clock) }
    LaunchedEffect(openAlerts) {
        if (openAlerts > 0) open(Screen.Alerts)
    }
    var recheck by remember { mutableIntStateOf(0) }
    LaunchedEffect(resumed) {
        clock = Instant.now()
        if (settings.locationMode == LocationMode.Auto && resumed > 1 && position() == null) locating++
        if (alertsAnswered && listOfNotNull(feed.hereAt, feed.areaAt).none { it > clock.minusSeconds(300) }) recheck++
    }
    LaunchedEffect(site.state, pointUrl, openAlerts, recheck) {
        WarningComplication.refresh(context)
        while (true) {
            val (point, area) = withContext(Dispatchers.IO) {
                val requested = Instant.now()
                val local = if (pointUrl == null) emptyList() else NwsAlerts.fetch(pointUrl)
                if (pointUrl != null && local != null) {
                    WarningComplication.publish(context, pointUrl, local, requested)
                }
                local to NwsAlerts.fetch(NwsAlerts.areaUrl(site.state))
            }
            val checked = Instant.now()
            clock = checked
            feed = feed.refreshed(point, area, checked).let {
                when {
                    pointUrl == null -> it.copy(notice = if (area != null) "State only · ${site.state}" else it.notice, hereAt = null)
                    settings.locationMode == LocationMode.Auto && position() == null -> it.copy(notice = it.notice ?: "Location over 15 min old")
                    else -> it
                }
            }
            alertsAnswered = true
            delay(if (point == null || area == null) 60_000 else 300_000)
        }
    }
    // The radar's storm cells (NST, a few kB, plus NMD rotation), every volume or so while open:
    // drawn on the map and listed on the storms screen.
    var storms by remember(site.id, settings.archiveAt, settings.storms) { mutableStateOf<StormCells?>(null) }
    var stormFailed by remember(site.id, settings.archiveAt, settings.storms) { mutableStateOf(false) }
    LaunchedEffect(site.id, settings.storms, settings.archiveAt) {
        if (!settings.storms) return@LaunchedEffect
        val at = settings.archive
        while (true) {
            val got = withContext(Dispatchers.IO) { StormCells.fetch(site.id, at) }
            stormFailed = got == null
            if (got != null) storms = got
            // An archive time's cells do not change: once is enough.
            if (got != null && at != null) return@LaunchedEffect
            shown.shownDelay(if (got == null) 60_000 else 180_000)
        }
    }
    // Saved with the screen: with the site left on "nearest" the settings do not say where the map was.
    val lastView = remember { arrayOfNulls<View>(1) }
    var view by rememberSaveable(site.id, stateSaver = viewSaver) {
        mutableStateOf(startView(settings, site, lastView[0]))
    }
    androidx.compose.runtime.SideEffect { lastView[0] = view }

    val store = remember(context) { SavedPlace.store(context) }
    var places by remember { mutableStateOf(SavedPlace.decode(store.getString("points", "[]") ?: "[]", sites)) }
    val placeSaver = androidx.compose.runtime.saveable.Saver<SavedPlace, String>(
        { SavedPlace.encode(listOf(it)) }, { SavedPlace.decode(it, sites).firstOrNull() },
    )
    var selectedPlace by rememberSaveable(stateSaver = placeSaver) { mutableStateOf(SavedPlace(site.id, view.lat, view.lon, view.zoom)) }
    var candidate by rememberSaveable(stateSaver = placeSaver) { mutableStateOf(selectedPlace) }
    fun savePlaces(items: List<SavedPlace>) {
        places = items
        store.edit().putString("points", SavedPlace.encode(items)).apply()
    }

    // The phone's graphs: its storm cells and the forecasts it read for the watch.
    val phoneCells by PhoneData.cells.collectAsState()
    val forecasts by PhoneData.forecasts.collectAsState()
    var cellSite by rememberSaveable { mutableStateOf("") }
    var cellId by rememberSaveable { mutableStateOf<String?>(null) }
    /** Picked while this activity has been up. One from before has to be fresh to come back. */
    var cellPicked by remember { mutableStateOf(false) }
    var trend by rememberSaveable { mutableStateOf(TrendKind.Reflectivity) }
    var forecastHours by rememberSaveable { mutableIntStateOf(48) }
    /** The forecast is for me (or the map's centre when I am not known), or for the map's centre. */
    var forecastAtMap by rememberSaveable { mutableStateOf(false) }
    var chartProduct by rememberSaveable { mutableStateOf("t2m") }
    var compare by rememberSaveable { mutableStateOf(false) }
    var comparison by rememberSaveable { mutableStateOf(CompareSet.Workspace) }
    var link by remember { mutableStateOf<String?>(null) }
    var group by rememberSaveable { mutableStateOf(ForecastGroup.Overview) }
    var askAgain by remember { mutableIntStateOf(0) }
    var lastRetry by remember { mutableIntStateOf(0) }
    /** A point long-pressed on the map ("HRRR forecast here"), until "Where" is changed. */
    var analysisView by rememberSaveable(stateSaver = viewSaver) { mutableStateOf(view) }
    var stationPoint by rememberSaveable { mutableStateOf(doubleArrayOf(view.lat, view.lon)) }
    var forecastPin by rememberSaveable { mutableStateOf<DoubleArray?>(null) }
    /** The chart shows the phone's background forecast rather than an asked-for one. */
    var chartFromBackground by rememberSaveable { mutableStateOf(false) }
    val background by PhoneData.background.collectAsState()
    LaunchedEffect(openTemperature) {
        if (openTemperature > 0) {
            withContext(Dispatchers.IO) { PhoneData.load(context) }
            if (PhoneData.background.value?.temperature(Instant.now()) == null) {
                toast(context, "HRRR tile temperature unavailable")
            } else {
                chartProduct = "t2m"
                compare = false
                chartFromBackground = true
                open(Screen.ForecastChart)
            }
        }
    }
    LaunchedEffect(openForecast) {
        if (openForecast > 0) {
            forecastPin = null
            open(Screen.Forecast)
        }
    }
    // The phone keeps the interval's record; a forecast from it says what it is.
    LaunchedEffect(background?.everyH) {
        background?.everyH?.takeIf { it > 0 && it != settings.forecastEveryH }?.let { update(settings.copy(forecastEveryH = it)) }
    }
    val tilePoint = here ?: doubleArrayOf(view.lat, view.lon)
    val tileActions = TileActions(
        edit = { open(Screen.Tiles) },
        every = {
            val next = FORECAST_EVERY[(FORECAST_EVERY.indexOf(settings.forecastEveryH) + 1) % FORECAST_EVERY.size]
            update(settings.copy(forecastEveryH = next))
            PhoneData.configureBackground(context, hours = next, products = settings.tileProducts, position = tilePoint) { n ->
                if (n == 0) toast(context, "No phone connected")
            }
        },
        now = {
            PhoneData.configureBackground(context, products = settings.tileProducts, position = tilePoint, now = true) { n ->
                toast(context, if (n == 0) "No phone connected" else "Sent HRRR request")
            }
        },
        toggle = { slug ->
            val next = ForecastTile.toggle(settings.tileProducts, slug)
            if (next == settings.tileProducts) {
                toast(context, if (slug in next) "At least one graph" else "Up to ${ForecastTile.MAX} graphs")
            } else {
                update(settings.copy(tileProducts = next))
                PhoneData.configureBackground(context, products = next, position = tilePoint)

            }
        },
    )
    val forecastPoint = forecastPin ?: if (!forecastAtMap && here != null) here else doubleArrayOf(view.lat, view.lon)
    val overview = ForecastAsk(forecastPoint[0], forecastPoint[1], forecastHours, phoneModels = false, product = null, group = group)
    val wanted = when (screen) {
        Screen.Forecast -> overview
        Screen.ForecastChart -> when {
            chartFromBackground && compare -> background?.let {
                ForecastAsk(it.lat, it.lon, it.hours, false, null).comparing(comparison, chartProduct)
            }
            chartFromBackground -> null
            compare -> overview.comparing(comparison, chartProduct)
            else -> overview
        }
        else -> null
    }
    // Ask the phone for what is on screen, unless a finished answer to the same ask is fresh.
    LaunchedEffect(wanted?.id, askAgain) {
        val ask = wanted ?: return@LaunchedEffect
        link = null
        withContext(Dispatchers.IO) { PhoneData.load(context) }
        val have = PhoneData.forecasts.value[ask.id]?.takeIf(ask::matches)
        if (have?.fresh(Instant.now()) == true && askAgain == lastRetry) return@LaunchedEffect
        lastRetry = askAgain
        PointClient.request(context, ask) { link = it }
    }

    // Follow the phone's map: recentre when the phone's centre moves (the watch keeps its zoom).
    val phoneCentre = relayed?.takeIf { settings.followPhone && it.fresh(clock) }?.phoneCentre
    LaunchedEffect(phoneCentre?.toList()) {
        phoneCentre?.let { view = View(it[0], it[1], view.zoom) }
    }
    BackHandler(enabled = screen != Screen.Map, onBack = dismiss)
    var dailyPoint by rememberSaveable(stateSaver = dailySaver) { mutableStateOf(TodayStore.selected(context) ?: DailyPoint.of(tilePoint[0], tilePoint[1])) }
    var dailyVisit by remember { mutableIntStateOf(0) }
    var dailySetup by rememberSaveable { mutableStateOf(false) }
    var dailyPrecip by rememberSaveable { mutableStateOf(false) }
    fun today(point:DailyPoint?=null,setup:Boolean=false,precip:Boolean=false){
        dailyPrecip = precip
        dailyPoint=point ?: TodayStore.selected(context) ?: DailyPoint.of(tilePoint[0],tilePoint[1])
        dailyVisit++
        dailySetup=setup
        open(Screen.Today)
    }
    LaunchedEffect(openToday){ if(openToday>0) today() }
    var quickLayer by rememberSaveable(site.id) { mutableStateOf(false) }
    var layersOpen by rememberSaveable(site.id) { mutableStateOf(false) }
    // Each opening starts afresh; a rebuilt activity keeps the one that was up.
    var modelVisit by rememberSaveable { mutableIntStateOf(0) }
    var modelStart by rememberSaveable { mutableStateOf<String?>(null) }
    /** What the pin that was opened had read, to show before anything is asked for. */
    var modelHeld by remember { mutableStateOf<ModelReading?>(null) }
    fun models(start: ModelView?, held: ModelReading? = null) {
        modelHeld = held
        modelStart = start?.json()?.toString()
        modelVisit++
        open(Screen.Models)
    }
    /** The very view a pin names. A model line opens on the runs its card or tile was read from. */
    suspend fun openPin(p: Pin) {
        when (p) {
            is ModelPin -> {
                val r = withContext(Dispatchers.IO) { PinStore.model(context, p) }
                models(if (r == null) p.view else p.view.copy(run = r.line.key.run,
                    pinModel = r.ref?.key?.model ?: p.view.pinModel, pinRun = r.ref?.key?.run ?: p.view.pinRun), r)
            }
            is RadarPin -> {
                view = View(p.lat, p.lon, p.zoom)
                update(settings.copy(site = p.site, product = p.product, tilt = p.tilt, lat = p.lat, lon = p.lon, zoom = p.zoom,
                    archiveAt = 0, followPhone = false))
                open(Screen.Map)
            }
        }
    }
    fun pinned(p: Pin?) {
        if (p == null) { toast(context, "Six pins at most. Remove one first"); return }
        update(settings.withCard(PinCard(p.id)))
        toast(context, "Pinned to the dashboard")
        PinWorker.now(context, p.id)
    }
    val pinsStored by PinStore.changes.collectAsState()
    val board by androidx.compose.runtime.produceState(PinBoard(), pinsStored, screen == Screen.Dashboard) {
        if (screen == Screen.Dashboard) value = withContext(Dispatchers.IO) { PinBoard.load(context) }
    }
    val pinTasks by PinQueue.tasks.collectAsState()
    val pinsComing by PinStore.coming.collectAsState()
    // What a restart left in the queue.
    LaunchedEffect(Unit) { withContext(Dispatchers.IO) { PinWorker.resume(context) } }
    // Opening the dashboard, and each five minutes on it, asks for what has gone old.
    LaunchedEffect(screen == Screen.Dashboard, clock.epochSecond / 300) {
        if (screen == Screen.Dashboard) withContext(Dispatchers.IO) { PinWorker.stale(context, radar = true) }
    }
    LaunchedEffect(mapLaunch) {
        if (mapLaunch.first == 0) return@LaunchedEffect
        layersOpen = false
        quickLayer = false
        analysisView = view
        when (mapLaunch.second) {
            "layers" -> {
                open(Screen.Map)
                quickLayer = true
                layersOpen = true
            }
            "rules" -> context.startActivity(android.content.Intent(context, RuleEditor::class.java))
            "tiles" -> open(Screen.Tiles)
            MapActivity.SCREEN_RADAR -> open(Screen.Map)
            MapActivity.SCREEN_GAUGES -> open(Screen.Rivers)
            MapActivity.SCREEN_RAIN -> open(Screen.Rain)
            MapActivity.SCREEN_PRECIP -> today(precip=true)
            "dashboard" -> open(Screen.Dashboard)
            else -> {
                val id = mapLaunch.second.removePrefix("pin/").toIntOrNull()
                val p = PinStore.find(context, id)
                if (p != null) openPin(p) else { toast(context, "That pin was removed"); open(Screen.Dashboard) }
            }
        }
    }
    LaunchedEffect(screen) { if (screen != Screen.Map) layersOpen = false }
    val pinchEnabled = listOf(settings.pinchDouble, settings.pinchTriple).any {
        it != PinchAction.Off && (screen != Screen.Map || layersOpen || it != PinchAction.Back)
    }
    if (pinchEnabled && screen != Screen.Pinch) PinchNavigation(screen.name + layersOpen, settings, screen == Screen.Map && !layersOpen) { action ->
        if(action==PinchAction.Today) today() else {
            open(Screen.Map)
            quickLayer = action == PinchAction.Layers && !layersOpen
            layersOpen = quickLayer
        }
    }
    // Centre the map on a point (a storm, an alert, me) and go back to it, zoomed in at least to 8.
    /** The watch's own chart of what the phone's shows, where the watch can read it. */
    fun watchCharts(product: String?, lat: Double, lon: Double, place: String) {
        val model = PointModel.entries.firstOrNull { it.name.equals(group.model, true) } ?: PointModel.Hrrr
        val field = PointField.entries.firstOrNull { it.phone == product && it in model.fields }
        models(ModelView(lat, lon, place, model, field ?: PointField.Temp).takeIf { field != null || product == null })
    }
    val showOnMap: (Double, Double) -> Unit = { lat, lon ->
        view = View(lat, lon, maxOf(view.zoom, 8.0))
        open(Screen.Map)
    }
    val setHome: (Double, Double) -> Unit = { lat, lon ->
        update(settings.copy(locationMode = LocationMode.Manual, homeLat = lat, homeLon = lon))
    }
    val setArchive: (java.time.Instant?) -> Unit = { t -> update(settings.copy(archiveAt = t?.epochSecond ?: 0)) }
    // An offer older than ten minutes does not come back: RadarOffer.parse refuses it.
    var outgoing by rememberSaveable(stateSaver = androidx.compose.runtime.saveable.Saver<RadarOffer?, String>(
        { it?.json() }, { RadarOffer.parse(it) },
    )) { mutableStateOf<RadarOffer?>(null) }
    var prior by remember { mutableStateOf<WatchSettings?>(null) }
    // The long-press menu's choices for the point pressed.
    val mapAction: (MapAction, Double, Double) -> Unit = { action, lat, lon ->
        when (action) {
            MapAction.EditWheel -> open(Screen.Wheel)
            MapAction.Switch, MapAction.Previous -> {
                val product = if (action == MapAction.Previous) settings.previousProduct
                    else if (settings.product == Product.Reflectivity) Product.Velocity else Product.Reflectivity
                update(settings.copy(product = product))
            }
            MapAction.OpenOnPhone, MapAction.PhoneView -> {
                outgoing = RadarOffer(site.id, lat, lon, view.zoom, settings.product.short,
                    settings.shownTilt, settings.archiveAt, System.currentTimeMillis())
                open(Screen.PhoneView)
            }
            MapAction.Navigate, MapAction.RadarTools, MapAction.Analysis, MapAction.Quick, MapAction.Health -> Unit
            MapAction.Places -> {
                candidate = SavedPlace(site.id, lat, lon, view.zoom)
                open(Screen.Places)
            }
            MapAction.Centre -> view = View(lat, lon, view.zoom)
            MapAction.Weather -> { analysisView = View(lat, lon, view.zoom); open(Screen.Weather) }
            MapAction.Rivers -> { analysisView = View(lat, lon, view.zoom); open(Screen.Rivers) }
            MapAction.Observations -> {
                stationPoint = doubleArrayOf(Math.round(lat * 1000) / 1000.0, Math.round(lon * 1000) / 1000.0)
                open(Screen.Observations)
            }
            MapAction.Today -> today(DailyPoint.of(lat,lon))
            MapAction.Forecast -> {
                forecastPin = doubleArrayOf(lat, lon)
                open(Screen.Forecast)
            }
            MapAction.Models -> models(if (ModelShelf.last(context) == null) ModelView(lat, lon) else null)
            MapAction.Home -> setHome(lat, lon)
            MapAction.NearestRadar -> Sites.nearest(sites, lat, lon, 1).firstOrNull()?.let { s ->
                update(settings.copy(site = s.id, lat = lat, lon = lon))
                toast(context, "Radar ${s.id}")
            }
            MapAction.Earlier -> settings.archive?.let { setArchive(ArchiveTime.clamp(it.minusSeconds(3600), Instant.now())) }
            MapAction.Later -> settings.archive?.let { setArchive(ArchiveTime.clamp(it.plusSeconds(3600), Instant.now())) }
            MapAction.Archive -> open(Screen.Archive)
            MapAction.Live -> setArchive(null)
            MapAction.Dashboard -> open(Screen.Dashboard)
            MapAction.Settings -> open(Screen.Settings)
            MapAction.Sites -> open(Screen.Sites)
            MapAction.Products -> open(Screen.Products)
            MapAction.Storms -> open(Screen.Storms)
            MapAction.Cells -> open(Screen.PhoneCells)
            MapAction.Alerts -> open(Screen.Alerts)
            MapAction.Layers -> {
                open(Screen.Map)
                quickLayer = false
                layersOpen = true
            }
            MapAction.Reading, MapAction.Close, MapAction.PanX, MapAction.PanY,
            MapAction.Zoom, MapAction.Frames, MapAction.Tilt, MapAction.Loop -> Unit
        }
    }
    val home: (Home) -> Unit = { place ->
        open(when (place) {
            Home.Now -> Screen.Dashboard
            Home.Radar -> Screen.Map
            Home.Alerts -> Screen.Alerts
            Home.Tools -> Screen.Tools
        })
    }
    // From the dashboard and the tools a forecast or station is for here, not for the map's centre.
    val goHere: (MapAction) -> Unit = { action ->
        if (action == MapAction.Today) today() else if (action == MapAction.Forecast) {
            forecastPin = null
            group = ForecastGroup.Overview
            open(Screen.Forecast)
        } else mapAction(action, here?.get(0) ?: view.lat, here?.get(1) ?: view.lon)
    }
    // What the watch already holds for the Today place: the dashboard shows it and asks for nothing.
    val todayStored by TodayStore.changes.collectAsState()
    val dashboardToday by androidx.compose.runtime.produceState<TodayData?>(null, todayStored, screen == Screen.Dashboard) {
        if (screen == Screen.Dashboard) value = withContext(Dispatchers.IO) { TodayStore.selected(context)?.let { TodayStore.read(context, it) } }
    }
    // The Today tile drawn again for the editor on each choice, from the cached forecast.
    val tilePreview by androidx.compose.runtime.produceState<android.graphics.Bitmap?>(
        null, todayStored, screen == Screen.Tiles, settings.tileMetric, settings.tileHours, settings.accent,
    ) {
        if (screen == Screen.Tiles) value = withContext(Dispatchers.Default) {
            TodayTile.render(TodayStore.selected(context)?.let { TodayStore.read(context, it) }, settings, Instant.now().epochSecond)
        }
    }
    val saved = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
    // The radar is never faded or scaled: what it draws is a scan, not a transition.
    Arrive(screen, moves = screen != Screen.Map) { saved.SaveableStateProvider(screen.name) {
        when (screen) {
            Screen.Places -> androidx.wear.compose.material.SwipeToDismissBox(onDismissed = dismiss) { behind ->
                if (!behind) WatchList(savedRows(places, candidate, sites,
                    save = { savePlaces(listOf(candidate) + places) },
                    open = { selectedPlace = it; open(Screen.Place) },
                ))
            }
            Screen.Place -> {
                val p = selectedPlace
                PlaceActions(p, dismiss,
                    show = {
                        view = View(p.lat, p.lon, p.zoom)
                        update(settings.copy(site = p.radar, lat = p.lat, lon = p.lon, zoom = p.zoom, followPhone = false))
                        open(Screen.Map)
                    },
                    forecast = { mapAction(MapAction.Forecast, p.lat, p.lon) },
                    stations = { mapAction(MapAction.Observations, p.lat, p.lon) },
                    remove = {
                        val subscription = TodayStore.config(context)
                        if (subscription != null && subscription.minutes > 0 && subscription.point == DailyPoint.of(p.lat, p.lon))
                            toast(context, "Stop Today updates before removing this place")
                        else { savePlaces(places - p); dismiss() }
                    },
                    today = { today(DailyPoint.of(p.lat, p.lon)) },
                )
            }
            Screen.Models -> androidx.compose.runtime.key(modelVisit) {
                val at = here ?: doubleArrayOf(view.lat, view.lon)
                ModelWorkspace(
                    start = ModelView.parse(modelStart?.let { runCatching { org.json.JSONObject(it) }.getOrNull() }),
                    fallback = ModelView(at[0], at[1], if (here != null) "My location" else ""),
                    places = listOfNotNull(here?.let { "My location" to it }, "Map centre" to doubleArrayOf(view.lat, view.lon)) +
                        places.map { it.radar + " " + it.point to doubleArrayOf(it.lat, it.lon) },
                    settings = settings, radar = { open(Screen.Map) }, dismiss = dismiss, held = modelHeld,
                    pin = { v -> pinned(PinStore.add(context) { ModelPin(it, v.copy(name = ""), before = v.pin == null) }) },
                )
            }
            Screen.Rain -> WeatherStudio(analysisView, site.id, settings.basemap, dismiss, rainFirst = true)
            Screen.Weather -> WeatherStudio(analysisView, site.id, settings.basemap, dismiss)
            Screen.Rivers -> RiverScreen(analysisView, settings.basemap, clock, showOnMap, dismiss, site.id) { gauges = it }
            Screen.Observations -> Observations(stationPoint[0], stationPoint[1], clock, settings.speedUnit, dismiss, showOnMap, { stations = it }) { lat, lon ->
                mapAction(MapAction.Forecast, lat, lon)
            }
            Screen.Dashboard -> Dashboard(
                site, alerts, background, clock,
                settings = settings,
                update = update,
                today = dashboardToday,
                storms = storms?.takeIf { it.time?.let { t -> clock.epochSecond - t.epochSecond in 0..900 } == true },
                here = here,
                phone = phoneLinkText(relayed, clock),
                precip = { today(precip = true) },
                board = PinBoard(board.pins, board.models, board.scans, board.face, board.every, pinsComing, pinTasks, board.power,
                    open = { p -> scope.launch { openPin(p) } },
                    refresh = { toast(context, if (PinWorker.now(context)) "Reading the pins" else "Read a moment ago") },
                    read = { p -> if (!PinWorker.now(context, p.id)) toast(context, "Read a moment ago") },
                    cancel = { PinWorker.cancel(context, it) },
                    change = { PinStore.change(context, it) },
                    remove = { p ->
                        PinStore.save(context, PinStore.all(context) - p)
                        update(settings.copy(cards = settings.cards - PinCard(p.id)))
                    },
                    toFace = { PinStore.face(context, it.id) },
                    setEvery = { PinStore.every(context, it) },
                    addModel = { models(null) },
                    addRadar = { open(Screen.Products) },
                ),
                go = goHere,
                home = home,
                onBackground = {
                    chartProduct = it
                    compare = false
                    chartFromBackground = true
                    open(Screen.ForecastChart)
                },
                dismiss = dismiss,
            )
            Screen.Tools -> ToolsScreen(toolRows(phoneCells, clock, goHere) {
                forecastPin = null
                group = ForecastGroup.Environment
                open(Screen.Forecast)
            }, alerts, clock, home, dismiss)
            Screen.Wheel -> WeatherMenu("wheel", wheelRows(settings, update), dismiss, back = true)
            Screen.PhoneView -> if (outgoing == null) LaunchedEffect(Unit) { dismiss() } else PhoneViewScreen(requireNotNull(outgoing), prior != null, restore = {
                prior?.let { old ->
                    view = View(old.lat, old.lon, old.zoom)
                    update(settings.copy(site = old.site, lat = old.lat, lon = old.lon, zoom = old.zoom,
                        product = old.product, tilt = old.tilt, archiveAt = old.archiveAt, followPhone = old.followPhone))
                    prior = null
                    open(Screen.Map)
                }
            }, apply = { r ->
                if (sites.none { it.id == r.site }) toast(context, "Radar unavailable on watch")
                else {
                    prior = settings.copy(lat = view.lat, lon = view.lon, zoom = view.zoom)
                    view = View(r.lat, r.lon, r.zoom ?: view.zoom)
                    update(settings.copy(site = r.site, lat = r.lat, lon = r.lon, zoom = view.zoom,
                        followPhone = false, archiveAt = r.archive,
                        product = r.watchProduct() ?: settings.product,
                        tilt = if (r.watchProduct() != null) 0 else settings.tilt))
                    open(Screen.Map)
                }
            }, back = dismiss)
            Screen.Map -> MapScreen(
                mapClock = clock,
                layersOpen = layersOpen,
                quickLayer = quickLayer,
                closeLayers = { layersOpen = false },
                camera = { view = it },
                reports = if (settings.surfaceReports && settings.archive == null) remember(gauges, stations, clock) {
                    mapReports(gauges, stations, clock)
                } else emptyList(),
                settings = settings,
                site = site,
                here = here,
                radar = radar,
                view = view,
                alerts = alerts,
                onAlerts = { open(Screen.Alerts) },
                onSetHome = setHome,
                onPan = { dx, dy -> view = MapMath.pan(view, dx, dy) },
                onZoom = { dz -> view = watchZoom(view, dz) },
                onViewSettled = { update(settings.copy(lat = it.lat, lon = it.lon, zoom = it.zoom, site = settings.site)) },
                onSettings = { open(Screen.Settings) },
                onToggleLoop = { update(settings.copy(loop = !settings.loop)) },
                storms = storms?.takeIf { track ->
                    settings.archive != null || track.time?.let { clock.epochSecond - it.epochSecond in 0..900 } == true
                },
                relay = relay,
                onMapAction = mapAction,
                onTilt = { update(settings.copy(tilt = it)) },
            )
            Screen.Archive -> ArchiveScreen(
                current = settings.archive,
                onLoad = {
                    setArchive(it)
                    open(Screen.Map)
                },
                onLive = {
                    setArchive(null)
                    open(Screen.Map)
                },
                onDismiss = dismiss,
            )
            Screen.Today -> androidx.compose.runtime.key(dailyVisit) { TodayScreen(dailyPoint,
                dailySetup, dailyPrecip, places, settings, update, site.id, clock, forecasts.values.toList()+listOfNotNull(background),
                radar = { p ->
                    val nearest=Sites.nearest(sites,p.lat,p.lon,1).firstOrNull()
                    val z=maxOf(view.zoom,8.0)
                    update(settings.copy(site=nearest?.id?:site.id,lat=p.lat,lon=p.lon,zoom=z,archiveAt=0,followPhone=false))
                    showOnMap(p.lat,p.lon)
                }, forecast = { p -> mapAction(MapAction.Forecast,p.lat,p.lon) }, dismiss=dismiss, home=home) }
            Screen.Tiles -> WeatherMenu("tiles", tileRows(settings, update, tileActions, { id ->
                context.startActivity(android.content.Intent(context, TilePanelActivity::class.java)
                    .putExtra(MapActivity.EXTRA_SCREEN, "plot/$id"))
            }, refreshNow, tilePreview), dismiss, back = true)
            Screen.Pinch -> PinchLab(settings, update, dismiss)
            Screen.Crown -> CrownLab(settings, update, dismiss)
            Screen.Settings -> SettingsScreen(
                alerts = alerts,
                home = home,
                onPinch = { open(Screen.Pinch) },
                onCrown = { open(Screen.Crown) },
                onDaily = { today(setup=true) },
                settings = settings,
                site = site,
                onChange = update,
                onSites = { open(Screen.Sites) },
                onProducts = { open(Screen.Products) },
                onArchive = { open(Screen.Archive) },
                tile = tileActions,
                updates = rememberUpdateUi(LocalContext.current),
                onLocation = LocationActions(
                    setMode = { mode ->
                        if (mode == LocationMode.Auto) askLocation()
                        // Manual with no point yet starts from the map's centre, so it is never empty.
                        if (mode == LocationMode.Manual && (settings.homeLat.isNaN() || settings.homeLon.isNaN())) {
                            update(settings.copy(locationMode = mode, homeLat = view.lat, homeLon = view.lon))
                        } else {
                            update(settings.copy(locationMode = mode))
                        }
                    },
                    setToMapCentre = { setHome(view.lat, view.lon) },
                    locateNow = {
                        askLocation()
                        update(settings.copy(locationMode = LocationMode.Auto))
                        scope.launch { locating++ }
                    },
                ),
                onAlerts = { open(Screen.Alerts) },
                alertCount = alerts.all.size.takeIf { alerts.notice == null || it > 0 },
                onStorms = { open(Screen.Storms) },
                stormCount = storms?.let { it.cells.size + it.rotations.size + relayMarks.size },
                relayed = relayed,
                phone = PhoneActions(
                    now = clock,
                    refresh = {
                        Relay.pull(context) { r ->
                            clock = Instant.now()
                            toast(context, if (r == null) "Nothing from the phone yet" else "Phone: ${phoneLinkText(r, Instant.now())}")
                        }
                    },
                    showPhoneView = {
                        relayed?.phoneCentre?.let { c -> showOnMap(c[0], c[1]) } ?: toast(context, "The phone has not sent its map yet")
                    },
                    openHere = { mapAction(MapAction.PhoneView, view.lat, view.lon) },
                    forecast = { open(Screen.Forecast) },
                    cells = { open(Screen.PhoneCells) },
                    cellsText = phoneCells?.let { "${it.cells.size} cells · ${it.site} · graphs" },
                ),
                onCentre = { here?.let { showOnMap(it[0], it[1]) } ?: showOnMap(site.lat, site.lon) },
                onCentreSite = { showOnMap(site.lat, site.lon) },
                here = here,
                onRefreshNow = refreshNow,
                onDismiss = dismiss,
            )
            Screen.Sites -> SitesScreen(
                sites = sites,
                around = here ?: doubleArrayOf(view.lat, view.lon),
                current = settings.site,
                phoneSite = phoneSite,
                onPick = { id ->
                    // A new site recentres the map on it; "nearest" keeps following the watch.
                    update(settings.copy(site = id, lat = Double.NaN, lon = Double.NaN))
                    open(Screen.Map)
                },
                onDismiss = dismiss,
            )
            Screen.Alerts -> AlertsScreen(
                alerts = alerts,
                onOpen = ::openAlert,
                onDismiss = dismiss,
                home = home,
            )
            Screen.Alert -> {
                val a = opened
                if (a != null) {
                    AlertScreen(
                        a,
                        onShow = NwsAlerts.centre(a)?.let { c -> { showOnMap(c[0], c[1]) } },
                        onDismiss = dismiss,
                    )
                } else when (val r = restoreAlert(openedId, feed, alertsAnswered, clock)) {
                    is Restored.Found -> LaunchedEffect(r.item.id) { opened = r.item }
                    Restored.Waiting -> Reopening("Checking the alert…")
                    Restored.Gone -> LaunchedEffect(Unit) {
                        if (openedId != null) toast(context, "That alert is no longer listed")
                        openedId = null
                        open(Screen.Alerts)
                    }
                }
            }
            Screen.Products -> ProductsScreen(
                current = settings.product,
                onPick = {
                    update(settings.copy(product = it))
                    open(Screen.Map)
                },
                onDismiss = dismiss,
                pin = "${site.id} ${settings.product.short}" + (if (settings.tilt > 0) " · ${tiltLabel(settings.tilt)}" else "") to {
                    pinned(PinStore.add(context) {
                        RadarPin(it, site.id, settings.product, settings.tilt.coerceIn(0, settings.product.tilts - 1), view.lat, view.lon, view.zoom)
                    })
                    open(Screen.Dashboard)
                },
            )
            Screen.Track -> if (selectedTrack == null) {
                val key = TrackKey.decode(trackKey)
                when (val r = restoreTrack(key, site, storms, stormFailed || !settings.storms, settings.archive != null, clock)) {
                    is Restored.Found -> LaunchedEffect(trackKey) { selectedTrack = r.item }
                    Restored.Waiting -> Reopening("Checking the storm…")
                    Restored.Gone -> LaunchedEffect(Unit) {
                        if (key != null) toast(context, "Storm ${key.cell} is no longer current")
                        trackKey = null
                        open(Screen.Storms)
                    }
                }
            } else selectedTrack?.let {
                TrackScreen(it, clock, here, settings.speedUnit, alerts, { lat, lon ->
                    if (site.id != it.site.id) toast(context, "Radar changed · now ${site.id}")
                    showOnMap(lat, lon)
                },
                    ::openAlert, dismiss)
            }
            Screen.Storms -> StormsScreen(
                enableTracks = if (settings.storms) null else ({ update(settings.copy(storms = true)) }),
                failed = stormFailed,
                inspect = { cell, scan ->
                    selectedTrack = TrackSnapshot(site, scan, cell, settings.archive != null).also { trackKey = TrackKey.of(it).encode() }
                    open(Screen.Track)
                },
                now = clock,
                archive = settings.archive != null,
                alerts = alerts,
                onAlert = ::openAlert,
                storms = storms,
                relayed = relayed?.takeIf { settings.archive == null && settings.relay && it.fresh(clock) },
                site = site,
                here = here,
                unit = settings.speedUnit,
                onShow = showOnMap,
                onDismiss = dismiss,
                phoneCells = phoneCells?.takeIf { settings.archive == null && it.fresh(clock) && it.cells.isNotEmpty() }?.cells?.size,
                onPhoneCells = { open(Screen.PhoneCells) },
            )
            Screen.PhoneCells -> PhoneCellsScreen(
                cells = phoneCells,
                site = site,
                here = here,
                onOpen = {
                    cellSite = phoneCells?.site.orEmpty()
                    cellId = it.id
                    cellPicked = true
                    open(Screen.PhoneCell)
                },
                onDismiss = dismiss,
            )
            Screen.PhoneCell, Screen.CellTrend -> {
                // The cell as the phone last sent it: a newer table updates the console in place.
                val cell = phoneCells?.takeIf { it.site == cellSite }?.cells?.firstOrNull { it.id == cellId }
                if (!cellPicked && !phoneRead) Reopening("Checking the storm…")
                else if (cell == null || !cellPicked && phoneCells?.fresh(clock) != true) {
                    LaunchedEffect(Unit) { open(Screen.PhoneCells) }
                } else if (screen == Screen.PhoneCell) {
                    PhoneCellScreen(
                        cell = cell,
                        scan = phoneCells?.time,
                        now = clock,
                        site = site,
                        here = here,
                        unit = settings.speedUnit,
                        onTrend = {
                            trend = it
                            open(Screen.CellTrend)
                        },
                        onShow = showOnMap,
                        onDismiss = dismiss,
                    )
                } else {
                    ChartScreen(
                        title = "Cell ${cell.id} · ${trend.label}",
                        subtitle = phoneCells?.let { "${it.site} · crown to read each scan" },
                        series = listOf(trendSeries(cell, trend)),
                        unit = trend.unit,
                        decimals = if (trend == TrendKind.Top || trend == TrendKind.DbzHeight) 1 else 0,
                        startAt = null,
                        now = null,
                        onDismiss = dismiss,
                    )
                }
            }
            Screen.Forecast -> ForecastScreen(
                ask = overview,
                forecast = forecasts[overview.id],
                whereLabel = when {
                    forecastPin != null -> "Selected point"
                    !forecastAtMap && here != null -> "My location"
                    else -> "Map centre"
                },
                link = link,
                onGroup = { group = it },
                onProduct = {
                    chartProduct = it
                    compare = false
                    chartFromBackground = false
                    open(Screen.ForecastChart)
                },
                backgroundForecast = background,
                onBackground = {
                    chartProduct = it
                    compare = false
                    chartFromBackground = true
                    open(Screen.ForecastChart)
                },
                onHours = { forecastHours = FORECAST_HOURS[(FORECAST_HOURS.indexOf(forecastHours) + 1) % FORECAST_HOURS.size] },
                onWhere = {
                    if (forecastPin != null) forecastPin = null else forecastAtMap = !forecastAtMap
                },
                onAgain = { askAgain++ },
                onWatch = { watchCharts(null, forecastPoint[0], forecastPoint[1],
                    if (forecastPin == null && !forecastAtMap && here != null) "My location" else "") },
                onDismiss = dismiss,
            )
            Screen.Comparison -> CompareScreen(chartProduct, dismiss) {
                comparison = it
                compare = true
                dismiss()
            }
            Screen.ForecastChart -> {
                val ask = wanted ?: overview
                val source = if (chartFromBackground && !compare) background else forecasts[ask.id]?.takeIf(ask::matches)
                val lines = source?.chartLines(chartProduct).orEmpty()
                val first = lines.firstOrNull()
                val available = lines.filter { line -> line.values.any { it != null } }
                val expected = if (compare && !ask.phoneModels) ask.models.size else lines.size
                ChartScreen(
                    title = first?.label ?: chartProduct,
                    subtitle = when {
                        first == null -> link ?: if (compare) "Asking the phone's models…" else "Waiting for the phone…"
                        available.isEmpty() -> first.why ?: if (first.loading) "Loading…" else "Field unavailable"
                        source?.fresh(clock) != true -> "Cached · " + ForecastTile.runLabel(first.run)
                        lines.size == 1 -> forecastLineText(first)
                        else -> "${available.size}/$expected models · ${formatPoint(ask.lat, ask.lon)}"
                    },
                    series = available.map { line ->
                        if (!compare || line.run == null) forecastSeries(line) else {
                            val run = WatchTime.time(line.run)
                            forecastSeries(line.copy(modelLabel = "${line.modelLabel} $run"))
                        }
                    },
                    unit = first?.unit ?: "",
                    decimals = first?.decimals ?: 0,
                    startAt = Instant.now().epochSecond,
                    now = Instant.now().epochSecond,
                    onDismiss = dismiss,
                    comparison = if (compare && lines.size == expected) lines else emptyList(),
                    extra = { close -> buildList { pick("Compare runs", "Read by this watch") {
                        close(); watchCharts(chartProduct, source?.lat ?: ask.lat, source?.lon ?: ask.lon, "")
                    } } },
                    action = if (chartProduct == HOURLY_PRECIP) null else (if (compare && chartFromBackground) "HRRR" else if (compare) group.model.uppercase() else "Compare…") to {
                        if (compare) compare = false else open(Screen.Comparison)
                    },
                )
            }
        }
    } }
    }
}

private val viewSaver = androidx.compose.runtime.saveable.listSaver<View, Double>(
    { listOf(it.lat, it.lon, it.zoom) }, { View(it[0], it[1], it[2]) },
)

private val dailySaver = androidx.compose.runtime.saveable.listSaver<DailyPoint, Int>(
    { listOf(it.y, it.x) }, { DailyPoint(it[0], it[1]) },
)

/** Shown while a rebuilt screen finds out whether what it had open is still current. */
@Composable
private fun Reopening(text: String) = Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
    Text(text, textAlign = TextAlign.Center)
}

/** A short note at the bottom of the screen, for an action's outcome. */
fun toast(context: android.content.Context, text: String) =
    android.widget.Toast.makeText(context, text, android.widget.Toast.LENGTH_SHORT).show()

/** Storm cells and their tracks: magenta, apart from every radar and warning colour. */
private val STORM = Color(0xFFFF4FD8)

/** Radar rasters are drawn at half the screen's resolution: a quarter of the work, still sharp. */
private const val RASTER_SCALE = 2

@Composable
private fun MapScreen(
    reports: List<MapReport>,
    mapClock: Instant,
    layersOpen: Boolean,
    quickLayer: Boolean = false,
    closeLayers: () -> Unit,
    camera: (View) -> Unit,
    settings: WatchSettings,
    site: Site,
    here: DoubleArray?,
    radar: Radar,
    view: View,
    alerts: WatchAlerts,
    onAlerts: () -> Unit,
    onSetHome: (Double, Double) -> Unit,
    onPan: (Double, Double) -> Unit,
    onZoom: (Double) -> Unit,
    onViewSettled: (View) -> Unit,
    onSettings: () -> Unit,
    onToggleLoop: () -> Unit,
    storms: StormCells?,
    relay: Relayed? = null,
    onTilt: (Int) -> Unit,
    onMapAction: (MapAction, Double, Double) -> Unit = { _, _, _ -> },
) {
    val context = LocalContext.current
    var size by remember { mutableStateOf(IntSize.Zero) }
    val density = androidx.compose.ui.platform.LocalDensity.current.density
    val pins = remember(reports, view, size, density) { projectReports(reports, view, size, density) }
    /** The long-press menu, while open. */
    var menu by remember { mutableStateOf<MapMenuState?>(null) }
    val menuSteps = remember { CrownSteps(LIST_TICK_PX) }
    val menuExit = remember { EdgeExit() }
    var loop by remember(site.id, settings.archiveAt, settings.product, settings.shownTilt, settings.frames) { mutableStateOf<Loop?>(null) }
    var lastLayer by remember(site.id) { mutableStateOf<WeatherKey?>(null) }
    if (layersOpen) {
        MapLayers(view, site.id, settings, here, loop.takeIf { settings.archive == null },
            lastLayer, { lastLayer = it }, camera, closeLayers, quickLayer)
        return
    }
    val sourceKey = listOf(site.id, settings.product, settings.shownTilt, settings.archiveAt, settings.frames)
    var dataVersion by remember(sourceKey) { mutableIntStateOf(0) }
    var cached by remember(sourceKey) { mutableStateOf(false) }
    var expected by remember(sourceKey) { mutableIntStateOf(0) }
    var frame by remember { mutableIntStateOf(0) }
    var reading by remember(sourceKey) { mutableStateOf<Pair<Offset, String>?>(null) }
    var status by remember { mutableStateOf("Loading ${site.id}…") }
    var legend by remember { mutableStateOf(IntArray(0)) }
    /** Scans in and wanted while a loop downloads, for the bezel arc; null when not loading. */
    var fetching by remember { mutableStateOf<Pair<Int, Int>?>(null) }
    // What the crown does: zoom while the loop plays; step frames once it is paused (pausing is
    // how one asks to look at a frame). A tap on the caption swaps them either way.
    var crownFrames by androidx.compose.runtime.saveable.rememberSaveable(settings.loop) { mutableStateOf(!settings.loop) }
    var mode by androidx.compose.runtime.saveable.rememberSaveable(settings.loop) { mutableStateOf(if (crownFrames) MapAction.Frames else MapAction.Zoom) }
    LaunchedEffect(settings.product) {
        if (mode == MapAction.Tilt && settings.product.tilts < 2) mode = MapAction.Zoom
    }
    var hint by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(hint) {
        if (hint != null) {
            delay(1500)
            hint = null
        }
    }
    val tick = rememberTick()
    val frameSteps = remember { CrownSteps(FRAME_STEP_PX) }
    val zoomTicks = remember { CrownSteps(ZOOM_TICK_PX) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }

    // Fetch, then keep the loop fresh while the map is open (a super-res scan lands every few
    // minutes; checking every two costs one listing request).
    // Behind the watch face it waits, and looks again as soon as it is back.
    val shown = screenLifecycle()
    // The radar outlives this screen (it belongs to the activity), so on coming back from the
    // settings the scans may already be held and load() reports "nothing changed": render what is
    // held then, not only on a change. With nothing yet (watch offline, link still waking) try
    // again soon rather than in two minutes.
    LaunchedEffect(site.id, settings.product, settings.shownTilt, settings.frames, settings.archiveAt) {
        status = "Loading ${site.id}…"
        fetching = null
        var first = true
        var wait = RETRY_MS
        val screen = this
        while (true) {
            // The newest scan is drawn the moment it lands (the rest fill in behind it); the
            // bezel arc shows how many of the loop's scans are in.
            val changed = withContext(Dispatchers.IO) {
                runCatching {
                    radar.load(site, settings.product, settings.frames, settings.shownTilt, settings.archive) { have, want ->
                        screen.launch {
                            fetching = if (have < want) have to want else null
                            if (first && dataVersion == 0) {
                                cached = radar.retained
                                dataVersion++
                            }
                        }
                    }
                }.getOrDefault(false)
            }
            fetching = null
            val held = withContext(Dispatchers.IO) { radar.newestScan() } != null
            if (changed || (first && held)) {
                dataVersion++
                first = false
            }
            cached = radar.retained
            expected = radar.expected
            radar.problem?.let { status = it }
            // An archive loop is complete once held: nothing new will come.
            if (held && settings.archive != null && !radar.short) return@LaunchedEffect
            // A loop with a scan missing is worth asking about soon, then less and less often.
            wait = if (!held) RETRY_MS else if (radar.short) wait else REFRESH_MS
            shown.shownDelay(wait)
            wait = if (held && wait < REFRESH_MS) wait * 2 else RETRY_MS
        }
    }
    // Re-rasterise once the view has been still for a moment; until then the last loop is drawn
    // moved and scaled to the new view, so panning and zooming stay smooth. A move that has left
    // that loop behind does not wait to end: the rest of the screen would stay blank until it did.
    val wanted by androidx.compose.runtime.rememberUpdatedState(view)
    LaunchedEffect(size, dataVersion, sourceKey) {
        if (size.width == 0 || dataVersion == 0) return@LaunchedEffect
        suspend fun draw(view: View) {
            val l = withContext(Dispatchers.Default) {
                runCatching { radar.renderMatching(site, settings.product, settings.shownTilt, settings.archive, view, size.width, size.height, RASTER_SCALE) }.getOrNull()
            }
            if (l != null) {
                loop = l
                legend = withContext(Dispatchers.Default) { runCatching { radar.legend() }.getOrDefault(IntArray(0)) }
                frame = frame.coerceAtMost(l.frames.size - 1)
                status = ""
            } else if (loop == null) status = radar.problem ?: "No readable scans · retrying"
        }
        var drawn: View? = null
        var settled: View? = null
        while (true) {
            val at = snapshotFlow { wanted }.first { it != drawn || it != settled }
            val moving = kotlinx.coroutines.withTimeoutOrNull(150) { snapshotFlow { wanted }.first { it != at } } != null
            if (moving && loop?.let { covers(it, wanted, size.width, size.height) } != false) continue
            val now = if (moving) wanted else at
            if (now != drawn) draw(now)
            drawn = now
            if (!moving) {
                onViewSettled(now)
                settled = now
            }
        }
    }
    LaunchedEffect(loop?.frames?.size, settings.loop, settings.frameMs) {
        val n = loop?.frames?.size ?: return@LaunchedEffect
        if (!settings.loop || n < 2) {
            frame = n - 1
            return@LaunchedEffect
        }
        while (true) {
            shown.shownDelay(if (frame == n - 1) settings.frameMs * 3L else settings.frameMs.toLong())
            frame = (frame + 1) % n
        }
    }
    LaunchedEffect(reading) {
        if (reading != null) {
            delay(4000)
            reading = null
        }
    }

    /** The gate at a point, with the scan it is from: the loop may be on any of them. */
    fun readGate(p: Offset, at: DoubleArray) {
        val l = loop
        if (l == null) { hint = "Scan unavailable"; return }
        val q = MapMath.toScreen(l.view, at[0], at[1], size.width, size.height)
        val raw = radar.reading(frame, (q[0] / RASTER_SCALE).toInt(), (q[1] / RASTER_SCALE).toInt())
        reading = p to formatReading(raw, l.product, settings.speedUnit) +
            "\n${l.site.id}${l.times.getOrNull(frame)?.let { " " + WatchTime.time(it) }.orEmpty()} · ${whereText(at, here, site)}"
    }
    // The crown: frames or zoom (see crownFrames), handed over by the activity (CrownBus).
    fun options() = wheelMenu(settings)
    fun pick(m: MapMenuState, action: MapAction) {
        menu = null
        menuSteps.reset()
        frameSteps.reset()
        menuExit.reset()
        when (action) {
            MapAction.Navigate, MapAction.RadarTools, MapAction.Analysis, MapAction.Quick -> {
                menu = MapMenuState(m.at, m.lat, m.lon, wheelMenu(settings, action))
                CrownBus.quiet()
            }
            MapAction.PanX, MapAction.PanY, MapAction.Zoom, MapAction.Tilt, MapAction.Frames -> {
                mode = action
                crownFrames = action == MapAction.Frames
                if (crownFrames && settings.loop) onToggleLoop()
            }
            MapAction.Health -> {
                val scan = loop?.times?.lastOrNull()
                val count = loop?.frames?.size ?: 0
                val health = radarHealth(scan, mapClock, settings.archive != null, cached, count, expected)
                reading = m.at to "${site.id} · ${settings.code} · $health\n" +
                    (scan?.let { WatchTime.date(it) } ?: status) + "\n$count scans · ${mapSpan(view, size.width)}"
            }
            MapAction.Loop -> onToggleLoop()
            MapAction.Reading -> {
                readGate(m.at, doubleArrayOf(m.lat, m.lon))
            }
            MapAction.Home -> {
                onSetHome(m.lat, m.lon)
                reading = m.at to "Your location set here\n${formatPoint(m.lat, m.lon)}"
            }
            else -> onMapAction(action, m.lat, m.lon)
        }
    }
    BackHandler(menu != null) { menu = null }
    fun selectMap() {
        val m = menu
        if (m == null) {
            reading = null
            menuSteps.reset()
            menuExit.reset()
            menu = MapMenuState(Offset(size.width / 2f, size.height / 2f), view.lat, view.lon, options())
        } else pick(m, m.chosen)
    }
    CrownInput(onSelect = ::selectMap, onPinch = { action ->
        val m = menu
        when (action) {
            PinchAction.Favorites -> if (m == null) selectMap() else menu = null
            PinchAction.PreviousProduct -> if (m == null) onMapAction(MapAction.Previous, view.lat, view.lon)
            PinchAction.Playback -> if (m == null) onToggleLoop()
            PinchAction.SendView -> if (m == null) onMapAction(MapAction.PhoneView, view.lat, view.lon)
            PinchAction.Timeline -> if (m == null) {
                if (settings.loop) onToggleLoop()
                crownFrames = true
                mode = MapAction.Frames
            }
            PinchAction.Back -> menu = null
            PinchAction.Select -> {
                if (m?.chosen in listOf(MapAction.Home, MapAction.OpenOnPhone, MapAction.NearestRadar)) {
                    toast(context, "Confirm with crown or touch")
                } else selectMap()
            }
            PinchAction.Next, PinchAction.Previous -> {
                val d = if (action == PinchAction.Next) 1 else -1
                if (m != null) menu = m.move(d)
                else when (mode) {
                    MapAction.Zoom -> onZoom(d * .5)
                    MapAction.PanX -> onPan(-d * 45.0, 0.0)
                    MapAction.PanY -> onPan(0.0, -d * 45.0)
                    MapAction.Frames -> frame = (frame + d).coerceIn(0, (loop?.frames?.size ?: 1).coerceAtLeast(1) - 1)
                    MapAction.Tilt -> onTilt((settings.shownTilt + d).coerceIn(0, settings.product.tilts - 1))
                    else -> Unit
                }
            }
            else -> Unit
        }
    }) { px ->
        // An open long-press menu takes the crown: along its options, and back past the first
        // closes it.
        menu?.let { m ->
            if (px < 0 && m.index == 0) {
                if (menuExit.push(px)) {
                    menu = null
                    CrownBus.quiet()
                }
                return@CrownInput
            }
            menuExit.reset()
            val d = menuSteps.feed(px)
            if (d != 0) {
                val next = m.move(d)
                if (next.index != m.index) tick()
                menu = next
            }
            return@CrownInput
        }
        val n = loop?.frames?.size ?: 0
        if (mode == MapAction.PanX || mode == MapAction.PanY) {
            if (mode == MapAction.PanX) onPan(-px * 0.45, 0.0) else onPan(0.0, -px * 0.45)
            if (zoomTicks.feed(px) != 0) tick()
        } else if (mode == MapAction.Tilt) {
            val delta = frameSteps.feed(px)
            if (delta != 0) {
                val tilt = (settings.shownTilt + delta).coerceIn(0, settings.product.tilts - 1)
                tick()
                if (tilt != settings.shownTilt) onTilt(tilt)
            }
        } else if (crownFrames) {
            if (n < 2) {
                hint = "One scan or loading"
                return@CrownInput
            }
            // Clockwise is later; the ends stop rather than wrap, so one can feel them.
            val d = frameSteps.feed(px)
            if (d != 0) {
                val to = (frame + d).coerceIn(0, n - 1)
                if (to != frame) tick()
                frame = to
            }
        } else {
            // Zoom as before (a level each 180 px), with a tick each half level.
            onZoom(-px / 180.0)
            if (zoomTicks.feed(px) != 0) tick()
        }
    }
    Box(
        Modifier
            .fillMaxSize()
            .background(Color.Black)
            .onSizeChanged { size = it }
            .focusRequester(focus)
            .focusable()
            // Everything a press, a double tap or the crown does here, for a screen reader.
            .semantics {
                contentDescription = "Radar map, ${site.id} ${settings.product.label}"
                onLongClick("Open the map's menu") { if (menu == null) selectMap(); true }
                customActions = listOf(
                    CustomAccessibilityAction("Read the centre") {
                        pick(MapMenuState(Offset(size.width / 2f, size.height / 2f), view.lat, view.lon, options()), MapAction.Reading); true
                    },
                    CustomAccessibilityAction("Zoom in") { onZoom(1.0); true },
                    CustomAccessibilityAction("Zoom out") { onZoom(-1.0); true },
                )
            }
            .pointerInput(site.id) {
                detectDragGestures { change, drag ->
                    change.consume()
                    menu = null
                    onPan(drag.x.toDouble(), drag.y.toDouble())
                }
            }
            .pointerInput(loop, frame, view, settings.product, settings.speedUnit, here, storms, relay, pins, mode) {
                detectTapGestures(
                    onDoubleTap = { onZoom(1.0) },
                    onLongPress = { p ->
                        val ll = MapMath.fromScreen(view, p.x.toDouble(), p.y.toDouble(), size.width, size.height)
                        reading = null
                        menuSteps.reset()
                        menu = MapMenuState(p, ll[0], ll[1], options())
                        tick()
                    },
                    onTap = { p ->
                        val ll = MapMath.fromScreen(view, p.x.toDouble(), p.y.toDouble(), size.width, size.height)
                        // A detection from the phone under the finger answers first, then a storm
                        // cell (within 14 dp), then the gate.
                        val mark = relay?.marks?.minByOrNull {
                            val q = MapMath.toScreen(view, it.lat, it.lon, size.width, size.height)
                            Math.hypot(q[0] - p.x, q[1] - p.y)
                        }?.takeIf {
                            val q = MapMath.toScreen(view, it.lat, it.lon, size.width, size.height)
                            Math.hypot(q[0] - p.x, q[1] - p.y) <= 16.dp.toPx()
                        }
                        if (relay != null && mark != null) {
                            reading = p to relayText(relay, mark, whereText(doubleArrayOf(mark.lat, mark.lon), here, site), mapClock)
                            return@detectTapGestures
                        }
                        val sc = storms
                        val hit = sc?.cells?.minByOrNull {
                            val q = MapMath.toScreen(view, it.lat, it.lon, size.width, size.height)
                            Math.hypot(q[0] - p.x, q[1] - p.y)
                        }?.takeIf {
                            val q = MapMath.toScreen(view, it.lat, it.lon, size.width, size.height)
                            Math.hypot(q[0] - p.x, q[1] - p.y) <= 14.dp.toPx()
                        }
                        val spin = sc?.rotations?.firstOrNull {
                            val q = MapMath.toScreen(view, it.lat, it.lon, size.width, size.height)
                            Math.hypot(q[0] - p.x, q[1] - p.y) <= 14.dp.toPx()
                        }
                        if (spin != null) {
                            reading = p to "${spin.label}\n${whereText(doubleArrayOf(spin.lat, spin.lon), here, site)}"
                            return@detectTapGestures
                        }
                        if (sc != null && hit != null) {
                            reading = p to stormText(hit, sc, here, settings.speedUnit)
                            return@detectTapGestures
                        }
                        if (mode == MapAction.Zoom) pins.minByOrNull { (p - it.at).getDistance() }?.takeIf { (p - it.at).getDistance() < 17.dp.toPx() }?.let {
                            reading = p to it.report.detail
                            return@detectTapGestures
                        }
                        readGate(p, ll)
                    },
                )
            },
    ) {
        MapFace(
            settings, site, here, view, loop, frame, null, 0,
            reading, if (loop != null && settings.archive == null) {
                val newest = loop?.times?.lastOrNull()
                val state = radarHealth(newest, mapClock, false, cached, loop?.frames?.size ?: 0, expected)
                if (state == "Live") status else lateCaption(site, settings.product, state, loop?.times?.getOrNull(frame), mapClock,
                    settings.shownTilt, loop?.elevations?.getOrNull(frame))
            } else status, onSettings, onToggleLoop,
            legend = legend,
            now = mapClock,
            crownFrames = crownFrames,
            hint = hint,
            onCaption = {
                crownFrames = !crownFrames
                mode = if (crownFrames) MapAction.Frames else MapAction.Zoom
                if (crownFrames && settings.loop) onToggleLoop()
                hint = if (crownFrames) "Crown: frames" else "Crown: zoom"
            },
            alerts = alerts, onAlerts = onAlerts,
            storms = storms,
            relay = relay?.marks.orEmpty(),
            fetching = fetching,
        )
        if (menu == null && reading == null) {
            if (mode == MapAction.Zoom) ReportLayer(pins)
            val gate = loop?.takeIf { it.view == view && it.site == site && it.product == settings.product }
                ?.centreGates?.getOrNull(frame)?.let { formatReading(it, settings.product, settings.speedUnit) }
            CrownOverlay(mode, view, size.width, gate)
        }
        menu?.let { m ->
            MapMenu(m, onPick = { pick(m, it) }, onClose = { menu = null }, onMove = { n -> menu = m.move(n) })
        }
    }
}

@Composable
internal fun androidx.compose.foundation.layout.BoxScope.CrownOverlay(mode: MapAction, view: View, width: Int, gate: String?) {
    if (mode in listOf(MapAction.PanX, MapAction.PanY)) {
        Canvas(Modifier.fillMaxSize()) {
            for (color in listOf(Color.Black, Color.White)) {
                val strokeWidth = if (color == Color.Black) 5f else 2f
                drawLine(color, center - Offset(16f, 0f), center + Offset(16f, 0f), strokeWidth)
                drawLine(color, center - Offset(0f, 16f), center + Offset(0f, 16f), strokeWidth)
            }
        }
    }

    val badge = when (mode) {
        MapAction.PanX -> "Pan E/W"
        MapAction.PanY -> "Pan N/S"
        MapAction.Frames -> "Scans"
        else -> mode.label
    }
    val pan = mode == MapAction.PanX || mode == MapAction.PanY
    // What the crown is doing, in the selection colour, then what that has led to.
    Plate(Modifier.align(Alignment.TopCenter).padding(top = 27.dp)) {
        Row {
            Text(badge, fontSize = 11.sp, color = Ink.select, fontWeight = FontWeight.Medium)
            Text(" · ${mapSpan(view, width)}", fontSize = 11.sp, color = Ink.text)
        }
        if (pan) {
            Caption("%.4f, %.4f".format(java.util.Locale.US, view.lat, view.lon))
            if (gate != null) Caption(gate, true)
        } else if (mode == MapAction.Zoom) Text("Z${decimal(view.zoom)} · " + if (CrownTune.now.gesture) "↻ ↺ ↻ menu" else "hold for menu", fontSize = 10.sp, color = Ink.quiet)
    }
}

/**
 * Everything the map draws, with no effects of its own: the basemap, the radar frame (moved and
 * scaled from the view it was rendered for), the site and position markers, the gate reading, the
 * caption and the two buttons. Split out so it can be rendered off-device (`MapFaceScreenshotTest`).
 */
@Composable
fun MapFace(
    settings: WatchSettings,
    site: Site,
    here: DoubleArray?,
    view: View,
    loop: Loop?,
    frame: Int,
    tile: ((Basemap, Int, Int, Int) -> Bitmap?)?,
    tilesVersion: Int,
    reading: Pair<Offset, String>?,
    status: String,
    onSettings: () -> Unit,
    onToggleLoop: () -> Unit,
    // Fixed only by the screenshot test, so its image does not depend on the wall clock.
    now: Instant? = null,
    clockText: String? = null,
    alerts: WatchAlerts = WatchAlerts(),
    onAlerts: () -> Unit = {},
    /** A tile already held, without fetching it: the coarser stand-in while a new zoom loads. */
    cachedTile: (Basemap, Int, Int, Int) -> Bitmap? = { _, _, _, _ -> null },
    /** The radar's tracked storm cells, drawn when [WatchSettings.storms] is on. */
    storms: StormCells? = null,
    /** Whether the crown steps frames (else it zooms): shown as a mark in the caption. */
    crownFrames: Boolean = false,
    /** A short-lived note over the map ("Crown: zoom"). */
    hint: String? = null,
    /** A tap on the caption: swaps what the crown does. */
    onCaption: () -> Unit = {},
    /** Detections relayed by HookEcho on the phone, drawn over everything but the markers. */
    relay: List<RelayMark> = emptyList(),
    /** Scans in and wanted while the loop downloads: drawn as a filling arc on the bezel. */
    fetching: Pair<Int, Int>? = null,
    /** The product's legend colours ([Radar.legend]); drawn when [WatchSettings.legend] is on. */
    legend: IntArray = IntArray(0),
) {
    Box(Modifier.fillMaxSize()) {
            MapBackdrop(view, settings.basemap, tile, cachedTile, tilesVersion)
            val loaded = accentColor
            Canvas(Modifier.fillMaxSize()) {
                val w = size.width.toInt()
                val h = size.height.toInt()
                if (w == 0 || h == 0) return@Canvas
                loop?.let { drawScan(it, frame, view, settings.opacity) }
                // Warning polygons, in the NWS's colours, over the radar.
                if (settings.warnings) {
                    for (a in alerts.drawn) {
                        val color = Color(NwsAlerts.color(a.event))
                        for (ring in a.polygons) {
                            if (ring.size < 3) continue
                            val path = Path()
                            ring.forEachIndexed { i, p ->
                                val q = MapMath.toScreen(view, p[0], p[1], w, h)
                                if (i == 0) path.moveTo(q[0].toFloat(), q[1].toFloat()) else path.lineTo(q[0].toFloat(), q[1].toFloat())
                            }
                            path.close()
                            drawPath(path, color.copy(alpha = 0.18f))
                            drawPath(path, Color.Black, style = Stroke(3.5.dp.toPx()))
                            drawPath(path, color, style = Stroke(2.dp.toPx()))
                        }
                    }
                }
                // Storm cells: a dashed forecast track with a tick every 15 minutes, then the cell.
                if (settings.storms) storms?.let { sc ->
                    val dash = PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(), 3.dp.toPx()))
                    for (c in sc.cells) {
                        val at = MapMath.toScreen(view, c.lat, c.lon, w, h)
                        val o = Offset(at[0].toFloat(), at[1].toFloat())
                        if (c.track.isNotEmpty()) {
                            val path = Path().apply { moveTo(o.x, o.y) }
                            for (t in c.track) {
                                val q = MapMath.toScreen(view, t.lat, t.lon, w, h)
                                path.lineTo(q[0].toFloat(), q[1].toFloat())
                            }
                            drawPath(path, Color.Black, style = Stroke(3.dp.toPx(), pathEffect = dash))
                            drawPath(path, STORM, style = Stroke(1.5.dp.toPx(), pathEffect = dash))
                            for (t in c.track) {
                                val q = MapMath.toScreen(view, t.lat, t.lon, w, h)
                                drawCircle(STORM, 2.dp.toPx(), Offset(q[0].toFloat(), q[1].toFloat()))
                            }
                        }
                        drawCircle(Color.Black, 5.dp.toPx(), o)
                        drawCircle(STORM, 3.5.dp.toPx(), o)
                    }
                    // Rotation: a red triangle for a TVS, a yellow ring for a mesocyclone.
                    for (r in sc.rotations) {
                        val at = MapMath.toScreen(view, r.lat, r.lon, w, h)
                        val o = Offset(at[0].toFloat(), at[1].toFloat())
                        if (r.tornadic) {
                            val k = 8.dp.toPx()
                            val tri = Path().apply {
                                moveTo(o.x - k, o.y - k * 0.6f)
                                lineTo(o.x + k, o.y - k * 0.6f)
                                lineTo(o.x, o.y + k)
                                close()
                            }
                            drawPath(tri, Color(0xFFFF1744))
                            drawPath(tri, Color.White, style = Stroke(1.5.dp.toPx()))
                        } else {
                            drawCircle(Color.Black, 7.dp.toPx(), o, style = Stroke(4.dp.toPx()))
                            drawCircle(Color(0xFFFFEA00), 7.dp.toPx(), o, style = Stroke(2.dp.toPx()))
                        }
                    }
                }
                // The phone's detections: a tornado ID verdict as a diamond coloured by tier, a
                // debris signature as a white inverted triangle, a couplet as a ring (red cyclonic,
                // blue anticyclonic).
                for (m in relay) {
                    val at = MapMath.toScreen(view, m.lat, m.lon, w, h)
                    val o = Offset(at[0].toFloat(), at[1].toFloat())
                    when (m.kind) {
                        RelayKind.Tornado -> {
                            val k = 9.dp.toPx()
                            val d = Path().apply {
                                moveTo(o.x, o.y - k)
                                lineTo(o.x + k, o.y)
                                lineTo(o.x, o.y + k)
                                lineTo(o.x - k, o.y)
                                close()
                            }
                            drawPath(d, tierColor(m.tier))
                            drawPath(d, Color.White, style = Stroke(2.dp.toPx()))
                        }
                        RelayKind.Debris -> {
                            val k = 8.dp.toPx()
                            val tri = Path().apply {
                                moveTo(o.x - k, o.y - k * 0.7f)
                                lineTo(o.x + k, o.y - k * 0.7f)
                                lineTo(o.x, o.y + k)
                                close()
                            }
                            drawPath(tri, Color.White)
                            drawPath(tri, Color.Black, style = Stroke(1.5.dp.toPx()))
                        }
                        RelayKind.Couplet -> {
                            val c = if (m.title.contains("anticyclonic")) Color(0xFF448AFF) else Color(0xFFFF5252)
                            drawCircle(Color.Black, 6.dp.toPx(), o, style = Stroke(3.5.dp.toPx()))
                            drawCircle(c, 6.dp.toPx(), o, style = Stroke(2.dp.toPx()))
                        }
                    }
                }
                val s = MapMath.toScreen(view, site.lat, site.lon, w, h)
                // Range rings every 50 km out to the products' 230 km (460 for super-res reflectivity).
                if (settings.rings) {
                    val pxPerKm = 1000 / MapMath.metresPerPixel(site.lat, view.zoom)
                    val o = Offset(s[0].toFloat(), s[1].toFloat())
                    for (km in RING_KM) {
                        val r = (km * pxPerKm).toFloat()
                        if (r < 6.dp.toPx() || kotlin.math.abs((o - center).getDistance() - r) > size.maxDimension * .72f) continue
                        drawCircle(Color.Black.copy(alpha = 0.5f), r, o, style = Stroke(2.5.dp.toPx()))
                        drawCircle(Color.White.copy(alpha = 0.55f), r, o, style = Stroke(1.dp.toPx()))
                    }
                }
                drawCircle(Color.White, 4.dp.toPx(), Offset(s[0].toFloat(), s[1].toFloat()))
                drawCircle(Color.Black, 4.dp.toPx(), Offset(s[0].toFloat(), s[1].toFloat()), style = Stroke(1.5f))
                here?.let {
                    val m = MapMath.toScreen(view, it[0], it[1], w, h)
                    drawCircle(Color(0xFF4FC3F7), 5.dp.toPx(), Offset(m[0].toFloat(), m[1].toFloat()))
                    drawCircle(Color.White, 5.dp.toPx(), Offset(m[0].toFloat(), m[1].toFloat()), style = Stroke(2f))
                }
                reading?.let { (p, _) ->
                    drawCircle(Color.White, 7.dp.toPx(), p, style = Stroke(2f))
                }
                drawBezel(loop?.frames?.size ?: 0, frame, crownFrames, fetching, loaded)
            }
            if (settings.legend && legend.isNotEmpty() && loop != null) Legend(settings.product, legend, settings.speedUnit)
            TimeText(timeSource = object : androidx.wear.compose.material.TimeSource {
                override val currentTime: String
                    @Composable get() = clockText ?: WatchTime.time(now ?: Instant.now())
            })
            hint?.let {
                Plate(Modifier.align(Alignment.Center)) { Text(it, fontSize = 13.sp, color = Ink.text) }
            }
            reading?.let { (_, text) ->
                // The value first and large, then where it is.
                Plate(Modifier.align(Alignment.TopCenter).padding(top = 28.dp).widthIn(max = 160.dp)) {
                    val lines = text.split('\n')
                    Text(
                        lines.first(), fontSize = if (lines.first().length <= 12) 19.sp else 13.sp, fontWeight = FontWeight.Medium,
                        textAlign = TextAlign.Center, color = Ink.text,
                    )
                    for (line in lines.drop(1)) Text(line, fontSize = 12.sp, textAlign = TextAlign.Center, color = Ink.quiet, maxLines = 2, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
                }
            }
            Column(
                Modifier.align(Alignment.BottomCenter).padding(bottom = 5.dp).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                val shown = loop?.times?.getOrNull(frame)
                val at = now ?: Instant.now()
                val line = status.ifEmpty {
                    caption(site, settings.product, shown, at, settings.shownTilt, loop?.elevations?.getOrNull(frame), archive = settings.archive != null)
                }
                val (what, whenText) = splitCaption(line)
                val count = loop?.frames?.size ?: 0
                val place = if (status.isEmpty() && !settings.loop && count > 1) "${frame + 1}/$count" else null
                // Late data says so in words (from the status) and in colour; a frame picked out of the loop is not late.
                val late = settings.archive == null && (status.isNotEmpty() && whenText != null ||
                    shown != null && frame == count - 1 && Duration.between(shown, at).toMinutes() > 15)
                // A long reading needs this room on a small face, and names its own scan.
                if ((reading?.second?.count { it == '\n' } ?: 0) < 3) Plate(
                    Modifier.widthIn(max = 176.dp).clip(RoundedCornerShape(12.dp))
                        .clickable(onClickLabel = "Switch the crown between zoom and scans", onClick = onCaption),
                ) {
                    Text(what, fontSize = 12.sp, lineHeight = 14.sp, fontWeight = FontWeight.Medium, color = Ink.text, textAlign = TextAlign.Center)
                    listOfNotNull(whenText, place).joinToString(" · ").takeIf { it.isNotEmpty() }?.let {
                        Text(it, fontSize = 11.sp, lineHeight = 13.sp, color = if (late) Ink.caution else Ink.quiet, textAlign = TextAlign.Center)
                    }
                }
                Spacer(Modifier.height(2.dp))
                Row(horizontalArrangement = Arrangement.Center) {
                    GlyphButton(
                        if (settings.loop) Glyphs.Pause else Glyphs.Play,
                        if (settings.loop) "Pause the loop and step scans" else "Play the loop", onToggleLoop,
                    )
                    if (alerts.all.isNotEmpty()) {
                        val here = alerts.here.isNotEmpty()
                        GlyphButton(
                            Glyphs.Warning,
                            "${alerts.all.size} NWS alerts" + if (here) ", ${alerts.here.size} at your location" else "",
                            onAlerts,
                            fill = if (here) Color(NwsAlerts.color(alerts.all.first().event)) else Ink.plate,
                            tint = if (here) Color.Black else Ink.text,
                            count = "${alerts.all.size}",
                        )
                    }
                    GlyphButton(Glyphs.Sliders, "Settings and layers", onSettings)
                }
            }
    }
}

/**
 * A caption's two lines: what is shown ("KTLX · REF 0.5°"), then when ("4:04 pm · 3 min"). A
 * status that brings its own line break keeps it; one with nothing to split is one line.
 */
internal fun splitCaption(line: String): Pair<String, String?> {
    val broken = line.indexOf('\n')
    if (broken > 0) return line.substring(0, broken) to line.substring(broken + 1)
    val second = line.indexOf(" · ").takeIf { it > 0 }?.let { line.indexOf(" · ", it + 3) } ?: -1
    return if (second > 0) line.substring(0, second) to line.substring(second + 3) else line to null
}

/**
 * The loop on the bezel, along the right edge where the crown is: one segment a scan, the shown
 * one bright (thicker while the crown steps frames), so the place in the loop reads at a glance
 * and the crown's turn has a visible track. While scans download, the same arc fills with them.
 */
private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawBezel(
    frames: Int,
    frame: Int,
    crownFrames: Boolean,
    fetching: Pair<Int, Int>?,
    loaded: Color,
) {
    val inset = 4.dp.toPx()
    val stroke = (if (crownFrames) 5 else 3).dp.toPx()
    val topLeft = Offset(inset + stroke / 2, inset + stroke / 2)
    val arcSize = androidx.compose.ui.geometry.Size(size.width - 2 * inset - stroke, size.height - 2 * inset - stroke)
    val gap = 2f
    fun segments(n: Int, color: (Int) -> Color) {
        val each = BEZEL_SWEEP / n
        for (i in 0 until n) {
            drawArc(
                color(i), BEZEL_START + i * each + gap / 2, each - gap, useCenter = false,
                topLeft = topLeft, size = arcSize, style = Stroke(stroke, cap = androidx.compose.ui.graphics.StrokeCap.Round),
            )
        }
    }
    if (fetching != null) {
        val (have, want) = fetching
        segments(want) { if (it < have) loaded else Color(0x40FFFFFF) }
        return
    }
    if (frames < 2) return
    segments(frames) { i ->
        when {
            // Amber while the crown is on it, as every other place the crown can be.
            i == frame -> if (crownFrames) Ink.select else Color.White
            i < frame -> Color(0x99FFFFFF)
            else -> Color(0x40FFFFFF)
        }
    }
}

/** The bezel arc: from 50° above the 3 o'clock point to 50° below it, oldest at the top. */
private const val BEZEL_START = -50f
private const val BEZEL_SWEEP = 100f

/** A tornado ID tier's colour: possible orange, likely red, debris and confirmed magenta. */
fun tierColor(tier: Int): Color = when {
    tier >= 2 -> Color(0xFFD500F9)
    tier == 1 -> Color(0xFFFF1744)
    else -> Color(0xFFFF9100)
}

/** Crown travel for one zoom tick (half a zoom level at 180 px a level). */
private const val ZOOM_TICK_PX = 90f

/** The range rings' radii, km. */
private val RING_KM = listOf(50, 100, 150, 200, 250, 300, 350, 400, 450)

/**
 * The colour scale on the left bezel, across from the loop: low at the bottom, high at the top,
 * its ends named. On the edge it takes no map, and it cannot be taken for the caption's text.
 * Precipitation type has one step a class, snow to hail.
 */
@Composable
private fun Legend(product: Product, colours: IntArray, unit: SpeedUnit) {
    val (lo, hi) = when (product) {
        Product.Reflectivity -> "-10" to "75 dBZ"
        // The scale's ±40 m/s, in the unit readings are in.
        Product.Velocity -> formatKnots(40 * 1.943844f, unit).let { "in $it" to "out $it" }
        Product.Correlation -> "0.2" to "1.05"
        Product.Hydrometeor -> "snow" to "hail"
        Product.EchoTops -> "5" to "70 kft"
        Product.Vil -> "0" to "80 kg/m²"
        Product.RainHour -> "0.01" to "4 in"
        Product.RainTotal -> "0.01" to "10 in"
    }
    // Precipitation type in the order snow → rain → hail reads as a scale too.
    val shown = if (product == Product.Hydrometeor) {
        HC_LEGEND_ORDER.mapNotNull { code -> Hydrometeor.CLASSES.indexOfFirst { it.first == code }.takeIf { it in colours.indices }?.let { colours[it] } }
            .toIntArray()
    } else {
        colours
    }
    val measure = rememberTextMeasurer()
    Canvas(Modifier.fillMaxSize()) {
        if (shown.isEmpty()) return@Canvas
        val stroke = 5.dp.toPx()
        val inset = 4.dp.toPx() + stroke / 2
        val radius = size.minDimension / 2 - inset
        val box = androidx.compose.ui.geometry.Size(radius * 2, radius * 2)
        fun arc(color: Color, start: Float, sweep: Float, width: Float) =
            drawArc(color, start, sweep, false, Offset(inset, inset), box, style = Stroke(width))
        arc(Color.Black, LEGEND_START - .8f, LEGEND_SWEEP + 1.6f, stroke + 2.dp.toPx())
        val each = LEGEND_SWEEP / shown.size
        shown.forEachIndexed { i, c -> arc(Color(c).copy(alpha = 1f), LEGEND_START + i * each, each + .3f, stroke) }
        fun name(text: String, degrees: Float, below: Boolean) {
            val a = Math.toRadians(degrees.toDouble())
            val laid = measure.measure(text, TextStyle(color = Ink.text, fontSize = 10.sp, fontWeight = FontWeight.Medium))
            val pad = 3.dp.toPx()
            val x = center.x + (radius * Math.cos(a)).toFloat() + stroke / 2 + 4.dp.toPx()
            val y = center.y + (radius * Math.sin(a)).toFloat() - if (below) 0f else laid.size.height.toFloat()
            drawRoundRect(
                Ink.plate, Offset(x - pad, y), androidx.compose.ui.geometry.Size(laid.size.width + pad * 2, laid.size.height.toFloat()),
                androidx.compose.ui.geometry.CornerRadius(pad * 1.5f),
            )
            drawText(laid, topLeft = Offset(x, y))
        }
        name(lo, LEGEND_START, below = false)
        name(hi, LEGEND_START + LEGEND_SWEEP, below = true)
    }
}

/** The colour scale's place on the bezel: from the 9 o'clock point up to where the top plate begins. */
private const val LEGEND_START = 166f
private const val LEGEND_SWEEP = 42f

/** Precipitation-type classes in legend order: ice and snow, rain, then hail. */
private val HC_LEGEND_ORDER = listOf(30, 40, 50, 90, 60, 80, 70, 100, 110, 120)

/**
 * "KTLX · REF 0.5° · 4:04 pm · 3 min" — what, which product at which elevation angle, when, and
 * how old. With no angle known yet, a tilt above the lowest reads "REF T2".
 */
fun caption(
    site: Site,
    product: Product,
    time: Instant?,
    now: Instant = Instant.now(),
    tilt: Int = 0,
    elevation: Float? = null,
    archive: Boolean = false,
): String {
    val short = shortName(product, tilt, elevation)
    if (time == null) return "${site.id} · $short" + if (archive) " · archive" else ""
    // An archive scan's age means nothing; its date and local time do.
    if (archive) return "${site.id} · $short · ${ArchiveTime.captionText(time)}"
    val age = Duration.between(time, now).toMinutes().coerceAtLeast(0)
    return "${site.id} · $short · ${WatchTime.time(time)} · ${age} min"
}

private fun shortName(product: Product, tilt: Int, elevation: Float?) = when {
    elevation != null -> "${product.short} %.1f°".format(elevation)
    tilt > 0 -> "${product.short} T${tilt + 1}"
    else -> product.short
}

/** [caption] for a loop that is not live: "KTLX · REF 0.5° · Cached", then its time and how long ago that was. */
internal fun lateCaption(site: Site, product: Product, state: String, time: Instant?, now: Instant, tilt: Int = 0, elevation: Float? = null) =
    "${site.id} · ${shortName(product, tilt, elevation)} · $state\n" + when {
        time == null -> "No scan time"
        // Ahead of this clock: any age would be made up.
        time > now.plusSeconds(60) -> WatchTime.time(time)
        else -> "${WatchTime.time(time)} · ${agoText(time.toEpochMilli(), now.toEpochMilli())}"
    }

/** A mark from the phone, tapped: what it is, that it is a guess, and the scan it was made from. */
internal fun relayText(r: Relayed, m: RelayMark, where: String, now: Instant) = "${m.title}\nExperimental · ${r.site} scan " +
    (r.volumeTime?.let { "${agoText(it.toEpochMilli(), now.toEpochMilli())}, ${WatchTime.time(it)}" } ?: "time unknown") + "\n$where\n${m.detail}"

/** Whether [loop], moved and scaled to [view], still fills a [w] × [h] screen (but for a sliver) without being blown up. */
internal fun covers(loop: Loop, view: View, w: Int, h: Int): Boolean {
    val scale = Math.pow(2.0, view.zoom - loop.view.zoom)
    val c = MapMath.toScreen(view, loop.view.lat, loop.view.lon, w, h)
    fun fills(centre: Double, drawn: Double, side: Int) = centre - drawn / 2 <= side * .1 && centre + drawn / 2 >= side * .9
    return scale <= 4 && fills(c[0], loop.width * scale, w) && fills(c[1], loop.height * scale, h)
}

/** Where the map opens for [site]: where it was left, or on the radar. Left on "nearest", a radar that changes under a map in its range does not move the map. */
internal fun startView(settings: WatchSettings, site: Site, last: View?): View = when {
    !settings.lat.isNaN() && settings.site == site.id -> View(settings.lat, settings.lon, settings.zoom)
    settings.site.isEmpty() && last != null && MapMath.km(last.lat, last.lon, site.lat, site.lon) <= RANGE_KM -> last
    else -> View(site.lat, site.lon, settings.zoom)
}

/** How far the watch's products reach from the radar, but for super-res reflectivity. */
private const val RANGE_KM = 230.0
/** How soon a loop with something missing is asked for again, and how often a whole one is. */
private const val RETRY_MS = 15_000L
private const val REFRESH_MS = 120_000L

/** "12 km SW of you", or "40 km from KTLX" when there is no "you". */
fun whereText(at: DoubleArray, here: DoubleArray?, site: Site): String =
    if (here != null) {
        val km = MapMath.km(here[0], here[1], at[0], at[1])
        if (km < 1) "at your location" else "%.0f km %s of you".format(km, compass(here[0], here[1], at[0], at[1]))
    } else {
        "%.0f km from %s".format(MapMath.km(site.lat, site.lon, at[0], at[1]), site.id)
    }
