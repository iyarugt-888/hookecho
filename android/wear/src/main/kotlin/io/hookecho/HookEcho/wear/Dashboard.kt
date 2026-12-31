package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import java.time.Instant
import kotlin.math.roundToInt

/** In-app routes only. The radar remains the root even for a dashboard launch. */
internal class RouteHistory<T>(private val root: T) {
    private val stack = mutableListOf(root)
    val current get() = stack.last()

    /** The way here from the root, for [restore]. */
    val path: List<T> get() = stack.toList()

    /** Walk a saved [path] again. The root is always this version's. */
    fun restore(path: List<T>) {
        stack.clear()
        stack.add(root)
        for (step in path) if (step !in stack) stack.add(step)
    }

    fun open(next: T): T {
        val existing = stack.indexOf(next)
        if (existing < 0) stack.add(next)
        else stack.subList(existing + 1, stack.size).clear()
        return current
    }

    fun back(): T {
        if (stack.size > 1) stack.removeAt(stack.lastIndex)
        return current
    }
}

/** What the dashboard can show above its tools. A person picks which, and in what order. */
enum class DashCard(val label: String, val about: String) : Card {
    Now("Conditions", "Temperature · dew · wind"),
    Rain("Rain timing", "Next 12 hours"),
    Alerts("NWS alerts", "Warnings in force"),
    Storms("Nearest storm", "Distance · direction"),
    Trends("Forecast graphs", "From the HRRR tile"),
    Phone("Phone link", "Last heard");

    companion object {
        /** A saved order; names this version does not know are dropped, and an empty one is a choice. */
        fun parse(saved: String): List<Card> = saved.split(',').mapNotNull { name ->
            entries.firstOrNull { it.name == name } ?: name.removePrefix(PinCard.PREFIX).takeIf { it != name }?.toIntOrNull()?.let(::PinCard)
        }.distinct()
    }
}

/** The tracked cell nearest [lat]/[lon], as "38 km SW", with where it is heading. */
internal fun nearestStorm(storms: StormCells, lat: Double, lon: Double, unit: SpeedUnit): Pair<String, String>? {
    val cell = storms.cells.minByOrNull { MapMath.km(lat, lon, it.lat, it.lon) } ?: return null
    val km = MapMath.km(lat, lon, cell.lat, cell.lon)
    val where = if (km < 1) "At your location" else "${km.roundToInt()} km ${compass(lat, lon, cell.lat, cell.lon)}"
    val toward = cell.towardDeg
    val speed = cell.speedKt
    val motion = if (toward != null && speed != null) "to ${compassName(toward)} ${formatKnots(speed, unit)}" else "no motion yet"
    return where to "Cell ${cell.id} · $motion"
}

/**
 * The glance: what is in force here, what it is like, when rain comes, what is near. It reads what the watch already holds and asks for nothing. The forecast graphs are
 * always labelled with their own point.
 */
