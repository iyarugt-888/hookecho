package io.hookecho.HookEcho.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Chip
import androidx.wear.compose.material.ChipDefaults
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import java.time.Duration
import java.time.Instant

/** A cell's trend line, ready to chart. */
fun trendSeries(c: PhoneCell, k: TrendKind): ChartSeries =
    ChartSeries(k.label, k.color, c.trendTimes, c.trends[k].orEmpty())

/** A forecast line, ready to chart. */
fun forecastSeries(l: ForecastLine): ChartSeries = ChartSeries(l.modelLabel, l.color, l.times, l.values)

/** "HRRR 18Z run · 31/51 leads": a forecast line's state in words. */
fun forecastLineText(l: ForecastLine): String {
    val run = l.run?.let { java.time.format.DateTimeFormatter.ofPattern("HH'Z' 'run'").withZone(java.time.ZoneOffset.UTC).format(it) }
    val state = when (l.status) {
        "loading" -> if (l.expected > 0) "${l.values.size}/${l.expected} leads" else "reading…"
        "not_offered" -> "not offered${l.why?.let { ": $it" } ?: ""}"
        "failed" -> "failed"
        else -> null
    }
    return listOfNotNull(l.modelLabel, run, state).joinToString(" · ")
}

/** "now 72°F · 65–88°F" for a product's chip, from its first line with values. */
fun forecastChipText(lines: List<ForecastLine>, now: Long): String {
    val l = lines.firstOrNull { it.values.any { v -> v != null } } ?: return lines.firstOrNull()?.let(::forecastLineText) ?: ""
    val s = forecastSeries(l)
    val at = ChartMath.times(listOf(s)).let { ts -> ts.getOrNull(ChartMath.nearest(ts, now)) }
    val current = at?.takeIf { kotlin.math.abs(it - now) <= 5400 }?.let { ChartMath.valueAt(s, it) }?.let { "now " + ChartMath.format(it, l.unit, l.decimals) }
    val more = if (lines.any { it.loading }) "loading" else null
    return listOfNotNull(current, ChartMath.spread(s, l.unit, l.decimals), more).joinToString(" · ")
}

/** A list row with a small graph under its two lines; tap for the full chart. */
@Composable
fun GraphRow(title: String, detail: String, series: List<ChartSeries>, titleColor: Color = Color.White, onClick: () -> Unit) {
    CrownAction(onClick)
    Column(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(Color(0xFF202124))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Text(title, fontSize = 13.sp, color = titleColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(detail, fontSize = 10.sp, color = Color(0xFFB0B0B0), maxLines = 1, overflow = TextOverflow.Ellipsis)
        LineChart(series, "", 0, cursor = null, now = null, labels = false, modifier = Modifier.fillMaxWidth().height(24.dp).padding(top = 3.dp))
    }
}

/** Severity colour, as the phone's table shades it: grey, yellow, orange, red. */
fun severityColor(s: Int?): Color = when {
    s == null -> Color(0xFFE0E0E0)
    s >= 70 -> Color(0xFFFF4D4D)
    s >= 45 -> Color(0xFFFF8C3C)
    s >= 25 -> Color(0xFFFFE066)
    else -> Color(0xFFE0E0E0)
}

private fun ageText(received: Instant, now: Instant): String {
    val m = Duration.between(received, now).toMinutes().coerceAtLeast(0)
    return if (m == 0L) "now" else "$m min ago"
}

/** The phone's storm cells, most severe first; tap one for its console. */
@Composable
fun PhoneCellsScreen(
    cells: PhoneCells?,
    site: Site,
    here: DoubleArray?,
    onOpen: (PhoneCell) -> Unit,
    onDismiss: () -> Unit,
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val now = Instant.now()
        var nearby by rememberSaveable { mutableStateOf(false) }
        val header: Row = { ListHeader { Text("Phone · SCIT cells") } }
        val order: Row = {
            ValueChip("Rank by", if (nearby) "Nearest first" else "Severity") { nearby = !nearby }
        }
        val age = cells?.time?.let { ageText(it, now) } ?: "unknown scan time"
        val stamp = (if (cells?.fresh(now) == true) "" else "Cached · ") + age
        val rows: List<Row> = when {
            cells == null -> listOf(header, note("Nothing from the phone yet. Open HookEcho on your phone with Send detections to my watch on."))
            cells.cells.isEmpty() -> listOf(header, note("${cells.site}: no storm cells tracked · $stamp"))
            else -> listOf(header, note("${cells.site} · ${cells.cells.size} cells · $stamp")) +
                (if (here == null) emptyList() else listOf(order)) +
                (if (here != null && nearby) cells.cells.sortedBy { MapMath.km(here[0], here[1], it.lat, it.lon) } else cells.cells).map { c ->
                    val row: Row = {
                        val sev = c.severity?.let { " · $it" } ?: ""
                        GraphRow(
                            title = "Cell ${c.id}$sev",
                            detail = listOf(whereText(doubleArrayOf(c.lat, c.lon), here, site), cellSummary(c)).filter { it.isNotEmpty() }.joinToString(" · "),
                            series = (c.chartable.firstOrNull()?.let { listOf(trendSeries(c, it)) }).orEmpty(),
                            titleColor = severityColor(c.severity),
                        ) { onOpen(c) }
                    }
                    row
                }
        }
        WatchList(rows)
    }
}

