package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.*
import io.hookecho.HookEcho.DailyConfig
import io.hookecho.HookEcho.DailyPoint
import io.hookecho.HookEcho.PointLink
import io.hookecho.HookEcho.Outing
import java.time.*
import java.time.format.DateTimeFormatter
import kotlin.math.roundToInt
import kotlinx.coroutines.*

internal fun MutableList<Row>.weatherReading(label: String, value: String, select: () -> Unit) {
    add {
        CrownChip(
            select,
            label = {
                Text(label, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            },
            secondaryLabel = {
                Text(
                    value,
                    fontSize = 12.sp,
                    color = Ink.quiet,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            },
            colors = rowColors(),
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

internal fun MutableList<Row>.precipRows(
    window: List<OutlookHour>,
    span: Int,
    threshold: Int,
    fresh: Boolean,
    select: (OutlookHour) -> Unit,
) {
    val groups = window.precipWindows(threshold)
    if (!fresh) info("Stale or missing forecast")
    add {
        Text("${window.count { it.pop != null }}/$span h · ≥$threshold%", fontSize = 13.sp,
            color = accentColor)
    }
    groups.forEach { group ->
        val level = if (group.elevated) "≥" else "<"
        weatherReading(group.label, "$level$threshold% · peak ${group.peak.chance}") {
            select(group.peak)
        }
    }
    if (groups.isEmpty()) info("Hourly chances unavailable")
    else info("Start · duration. Select for peak hour.")
}

internal fun MutableList<Row>.outingRows(
    slots: List<Outing>, duration: Int, daytimeOnly: Boolean,
    change: () -> Unit, toggle: () -> Unit, select: (Outing) -> Unit,
) {
    weatherReading("$duration h outing", if (daytimeOnly) "7 am–9 pm" else "All hours", change)
    for (slot in slots) {
        val start = WatchTime.day(Instant.ofEpochSecond(slot.start))
        weatherReading(start, "Peak chance ${slot.peak}%") { select(slot) }
    }
    weatherReading("Time filter", if (daytimeOnly) "7 am–9 pm" else "All hours", toggle)
}

internal fun todayRows(
    p: DailyPoint,
    data: TodayData?,
    settings: WatchSettings,
    now: Long,
    status: String?,
    alerts: WatchAlerts,
    go: (String) -> Unit,
) =
    buildList<Row> {
        val obs = data?.current(now)
        val hours = data?.upcoming(now).orEmpty()
        val hour = hours.firstOrNull()?.takeIf { it.at <= now }
        val temp = obs?.c?.let { it * 1.8 + 32 } ?: hour?.f
        add { ListHeader { Text("Today") } }
        // What is in force here comes before the weather.
        for ((i, a) in alerts.here.withIndex()) add {
            MarkedChip(a.event, WatchTime.expiry(a.expires, Instant.ofEpochSecond(now)) + " · NWS", Color(NwsAlerts.color(a.event))) { go("alert$i") }
        }
        weatherReading(
            settings.degrees(temp) +
                " · " +
                (hour?.text?.ifEmpty { "Forecast" } ?: if (obs != null) "Observed" else "Weather"),
            if (obs?.c != null) data.station + " · " + WatchTime.time(Instant.ofEpochSecond(obs.at))
            else if (hour != null) "Forecast · " + hour.clock else status ?: "Choose a location",
        ) {
            go(
                if (obs != null) "station"
                else if (hour != null) "hourly" else if (status != null) "refresh" else "places"
            )
        }
        if (data != null && !data.fresh(now) && hours.isNotEmpty())
            info("Stale forecast · " + stamp(data.hourlyIssued))
        weatherReading(
            "Precip ≥${settings.rainThreshold}% · 12 h",
            data?.window(now, 12).orEmpty().rainSummary(settings.rainThreshold),
        ) {
            go("rain")
        }
        pick("Live radar", formatPoint(p.lat, p.lon)) { go("radar") }
        if (status != null) info(status)
        pick("Hourly", "Up to 48 h · charts") { go("hourly") }
        pick("Daily", "Up to 7 days") { go("daily") }
        pick("Station", data?.station?.ifBlank { "Unavailable" } ?: "Unavailable") { go("station") }
        pick("HRRR future radar", "Simulated reflectivity") { go("future") }
        pick("Model forecasts", "Point analysis") { go("forecast") }
        pick("Location", formatPoint(p.lat, p.lon)) { go("places") }
        pick("Refresh", data?.let { "Fetched " + stamp(it.fetched) } ?: "Request from phone") {
            go("refresh")
        }
        pick("Today settings", "Updates · units · rain") { go("settings") }
        if (data != null && data.source.isNotBlank())
            info(data.source + " · hourly " + stamp(data.hourlyIssued))
        info("NWS alerts · " + if (alerts.here.isEmpty()) alerts.none(Instant.ofEpochSecond(now)) else alerts.notice ?: "in force here")
    }

@Composable
internal fun TodayScreen(
    start: DailyPoint,
    setup: Boolean,
    precip: Boolean,
    places: List<SavedPlace>,
    s: WatchSettings,
    update: (WatchSettings) -> Unit,
    site: String,
    clock: Instant,
    forecasts: List<PhoneForecast>,
    radar: (DailyPoint) -> Unit,
    forecast: (DailyPoint) -> Unit,
    dismiss: () -> Unit,
    home: (Home) -> Unit = {},
) {
    val c = LocalContext.current
    val scope = rememberCoroutineScope()
    var p by remember(start) { mutableStateOf(start) }
    val now = clock.epochSecond
    var stack by
        remember(start, setup, precip) {
            mutableStateOf(when {
                setup -> listOf("settings")
                precip -> listOf("home", "rain")
                else -> listOf("home")
            })
        }
    val page = stack.last()
    var status by remember(p) { mutableStateOf<String?>(null) }
    var tries by remember(p) { mutableIntStateOf(0) }
    val revision by TodayStore.changes.collectAsState()
    val config = remember(revision) { TodayStore.config(c)?.takeIf { it.minutes > 0 } }
    var data by remember(p) { mutableStateOf<TodayData?>(null) }
    var alerts by remember(p) { mutableStateOf(WatchAlerts(notice = "Checking NWS…")) }
    val live = alerts.active(clock)
    var detail by remember { mutableStateOf<OutlookHour?>(null) }
    var day by remember { mutableStateOf<List<OutlookHour>>(emptyList()) }
    var candidate by remember { mutableStateOf(p) }
    var saving by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var rainRequest by remember(p) { mutableIntStateOf(0) }
    var rainStatus by remember(p) { mutableStateOf<String?>(null) }
    var requesting by remember(p) { mutableStateOf(false) }
    LaunchedEffect(p, rainRequest) {
        if (rainRequest == 0) return@LaunchedEffect
        val ask = ForecastAsk(p.lat, p.lon, 24, false, null, ForecastGroup.Precipitation)
        requesting = true
        try {
            PointClient.request(c, ask) { rainStatus = it }
        } finally {
            requesting = false
        }
    }
    var duration by remember { mutableIntStateOf(2) }
    var daytimeOnly by remember { mutableStateOf(true) }
    var horizon by remember { mutableIntStateOf(24) }
    var outing by remember(p) { mutableStateOf<Outing?>(null) }
    var span by remember { mutableIntStateOf(12) }
    var target by remember { mutableStateOf<Long?>(null) }
    var map by remember { mutableStateOf<WeatherKey?>(null) }
    var selectedAlert by remember { mutableStateOf<Alert?>(null) }
    fun back() {
        if (stack.size == 1) dismiss() else stack = stack.dropLast(1)
    }
    fun go(to: String) {
        when {
            to == "refresh" -> tries++
            to == "radar" -> radar(p)
            to == "forecast" -> forecast(p)
            to.startsWith("alert") -> {
                selectedAlert = live.here.getOrNull(to.drop(5).toInt())
                stack = stack + "alert"
            }
            else -> {
                if (to == "settings") message = null
                if (to == "future") {
                    message = null
                    map = null
                    target = if (page == "detail") detail?.at else null
                }
                stack = stack + to
            }
        }
    }
    BackHandler { back() }
    LaunchedEffect(p, revision) { data = withContext(Dispatchers.IO) { TodayStore.read(c, p) } }
    LaunchedEffect(p, tries, setup) {
        if (setup) return@LaunchedEffect
        TodayStore.select(c, p)
        val cache = withContext(Dispatchers.IO) { TodayStore.read(c, p) }
        if (
            tries == 0 &&
                cache != null &&
                now - cache.fetched in 0..1799 &&
                cache.fresh(now) &&
                cache.hours.isNotEmpty()
        )
            return@LaunchedEffect
        val point = p
        PointClient.exchange(c, point.request(), PointLink.DAILY, false, { status = it }) { body ->
            withContext(Dispatchers.IO) { TodayStore.accept(c, point, body) }
        }
    }
    LaunchedEffect(p, tries, setup) {
        if (!setup)
            while (true) {
                val url = NwsAlerts.pointUrl(p.lat, p.lon)
                val list = withContext(Dispatchers.IO) { NwsAlerts.fetch(url) }
                alerts = alerts.refreshed(list, emptyList(), Instant.now())
                delay(300000)
            }
    }
    LaunchedEffect(page, target, p) {
        if (page == "future") {
            val k = WeatherKey(View(p.lat, p.lon, 8.0), site, "hrrr", "refc")
            val requested = target
            if (requested == null) {
                map = k
                return@LaunchedEffect
            }
            fetchWeather(c, k.copy(service = "map-manifest"), status = { message = it }) { r ->
                val cycles = r.body.getJSONArray("cycles")
                map =
                    (0 until cycles.length())
                        .map { cycles.getJSONArray(it) }
                        .mapNotNull {
                            val run = it.getLong(0)
                            val delta = requested - run
                            if (delta % 3600L == 0L && delta in 0..it.getLong(1) * 3600)
                                k.copy(run = run, lead = (delta / 60).toInt())
                            else null
                        }
                        .maxByOrNull { it.run }
            }
            if (map == null && message == null) message = "No matching HRRR hour"
        }
    }
    if (page == "rainfall") {
        WeatherStudio(View(p.lat, p.lon, 8.0), site, s.basemap, ::back, rainFirst = true)
        return
    }
    if (page == "future" && map != null) {
        val prefs = remember { c.getSharedPreferences(ANALYSIS_PREFS, 0) }
        var pin by remember { mutableStateOf(MapShortcut.parse(prefs.getString("shortcut", null))) }
        WeatherMap(
            map!!,
            s.basemap,
            null,
            pin,
            {
                pin = it
                prefs.edit().putString("shortcut", it?.id).apply()
            },
            ::back,
        )
        return
    }
    if (page == "alert" && selectedAlert != null) {
        AlertScreen(selectedAlert!!, null, ::back)
        return
    }
    val d = data
    val hours = d?.upcoming(now).orEmpty()
    val window = d?.window(now, span).orEmpty()
    val readings = d?.obs.orEmpty()
    val rain = remember(p, forecasts, now) { rainLine(p, forecasts, now) }
    val rainSeries = remember(rain, now, span, s.rainMm) { rain?.rainChart(now, span, s.rainMm) }
    if (page == "amounts") {
        if (rainSeries != null && rain?.run != null)
            ChartScreen(
                "HRRR · hour ending",
                "Run " + stamp(rain.run.epochSecond),
                listOf(rainSeries),
                if (s.rainMm) "mm" else "in",
                if (s.rainMm) 1 else 2,
                now,
                now,
                ::back,
            )
        else
            WeatherMenu(
                "amounts",
                buildList<Row> {
                    info("No current amounts")
                    pick("Back", "Precipitation", ::back)
                },
                ::back,
            )
        return
    }
    val amount: (Double) -> String = {
        if (s.rainMm) decimal(it) + " mm" else "%.2f in".format(it / 25.4)
    }
    val unit = if (s.fahrenheit) "°F" else "°C"
    val wind: (Double?) -> String = {
        it?.let { v -> formatKnots((v / 1.852).toFloat(), s.speedUnit) } ?: "—"
    }
    if (
        page in
            listOf(
                "Chance",
                "Temperature",
                "Hourly wind",
                "Pressure",
                "Station history",
                "Wind history",
            )
    ) {
        val series = buildList {
            fun line(label: String, color: Long, f: (StationReading) -> Double?) {
                add(
                    ChartSeries(
                        label,
                        color,
                        readings.map { it.at }.toLongArray(),
                        readings.map(f),
                        5400,
                    )
                )
            }
            when (page) {
                "Station history" -> {
                    line("Air", 0xffffb260) {
                        it.c?.let { v -> if (s.fahrenheit) v * 1.8 + 32 else v }
                    }
                    line("Dew", 0xff65edcb) {
                        it.dew?.let { v -> if (s.fahrenheit) v * 1.8 + 32 else v }
                    }
                }
                "Wind history" -> {
                    line("Wind", 0xff8edaff) { s.speedUnit.fromKmh(it.kmh) }
                    line("Gust", 0xffffbc70) { s.speedUnit.fromKmh(it.gust) }
                }
                "Pressure" -> line("Station", 0xff94e0ff) { it.pa?.div(100) }
                else ->
                    add(
                        ChartSeries(
                            page,
                            0xff78dfff,
                            hours.map { it.at }.toLongArray(),
                            hours.map {
                                if (page == "Chance") it.pop?.toDouble()
                                else if (page == "Hourly wind")
                                    s.speedUnit.fromKmh(it.mph?.times(1.609344))
                                else if (s.fahrenheit) it.f else it.f?.let { v -> (v - 32) / 1.8 }
                            },
                            3600,
                        )
                    )
            }
        }
        ChartScreen(
            page,
            if (page in listOf("Chance", "Temperature", "Hourly wind")) d?.source else d?.station,
            series,
            when (page) {
                "Chance" -> "%"
                "Pressure" -> "hPa"
                "Wind history",
                "Hourly wind" -> s.speedUnit.label
                else -> unit
            },
            if (page in listOf("Pressure", "Wind history", "Hourly wind")) 1 else 0,
            now,
            now,
            ::back,
        )
        return
    }
    fun save(minutes: Int) {
        if (saving) return
        saving = true
        scope.launch {
            val ok = withContext(Dispatchers.IO) { TodayStore.configure(c, candidate, minutes) }
            message = if (ok) "Saved · sync when paired" else "Pair or update phone · retry"
            saving = false
            if (ok) stack = stack.takeWhile { it != "settings" } + "settings"
        }
    }
    val rows =
        if (page == "home") todayRows(p, d, s, now, status, live, ::go)
        else
            buildList<Row> {
                add { ListHeader { Text(page.replaceFirstChar { it.uppercase() }) } }
                fun hourRow(h: OutlookHour) {
                    weatherReading(
                        h.clock + " · " + s.degrees(h.f),
                        h.chance +
                            " · " +
                            (if (page == "rain" || page == "outing") rain?.amount(h)?.let(amount) else null)
                                .orEmpty()
                                .ifBlank { h.text },
                    ) {
                        detail = h
                        go("detail")
                    }
                }
                when (page) {
                    "future" -> {
                        info(message ?: "Finding model run…")
                        pick("Back", "Forecast", ::back)
                    }
                    "places",
                    "subscribe" -> {
                        if (page == "places")
                            pick("Starting point", formatPoint(start.lat, start.lon)) {
                                p = start
                                back()
                            }
                        if (places.isEmpty()) info("Save a place from the radar menu")
                        for (place in places) pick(place.radar, place.point) {
                            val selected = DailyPoint.of(place.lat, place.lon)
                            if (page == "places") {
                                p = selected
                                back()
                            } else {
                                candidate = selected
                                go("interval")
                            }
                        }
                    }
                    "settings" -> {
                        pick(
                            "Phone updates",
                            config?.let { "Every ${it.minutes} min" } ?: "Off · saved place",
                        ) {
                            go("subscribe")
                        }
                        if (config != null)
                            pick("Stop updates", formatPoint(config.point.lat, config.point.lon)) {
                                candidate = config.point
                                go("disable")
                            }
                        message?.let { info(it) }
                        pick("Precip threshold", "${s.rainThreshold}%") {
                            update(
                                s.copy(
                                    rainThreshold =
                                        if (s.rainThreshold >= 90) 10 else s.rainThreshold + 10
                                )
                            )
                        }
                        pick("Temperature", unit) { update(s.copy(fahrenheit = !s.fahrenheit)) }
                        pick("HRRR amounts", if (s.rainMm) "mm" else "inches") {
                            update(s.copy(rainMm = !s.rainMm))
                        }
                        info("One saved point · best effort. HRRR downloads are separate.")
                    }
                    "interval",
                    "disable" -> {
                        info(formatPoint(candidate.lat, candidate.lon))
                        if (saving) info("Saving…")
                        else {
                            message?.let { info(it) }
                            if (page == "disable") pick("Confirm stop", "Phone updates") { save(0) }
                            else
                                for (m in DailyConfig.intervals.drop(1)) pick(
                                    "Every $m min",
                                    "Set only this place",
                                ) {
                                    save(m)
                                }
                        }
                    }
                    "download" -> {
                        info("HRRR precipitation · " + formatPoint(p.lat, p.lon))
                        pick("Request 24 h", "Uses phone data") {
                            rainRequest++
                            back()
                        }
                        pick("Cancel", "Keep cached data", ::back)
                    }
                    "planner" -> {
                        val slots = d?.outings(now, duration, horizon, daytimeOnly).orEmpty()
                        outingRows(slots, duration, daytimeOnly, { duration = duration % 4 + 1 },
                            { daytimeOnly = !daytimeOnly }) {
                            outing = it
                            go("outing")
                        }
                        if (slots.isEmpty()) {
                            if (d?.fresh(now) != true) pick("Refresh", "Forecast stale or missing") { go("refresh") }
                            else info("No complete $duration h interval")
                        }
                        pick("Search span", "Next $horizon hours") { horizon = if (horizon == 48) 12 else horizon * 2 }
                        info("Lowest peak hourly chances first. Only full hours with forecasts count.")
                        if (d != null) info(d.source + " · " + stamp(d.hourlyIssued))
                        pick("Live radar", "Nearest site") { radar(p) }
                        pick("Back", "Precipitation", ::back)
                    }
                    "outing" -> {
                        val slot = outing
                        if (slot == null || d == null || slot !in d.outings(now, duration, horizon, daytimeOnly)) {
                            pick("Review times", "Forecast or time changed", ::back)
                        } else {
                            val bins = d.hours.filter { it.at in slot.start until slot.end }
                            info(WatchTime.day(Instant.ofEpochSecond(slot.start)) + " · $duration h")
                            live.here.forEachIndexed { i, a -> pick(a.event, "Official NWS · now") { go("alert$i") } }
                            val winds = bins.mapNotNull { it.mph }
                            if (winds.size == duration) info("Peak wind · " + wind(winds.max() * 1.609344))
                            val total = rain?.outingTotal(slot)
                            if (total != null) {
                                info("HRRR total · " + amount(total))
                                info("Run " + stamp(rain.run!!.epochSecond))
                            } else if (requesting) info(rainStatus ?: "Requesting HRRR…")
                            else if (slot.end <= now + 86400) {
                                pick("Get HRRR amounts", rainStatus ?: "24 h · phone download") { go("download") }
                            } else info("HRRR total unavailable")
                            bins.forEach(::hourRow)
                            info(d.source + " · " + stamp(d.hourlyIssued))
                            pick("Live radar", "Nearest site") { radar(p) }
                            pick("Back", "Planner", ::back)
                        }
                    }
                    "windows" -> {
                        precipRows(window, span, s.rainThreshold, d?.fresh(now) == true) {
                            detail = it
                            go("detail")
                        }
                        pick("Live radar", "Nearest site") { radar(p) }
                    }
                    "hourly",
                    "rain" -> {
                        if (page == "rain") {
                            pick("Next $span hours", (if (d != null && !d.fresh(now)) "Stale · " else "") + window.rainSummary(s.rainThreshold)) {
                                span = if (span == 48) 12 else span * 2
                            }
                            pick("Live radar", "Nearest site") { radar(p) }
                            if (window.any { it.pop != null }) {
                                pick("Outing planner", "Lowest peak chances") { go("planner") }
                                pick("Precip windows", "Group by ${s.rainThreshold}% chance") { go("windows") }
                            }
                            pick("Rain maps", "Rate · totals · WPC") { go("rainfall") }
                            info(
                                rain?.let {
                                    "HRRR · " + stamp(it.run!!.epochSecond) + " · hour totals"
                                } ?: "No matching HRRR amounts"
                            )
                            if (rainSeries != null) {
                                val peak =
                                    rainSeries.values.indices
                                        .filter { rainSeries.values[it] != null }
                                        .maxByOrNull { rainSeries.values[it]!! }!!
                                pick(
                                    "HRRR hourly",
                                    "Peak " +
                                        ChartMath.format(
                                            rainSeries.values[peak]!!,
                                            if (s.rainMm) "mm" else "in",
                                            if (s.rainMm) 1 else 2,
                                        ),
                                ) {
                                    go("amounts")
                                }
                                val bins = rainSeries.values.count { it != null }
                                info("$bins of $span hourly amounts")
                                if (rainSeries.values[peak]!! > 0)
                                    info("Peak hour ending " + stamp(rainSeries.times[peak]))
                            }
                            if (requesting) info(rainStatus ?: "Requesting HRRR…")
                            else
                                pick("Get HRRR amounts", rainStatus ?: "24 h · phone download") {
                                    go("download")
                                }
                            val amounts = window.mapNotNull { rain?.amount(it) }
                            if (
                                amounts.size == span &&
                                    window.zipWithNext().all { it.second.at - it.first.at == 3600L }
                            )
                                info("Full $span h bins · " + amount(amounts.sum()))
                        }
                        if (hours.any { it.pop != null })
                            pick("Precip chance", "Hourly %") { go("Chance") }
                        if (hours.any { it.f != null })
                            pick("Temperature", "Hourly $unit") { go("Temperature") }
                        if (hours.any { it.mph != null })
                            pick("Hourly wind", s.speedUnit.label) { go("Hourly wind") }
                        if (hours.isEmpty()) info(status ?: "Hourly unavailable")
                        else
                            info(
                                (if (d?.fresh(now) == true) "" else "Stale · ") +
                                    d?.source +
                                    " · " +
                                    stamp(d!!.hourlyIssued)
                            )
                        (if (page == "rain") window else hours).forEach(::hourRow)
                    }
                    "detail" ->
                        detail?.let { h ->
                            info(h.clock + " · " + s.degrees(h.f))
                            info(h.text + " · " + h.chance)
                            info(
                                "Wind " +
                                    wind(h.mph?.times(1.609344)) +
                                    (h.dir?.let { " · ${it.roundToInt()}°" } ?: "")
                            )
                            rain?.amount(h)?.let {
                                info(
                                    "HRRR " +
                                        amount(it) +
                                        " · ending " +
                                        WatchTime.time(Instant.ofEpochSecond(h.at + 3600))
                                )
                                info("Run " + stamp(rain.run!!.epochSecond))
                            }
                            pick("HRRR radar", "Simulated · " + h.clock) { go("future") }
                            pick("Live radar", "Now") { radar(p) }
                        }
                    "daily" -> {
                        val fallback = d?.source == "Open-Meteo"
                        val daily = if (fallback) d!!.hours else d?.periods.orEmpty()
                        if (daily.isEmpty()) info(status ?: "Daily unavailable")
                        else {
                            val at = if (fallback) d!!.hourlyIssued else d!!.issued
                            info(
                                (if (now - at > 43200) "Stale · " else "") +
                                    d.source +
                                    " · " +
                                    stamp(at)
                            )
                            if (fallback) info("Range of available hours")
                            daily
                                .groupBy { it.date() }
                                .entries
                                .take(7)
                                .forEach { (date, values) ->
                                    val temps = values.mapNotNull { it.f }
                                    val range =
                                        if (fallback)
                                            s.degrees(temps.minOrNull()) +
                                                " – " +
                                                s.degrees(temps.maxOrNull())
                                        else
                                            values.joinToString(" · ") {
                                                (if (it.day) "Day " else "Night ") + s.degrees(it.f)
                                            }
                                    pick(
                                        date.format(DateTimeFormatter.ofPattern("EEE MMM d")),
                                        range,
                                    ) {
                                        day = values
                                        go("periods")
                                    }
                                }
                        }
                    }
                    "periods" ->
                        day.forEach {
                            if (d?.source == "Open-Meteo") hourRow(it)
                            else {
                                info(it.clock + " · " + s.degrees(it.f))
                                info(it.text + " · " + it.chance)
                                info("Wind " + wind(it.mph?.times(1.609344)))
                            }
                        }
                    "station" -> {
                        val o = readings.lastOrNull()
                        if (o == null) info(status ?: "No station report")
                        else {
                            info(d!!.station)
                            info((if (d.current(now) == null) "Stale · " else "") + stamp(o.at))
                            pick(
                                "Air · dew",
                                s.degrees(o.c?.let { it * 1.8 + 32 }) +
                                    " · " +
                                    s.degrees(o.dew?.let { it * 1.8 + 32 }),
                            ) {
                                go("Station history")
                            }
                            o.rh?.let { info("Humidity ${it.roundToInt()}%") }
                            pick("Wind · gust", wind(o.kmh) + " · " + wind(o.gust)) {
                                go("Wind history")
                            }
                            o.dir?.let { info("From ${it.roundToInt()}°") }
                            o.pa?.let {
                                pick("Pressure", decimal(it / 100) + " hPa") { go("Pressure") }
                            }
                            d.pressureTrend()?.let { info("3 h change %+.1f hPa".format(it)) }
                        }
                    }
                }
            }
    if (page == "home") WeatherMenu(page + p.key, listOf<Row>({ HomeBar(null, live, clock, home) }) + rows, ::back, centre = 0, back = true,
        clock = WatchTime.time(clock), lift = homeLift())
    else WeatherMenu(page + p.key, rows, ::back, back = page !in setOf("future", "download", "planner", "outing"))
}
