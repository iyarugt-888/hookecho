package io.hookecho.HookEcho.wear

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.*
import androidx.wear.compose.material.Text
import androidx.wear.protolayout.ActionBuilders
import androidx.wear.protolayout.DimensionBuilders.expand
import androidx.wear.protolayout.DimensionBuilders.weight
import androidx.wear.protolayout.LayoutElementBuilders
import androidx.wear.protolayout.ModifiersBuilders

enum class TileMetric(val label: String, val tint: Long) {
    Rain("Precip chance", 0xff65ead1),
    Temperature("Temperature", 0xffffbb79),
    Wind("Wind", 0xff95deff);

    internal fun series(data: TodayData, now: Long, settings: WatchSettings, count: Int): TilePlot {
        val unit = when (this) {
            Rain -> "%"
            Temperature -> if (settings.fahrenheit) "°F" else "°C"
            Wind -> settings.speedUnit.label
        }
        val hours = data.window(now, count).associateBy { it.at }
        val times = LongArray(count) { now - now % 3600 + it * 3600L }
        val values = times.map { t ->
            val hour = hours[t]
            when (this) {
                Rain -> hour?.pop?.toDouble()
                Temperature -> hour?.f?.let { if (settings.fahrenheit) it else (it - 32) / 1.8 }
                Wind -> hour?.mph?.let {
                    when (settings.speedUnit) {
                        SpeedUnit.MilesPerHour -> it
                        SpeedUnit.Knots -> it / 1.15077945
                        SpeedUnit.MetresPerSecond -> it * .44704
                    }
                }
            }?.takeIf { it.isFinite() }
        }
        return TilePlot(name, label, ChartSeries("Hourly", tint, times, values, 3600), unit, 0)
    }
}

internal data class TilePlot(val id: String, val title: String, val series: ChartSeries, val unit: String, val decimals: Int)
internal data class TileZone(val target: String, val label: String, val height: Float)

internal fun forecastZones(products: List<String>): List<TileZone> {
    if (products.isEmpty()) return listOf(TileZone("tiles", "Set up HRRR", 384f))
    val height = 242f / products.size
    return listOf(TileZone("forecast", "Full forecast", 84f)) + products.mapIndexed { i, slug ->
        TileZone("plot/$slug", ForecastTile.shortName(slug), height + if (i == products.lastIndex) 58f else 0f)
    }
}

internal fun tileTargets(pkg: String, zones: List<TileZone>): LayoutElementBuilders.Column {
    val column = LayoutElementBuilders.Column.Builder().setWidth(expand()).setHeight(expand())
    for (zone in zones) {
        val panel = zone.target.startsWith("plot/")
        val activity = if (panel) TilePanelActivity::class.java else MapActivity::class.java
        val launch = ActionBuilders.AndroidActivity.Builder().setPackageName(pkg).setClassName(activity.name)
            .addKeyToExtraMapping(MapActivity.EXTRA_SCREEN, ActionBuilders.stringExtra(zone.target)).build()
        val action = if (zone.target == ModelTileService.REFRESH) ActionBuilders.LoadAction.Builder().build()
            else ActionBuilders.LaunchAction.Builder().setAndroidActivity(launch).build()
        val click = ModifiersBuilders.Clickable.Builder().setId(zone.target).setOnClick(action).build()
        val modifiers = ModifiersBuilders.Modifiers.Builder().setClickable(click)
            .setSemantics(ModifiersBuilders.Semantics.Builder().setContentDescription(zone.label).build()).build()
        column.addContent(LayoutElementBuilders.Box.Builder().setWidth(expand()).setHeight(weight(zone.height))
            .setModifiers(modifiers).build())
    }
    return column.build()
}

internal fun tileRows(s: WatchSettings, save: (WatchSettings) -> Unit, actions: TileActions,
                      preview: (String) -> Unit, refresh: () -> Unit, today: android.graphics.Bitmap? = null) = buildList<Row> {
    add { ListHeader { Text("Watch tiles") } }
    // The Today tile as it will draw with these choices, from what the watch already holds.
    if (today != null) add {
        androidx.compose.foundation.Image(
            today.asImageBitmap(), "Today tile preview",
            Modifier.size(112.dp).clip(androidx.compose.foundation.shape.CircleShape)
                .border(1.dp, Ink.line, androidx.compose.foundation.shape.CircleShape),
        )
    }
    pick("Today graph", s.tileMetric.label) {
        save(s.copy(tileMetric = TileMetric.entries[(s.tileMetric.ordinal + 1) % TileMetric.entries.size]))
    }
    pick("Time span", "${s.tileHours} hours") {
        save(s.copy(tileHours = when (s.tileHours) { 6 -> 12; 12 -> 24; else -> 6 }))
    }
    add { Toggle("Tap graphs", s.tilePlots) { save(s.copy(tilePlots = it)) } }
    pick("Explore Today", "Cached hours") { preview(s.tileMetric.name) }
    info(if (s.tilePlots) "Tap the top for the app or a graph for its cursor. Turn the crown to explore."
         else "Today and HRRR open their full screens.")
    add { ListHeader { Text("Radar") } }
    add { Toggle("Quick panel", s.radarPanel) { save(s.copy(radarPanel = it)) } }
    pick("Radar refresh", "Every ${s.refreshMin} min") {
        val options = WatchSettings.REFRESH_CHOICES
        save(s.copy(refreshMin = options[(options.indexOf(s.refreshMin) + 1) % options.size]))
    }
    pick("Refresh radar", "Request a scan", refresh)
    pick("Radar panel", "Scan · alerts · map") { preview("radar") }
    add { ListHeader { Text("HRRR graphs") } }
    pick("Phone updates", everyLabel(s.forecastEveryH), actions.every)
    pick("Read one now", "Request from phone", actions.now)
    pick("Explore HRRR", "Cached graphs") { preview(s.tileProducts.first()) }
    if (s.tileProducts.size > 1) pick("Move first to end", ForecastTile.shortName(s.tileProducts.first())) {
        save(s.copy(tileProducts = s.tileProducts.drop(1) + s.tileProducts.first()))
    }
    for ((slug, label) in ForecastTile.PRODUCTS) {
        val position = s.tileProducts.indexOf(slug)
        add { Toggle(if (position < 0) label else "${position + 1} · $label", position >= 0) { actions.toggle(slug) } }
    }
    info("Add and reorder tiles in the system tile carousel or Pixel Watch app.")
}