/** One cell's console: each trend as a graph (tap for the crown-read chart), then every attribute. */
@Composable
fun PhoneCellScreen(
    cell: PhoneCell,
    site: Site,
    here: DoubleArray?,
    unit: SpeedUnit,
    onTrend: (TrendKind) -> Unit,
    onShow: (Double, Double) -> Unit,
    onDismiss: () -> Unit,
    scan: Instant?,
    now: Instant,
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val rows = phoneCellRows(cell, site, here, unit, onTrend, onShow).toMutableList()
        val approach = if (scan != null && here != null) cell.approach(here, scan, now) else null
        val label = approach?.let { "SCIT estimate · closest %.0f km in ~%d min within track".format(it.km, it.minutes) }
        rows.add(2, note(listOfNotNull(scan?.let { "Scan " + ageText(it, now) } ?: "Unknown scan time",
            label, "Experimental · check NWS warnings").joinToString(" · ")))
        WatchList(rows)
    }
}

/** The cell console's rows: where, each trend graph, Show on map, every attribute. */
fun phoneCellRows(
    cell: PhoneCell,
    site: Site,
    here: DoubleArray?,
    unit: SpeedUnit,
    onTrend: (TrendKind) -> Unit,
    onShow: (Double, Double) -> Unit,
): List<Row> {
        val header: Row = { ListHeader { Text("Cell ${cell.id}", color = severityColor(cell.severity)) } }
        val where: Row = { note(whereText(doubleArrayOf(cell.lat, cell.lon), here, site))() }
        val trends: List<Row> = cell.chartable.map { k ->
            val row: Row = {
                val s = trendSeries(cell, k)
                val last = s.values.lastOrNull { it != null }
                GraphRow(
                    title = "${k.label} trend",
                    detail = listOfNotNull(last?.let { ChartMath.format(it, k.unit, 0) }, ChartMath.spread(s, k.unit, 0)).joinToString(" · "),
                    series = listOf(s),
                ) { onTrend(k) }
            }
            row
        }
        val noTrend: List<Row> = if (trends.isEmpty()) listOf(note("Trends start once the phone has two scans of this cell.")) else emptyList()
        val show: Row = {
            CrownChip(
                onClick = { onShow(cell.lat, cell.lon) },
                label = { Text("Show on map") },
                colors = ChipDefaults.primaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        val attrs: List<Row> = cellAttributes(cell, unit).map { (label, value) ->
            val row: Row = {
                Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 1.dp)) {
                    Text(label, fontSize = 10.sp, color = Color(0xFF9E9E9E))
                    Text(value, fontSize = 14.sp)
                }
            }
            row
        }
        return listOf(header, where) + trends + noTrend + listOf(show) + attrs
}

