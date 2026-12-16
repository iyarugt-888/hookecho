package io.hookecho.HookEcho.wear

import androidx.compose.runtime.Composable
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.SwipeToDismissBox
import androidx.wear.compose.material.Text
import java.time.Instant

/** In-app routes only. The radar remains the root even for a dashboard launch. */
internal class RouteHistory<T>(private val root: T) {
    private val stack = mutableListOf(root)
    val current get() = stack.last()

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

/** No model or location fetch on entry. The tile's forecast is always labelled with its own point. */
@Composable
internal fun Dashboard(
    site: Site,
    alerts: WatchAlerts,
    cells: PhoneCells?,
    forecast: PhoneForecast?,
    now: Instant,
    go: (MapAction) -> Unit,
    environment: () -> Unit,
    dismiss: () -> Unit,
    onBackground: (String) -> Unit = {},
    static: Boolean = false,
) {
    SwipeToDismissBox(onDismissed = dismiss) { behind ->
        if (behind) return@SwipeToDismissBox
        val rows = mutableListOf<Row>(
            { ListHeader { Text("HookEcho") } },
            { ValueChip("Radar · ${site.id}", site.city, dismiss) },
            { ValueChip("NWS alerts", alerts.all.firstOrNull()?.event ?: alerts.notice ?: "No active alerts") { go(MapAction.Alerts) } },
            {
                ValueChip("Cell trends", cells?.let {
                    "${it.site} · ${it.cells.size} · " + if (it.fresh(now)) "recent" else "cached"
                } ?: "From phone") { go(MapAction.Cells) }
            },
            { ValueChip("Map layers", "HRRR · RAP · NAM · MRMS") { go(MapAction.Layers) } },
            { ValueChip("Phone analysis", "Maps · profiles · SPC") { go(MapAction.Weather) } },
            { ValueChip("Saved places", "Radar · forecasts · METAR") { go(MapAction.Places) } },
            { ValueChip("Observations", "Nearby METARs") { go(MapAction.Observations) } },
            { ValueChip("Flood gauges", "History · flood maps") { go(MapAction.Rivers) } },
            { ValueChip("Today", "Hourly · rain · daily") { go(MapAction.Today) } },
            { ValueChip("Forecasts", "HRRR · RAP · NAM · GFS") { go(MapAction.Forecast) } },
            { ValueChip("Environment", "CAPE · moisture · heights", environment) },
        )
        forecast?.let { f ->
            rows += { ListHeader { Text(formatPoint(f.lat, f.lon)) } }
            rows += { Text(ForecastTile.header(f, now)) }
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
        rows += { ValueChip("Archive", "Historical scans") { go(MapAction.Archive) } }
        rows += { ValueChip("Settings", "Radar · phone · tiles") { go(MapAction.Settings) } }
        WatchList(rows, static = static)
    }
}