@Composable
internal fun Dashboard(
    site: Site,
    alerts: WatchAlerts,
    forecast: PhoneForecast?,
    now: Instant,
    go: (MapAction) -> Unit,
    dismiss: () -> Unit,
    home: (Home) -> Unit = {},
    onBackground: (String) -> Unit = {},
    static: Boolean = false,
    settings: WatchSettings = WatchSettings(),
    update: (WatchSettings) -> Unit = {},
    today: TodayData? = null,
    storms: StormCells? = null,
    here: DoubleArray? = null,
    phone: String? = null,
    precip: () -> Unit = {},
    board: PinBoard = PinBoard(),
) {
    var editing by rememberSaveable { mutableStateOf(false) }
    /** The card being moved, by its saved name. */
    var chosen by rememberSaveable { mutableStateOf<String?>(null) }
    var queue by rememberSaveable { mutableStateOf(false) }
    if (queue && board.pins.isNotEmpty()) {
        BackHandler { queue = false }
        WeatherMenu("pin-queue", queueRows(board, now.epochSecond), { queue = false }, 0, back = true)
        return
    }
    if (editing) {
        val card = chosen?.let { DashCard.parse(it).firstOrNull() }?.takeIf { board.label(it) != null }
        val back = { if (card != null) chosen = null else editing = false }
        BackHandler { back() }
        if (card != null) WeatherMenu("dashboard-card-" + card.name, cardRows(card, settings, update, board, now.epochSecond) { chosen = null }, back, back = true)
        else WeatherMenu("dashboard-cards", cardListRows(settings, update, board) { chosen = it.name }, back, back = true)
        return
    }
    SwipeToDismissBox(onDismissed = dismiss) { behind ->
        if (behind) return@SwipeToDismissBox
        val rows = mutableListOf<Row>()
        // While something is in force here it comes first, wherever its card is or if it is hidden.
        // The saved order is not touched.
        val warned = alerts.here.firstOrNull()
        if (warned != null) rows += {
            MarkedChip(warned.event, WatchTime.expiry(warned.expires, now) + " · at your location" + if (alerts.all.size > 1) " · ${alerts.all.size} in all" else "",
                Color(NwsAlerts.color(warned.event))) { go(MapAction.Alerts) }
        }
        for (card in settings.cards) when (card) {
            is PinCard -> when (val pin = board.find(card)) {
                is ModelPin -> rows += { ModelCard(pin, board.models[pin.id], settings, now, board.coming[pin.id], board.tasks[pin.id]) { board.open(pin) } }
                is RadarPin -> rows += { RadarCard(pin, board.scans[pin.id], settings, now) { board.open(pin) } }
                null -> Unit
            }
            DashCard.Now -> rows += { NowCard(today, settings, now) { go(MapAction.Today) } }
            DashCard.Rain -> if (today != null) rows += { RainCard(today, settings, now, precip) }
            DashCard.Alerts -> if (warned == null) rows += {
                val first = alerts.all.firstOrNull()
                MarkedChip(
                    first?.event ?: "NWS alerts",
                    when {
                        first == null -> alerts.none(now)
                        else -> "${alerts.all.size} in ${site.state}, " + when {
                            here == null -> "your location is not known"
                            alerts.hereKnown(now) -> "none at your location"
                            else -> "your location not checked"
                        }
                    },
                    mark = first?.let { Color(NwsAlerts.color(it.event)) },
                ) { go(MapAction.Alerts) }
            }
            DashCard.Storms -> {
                val near = storms?.let { nearestStorm(it, here?.get(0) ?: site.lat, here?.get(1) ?: site.lon, settings.speedUnit) }
                rows += {
                    ValueChip(
                        near?.first?.let { it + if (here == null) " of ${site.id}" else "" } ?: "Storm cells",
                        near?.second?.let { it + (storms.time?.let { at -> " · ${WatchTime.time(at)}" } ?: "") } ?: when {
                            !settings.storms -> "Storm tracks are off"
                            storms != null -> "None tracked by ${site.id}"
                            else -> "No recent storm data"
                        },
                    ) { go(MapAction.Storms) }
                }
            }
            DashCard.Trends -> forecast?.let { f ->
                rows += { ListHeader { Text(formatPoint(f.lat, f.lon)) } }
                rows += { Text(ForecastTile.header(f, now), fontSize = 11.sp, color = Ink.quiet, textAlign = TextAlign.Center) }
                f.chartLines(HOURLY_PRECIP).firstOrNull()?.let { hourly ->
                    rows += { ValueChip("Hourly precip", hourly.precipWindow(now)) { onBackground(HOURLY_PRECIP) } }
                }
                for (line in f.lines.filter { it.values.any { v -> v != null } }.take(4)) {
                    rows += {
                        GraphRow(ForecastTile.shortName(line.product), forecastLineText(line),
                            listOf(forecastSeries(line))) { onBackground(line.product) }
                    }
                }
            }
            DashCard.Phone -> if (phone != null) rows += { ValueChip("Phone link", phone) { go(MapAction.Settings) } }
        }
        if (board.pins.isNotEmpty()) rows += { ValueChip("Refresh pins", "Models and radar · now", board.refresh) }
        if (board.pins.isNotEmpty()) rows += { ValueChip("Refresh queue", queueText(board, now.epochSecond)) { queue = true } }
        rows += { ValueChip("Radar · ${site.id}", site.city) { home(Home.Radar) } }
        if (warned == null && DashCard.Alerts !in settings.cards)
            rows += { ValueChip("NWS alerts", alerts.all.firstOrNull()?.event ?: alerts.none(now)) { go(MapAction.Alerts) } }
        rows += { ValueChip("Tools", "Forecasts · maps · settings") { home(Home.Tools) } }
        rows += { ValueChip("Edit dashboard", "Order, hide and pin cards") { editing = true } }
        HomeList(Home.Now, alerts, now, home, rows, static)
    }
}

/** Conditions at the Today place, each with its source and time; or what is missing and where to get it. */
@Composable
private fun NowCard(data: TodayData?, s: WatchSettings, now: Instant, open: () -> Unit) {
    val t = now.epochSecond
    val obs = data?.current(t)?.takeIf { it.c != null }
    val hour = data?.upcoming(t)?.firstOrNull()?.takeIf { it.at <= t && data.fresh(t) }
    CrownAction(open)
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(26.dp)).clickable(onClick = open).padding(horizontal = 12.dp, vertical = 5.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (obs == null && hour == null) {
            Text(if (data == null) "No conditions yet" else "Conditions are out of date", fontSize = 15.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center)
            Text(
                if (data == null) "Open Today to read them from your phone" else "Last read ${stamp(data.fetched)}. Open Today to refresh",
                fontSize = 12.sp, color = Ink.quiet, textAlign = TextAlign.Center,
            )
            return@Column
        }
        Text(
            s.degrees(obs?.c?.let { it * 1.8 + 32 } ?: hour?.f),
            fontSize = 38.sp, lineHeight = 41.sp, fontWeight = FontWeight.Medium, color = Ink.text,
        )
        val sky = hour?.text?.takeIf { it.isNotEmpty() }
        val source = if (obs != null) "${data!!.station} ${WatchTime.time(Instant.ofEpochSecond(obs.at))}" else "Forecast ${hour!!.clock}"
        Text(listOfNotNull(sky, source).joinToString(" · "), fontSize = 12.sp, color = Ink.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
        val dew = obs?.dew?.let { "Dew " + s.degrees(it * 1.8 + 32) }
        val wind = obs?.kmh?.let { v ->
            val from = obs.dir?.let { compassName(it.toFloat()) + " " }.orEmpty()
            val gust = obs.gust?.takeIf { it > v }?.let { " G" + s.speedUnit.fromKmh(it)?.roundToInt() }.orEmpty()
            from + s.speedUnit.fromKmh(v)?.roundToInt() + gust + " " + s.speedUnit.label
        }
        listOfNotNull(dew, wind).joinToString(" · ").takeIf { it.isNotEmpty() }?.let { Text(it, fontSize = 13.sp, color = Ink.text) }
    }
}