enum class ForecastGroup(val title: String, val model: String, val fields: List<String>) {
    Overview("HRRR forecast", "hrrr", PhoneData.OVERVIEW),
    Environment("HRRR environment", "hrrr", listOf("cape", "td2m", "rh2m", "pwat", "t850", "z500")),
    Surface("HRRR surface", "hrrr", listOf("vis", "tcdc", "snod", "wind10m", "gust", "precip")),
    Rapid("RAP forecast", "rap", listOf("t2m", "td2m", "wind10m", "cape", "pwat", "z500")),
    Nest("NAM 3 km nest", "nam-nest", listOf("t2m", "td2m", "wind10m", "cape", "refc", "precip")),
    Global("GFS forecast", "gfs", listOf("t2m", "td2m", "wind10m", "mslp", "precip", "z500")),
}

enum class CompareSet(val title: String, val ids: List<String>) {
    Rapid("HRRR + RAP", listOf("hrrr", "rap")),
    Nest("HRRR + Nest", listOf("hrrr", "nam-nest")),
    Global("HRRR, Nest, GFS", listOf("hrrr", "nam-nest", "gfs")),
    Workspace("Phone selection", listOf("phone")),
}

internal fun comparisonRows(product: String, select: (CompareSet) -> Unit): List<Row> {
    val header: Row = { ListHeader { Text("Compare · " + ForecastTile.shortName(product)) } }
    return listOf(header) + CompareSet.values().map { choice ->
        val row: Row = {
            ValueChip(choice.title, if (choice == CompareSet.Workspace) "Open phone app" else if (choice == CompareSet.Rapid) "Background · one field" else "NAM Nest · background") {
                select(choice)
            }
        }
        row
    }
}

@Composable
internal fun CompareScreen(product: String, dismiss: () -> Unit, select: (CompareSet) -> Unit) {
    SwipeToDismissBox(onDismissed = dismiss) { behind ->
        if (!behind) WatchList(comparisonRows(product, select))
    }
}

/** Cache identity includes the model set, field, span and point. */
data class ForecastAsk(val lat: Double, val lon: Double, val hours: Int, val phoneModels: Boolean, val product: String?,
    val group: ForecastGroup = ForecastGroup.Overview,
    val comparison: CompareSet? = null,
) {
    fun comparing(choice: CompareSet, slug: String) = copy(
        phoneModels = choice == CompareSet.Workspace, comparison = choice, product = slug,
    )

    fun matches(f: PhoneForecast): Boolean =
        f.id == id && f.hours == hours && kotlin.math.abs(lat - f.lat) <= 0.00051 &&
            kotlin.math.abs(lon - f.lon) <= 0.00051 && f.lines.isNotEmpty() &&
            (comparison == null || f.lines.map { it.unit }.distinct().size == 1) &&
            f.lines.all { it.product in products && (phoneModels || it.model in models) }
    /** Explicit model selection or the foreground workspace. */
    val models: List<String> get() = comparison?.ids ?: if (phoneModels) listOf("phone") else listOf(group.model)

    /** One field for comparison, otherwise the selected product group. */
    val products: List<String> get() = if ((phoneModels || comparison != null) && product != null) listOf(product) else group.fields

    /** The same ask gets the same id, so the phone's answer is matched to it (and a stored one reused). */
    val id: String get() = "w" + Integer.toHexString(listOf("%.3f".format(java.util.Locale.ROOT, lat), "%.3f".format(java.util.Locale.ROOT, lon), hours, models, products).hashCode())

    fun request(): String = forecastRequest(id, lat, lon, products, models, hours)
}

/** The span chip's choices, hours. */
val FORECAST_HOURS = listOf(24, 48, 120)

fun hoursLabel(h: Int) = if (h % 24 == 0 && h > 48) "${h / 24} days" else "$h h"