/** Twelve hourly chances as bars, those at the person's threshold in the accent, and the first one in words. */
@Composable
private fun RainCard(data: TodayData, s: WatchSettings, now: Instant, open: () -> Unit) {
    val t = now.epochSecond
    val span = 12
    val start = t - t % 3600
    val hours = data.window(t, span).associateBy { ((it.at - start) / 3600).toInt() }
    val fresh = data.fresh(t)
    val words = (if (fresh) "" else "Stale · ") + data.window(t, span).rainSummary(s.rainThreshold)
    val read = WatchTime.time(Instant.ofEpochSecond(data.fetched))
    val on = accentColor
    CrownAction(open)
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(26.dp)).background(Ink.surface).clickable(onClick = open)
            .semantics { contentDescription = "Rain chance, next $span hours. $words. Read $read" }
            .padding(horizontal = 16.dp, vertical = 7.dp),
    ) {
        // When, first and largest: on a small face it is all that shows without a turn.
        Text("Rain · $words", fontSize = 14.sp, fontWeight = FontWeight.Medium, color = if (fresh) Ink.text else Ink.caution, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Canvas(Modifier.fillMaxWidth().height(24.dp).padding(vertical = 3.dp)) {
            val each = size.width / span
            for (i in 0 until span) {
                val pop = hours[i]?.pop
                val x = i * each + each * .14f
                val w = each * .72f
                // An hour with no forecast is a dash on the floor, not a zero.
                if (pop == null) drawLine(Ink.line, Offset(x, size.height - 1f), Offset(x + w, size.height - 1f), 2f)
                else {
                    val h = maxOf(3f, size.height * pop / 100f)
                    drawRoundRect(if (pop >= s.rainThreshold) on else Ink.muted, Offset(x, size.height - h), Size(w, h), CornerRadius(w / 4))
                }
            }
        }
        Text("$span h · ≥${s.rainThreshold}% · read $read", fontSize = 11.sp, color = Ink.quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Everything the watch can open that is not one of the other three places. */
internal fun toolRows(cells: PhoneCells?, now: Instant, go: (MapAction) -> Unit, environment: () -> Unit) = buildList<Row> {
    add { ValueChip("Today", "Hourly · rain · daily") { go(MapAction.Today) } }
    add { ValueChip("Settings", "Radar · phone · tiles") { go(MapAction.Settings) } }
    add { ValueChip("Map layers", "HRRR · RAP · NAM · MRMS") { go(MapAction.Layers) } }
    add {
        ValueChip("Cell trends", cells?.let {
            "${it.site} · ${it.cells.size} · " + if (it.fresh(now)) "recent" else "cached"
        } ?: "From phone") { go(MapAction.Cells) }
    }
    add { ValueChip("Forecasts", "HRRR · RAP · NAM · GFS") { go(MapAction.Forecast) } }
    add { ValueChip("Models on watch", "Runs compared · no phone") { go(MapAction.Models) } }
    add { ValueChip("Environment", "CAPE · moisture · heights", environment) }
    add { ValueChip("Phone analysis", "Maps · profiles · SPC") { go(MapAction.Weather) } }
    add { ValueChip("Observations", "Nearby METARs") { go(MapAction.Observations) } }
    add { ValueChip("Flood gauges", "History · flood maps") { go(MapAction.Rivers) } }
    add { ValueChip("Saved places", "Radar · forecasts · METAR") { go(MapAction.Places) } }
    add { ValueChip("Archive", "Historical scans") { go(MapAction.Archive) } }
}

@Composable
internal fun ToolsScreen(rows: List<Row>, alerts: WatchAlerts, now: Instant, home: (Home) -> Unit, dismiss: () -> Unit, static: Boolean = false) =
    SwipeToDismissBox(onDismissed = dismiss) { behind -> if (!behind) HomeList(Home.Tools, alerts, now, home, rows, static) }