/**
 * The model forecast at a point, read by the phone: the HRRR overview (one graph a product), or
 * one product in every model the phone's forecast window has ticked.
 */
@Composable
fun ForecastScreen(
    ask: ForecastAsk,
    forecast: PhoneForecast?,
    whereLabel: String,
    link: String?,
    onGroup: (ForecastGroup) -> Unit,
    onProduct: (String) -> Unit,
    onHours: () -> Unit,
    onWhere: () -> Unit,
    onAgain: () -> Unit,
    onDismiss: () -> Unit,
    backgroundForecast: PhoneForecast? = null,
    onBackground: (String) -> Unit = {},
) {
    SwipeToDismissBox(onDismissed = onDismiss) { background ->
        if (background) return@SwipeToDismissBox
        val now = Instant.now()
        val header: Row = { ListHeader { Text(ask.group.title) } }
        val f = forecast?.takeIf(ask::matches)
        val run = f?.run?.let { java.time.format.DateTimeFormatter.ofPattern("dd MMM HH'Z'").withZone(java.time.ZoneOffset.UTC).format(it) }
        val state = note(listOfNotNull(
            link?.takeUnless { it.startsWith("Open HookEcho") && f?.fresh(now) == true },
            f?.let { (if (it.fresh(now)) "Phone" else "Cached") + " · " + ageText(it.generated, now) },
            run?.let { "Run $it" },
            f?.takeUnless { it.done }?.let { "${it.lines.count { l -> !l.loading }}/${it.lines.size} settled" },
            formatPoint(ask.lat, ask.lon),
        ).joinToString(" · "))
        val products: List<Row> = f?.products?.map { (product, lines) ->
            val row: Row = {
                GraphRow(
                    title = lines.first().label.ifEmpty { product },
                    detail = forecastChipText(lines, now.epochSecond),
                    series = lines.filter { it.values.isNotEmpty() }.map(::forecastSeries),
                ) { onProduct(product) }
            }
            row
        }.orEmpty()
        val hourly = f?.chartLines(HOURLY_PRECIP)?.firstOrNull()
        val timing: List<Row> = if (hourly == null) emptyList() else listOf({
            ValueChip("Hourly precip", hourly.precipWindow(now)) { onProduct(HOURLY_PRECIP) }
        })
        val controls: List<Row> = listOf(
            { Setting("Span", hoursLabel(ask.hours), onHours) },
            { Setting("Where", whereLabel, onWhere) },
            { Setting("Ask phone again", "%.2f, %.2f".format(ask.lat, ask.lon), onAgain) },
        )
        // The phone's background forecast (the tile's): at its own place, every few hours.
        val bg: List<Row> = backgroundForecast?.takeIf { it.lines.isNotEmpty() }?.let { b ->
            listOf(note("Background · ${formatPoint(b.lat, b.lon)} · ${ForecastTile.header(b, now)}")) + b.products.map { (product, lines) ->
                val row: Row = {
                    GraphRow(
                        title = lines.first().label.ifEmpty { product },
                        detail = forecastChipText(lines, now.epochSecond),
                        series = lines.filter { it.values.isNotEmpty() }.map(::forecastSeries),
                    ) { onBackground(product) }
                }
                row
            }
        }.orEmpty()
        val groups = ForecastGroup.values().filter { it != ask.group }.map { group ->
            val row: Row = {
                Setting(group.title, group.fields.joinToString(" · ") { ForecastTile.shortName(it) }) { onGroup(group) }
            }
            row
        }
        androidx.compose.runtime.key(ask.group) {
            WatchList(listOf(header, state) + timing + products + controls + groups + bg)
        }
    }
}

@Composable
private fun Setting(label: String, value: String, onClick: () -> Unit) {
    CrownChip(
        onClick = onClick,
        label = { Text(label) },
        secondaryLabel = { Text(value) },
        colors = ChipDefaults.secondaryChipColors(),
        modifier = Modifier.fillMaxWidth(),
    )
}

private fun note(text: String): Row = {
    Text(text, fontSize = 11.sp, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp))
}
