package io.hookecho.HookEcho.wear

import android.content.Intent
import android.os.Bundle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.runtime.*
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.wear.compose.material.Text
import java.time.Instant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** A short-lived, local-only surface. No map startup, GPS, refresh jobs or phone requests. */
class TilePanelActivity : CrownActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val id = intent.getStringExtra(MapActivity.EXTRA_SCREEN)?.removePrefix("plot/")
        val daily = TileMetric.entries.any { it.name == id }
        if (id == null || (!daily && id != "radar" && id !in ForecastTile.SLUGS)) {
            finish()
            return
        }
        setContent {
            val settings = remember { WatchSettings.load(this) }
            HookTheme(settings.look()) {
                var plot by rememberSaveable { mutableStateOf<String?>(id) }
                var now by remember { mutableStateOf(Instant.now()) }
                var data by remember { mutableStateOf<TodayData?>(null) }
                var meta by remember { mutableStateOf<Snapshot.Meta?>(null) }
                var loaded by remember { mutableStateOf(false) }
                val forecast by PhoneData.background.collectAsState()
                val changes by TodayStore.changes.collectAsState()
                LaunchedEffect(if (daily) changes else 0) {
                    withContext(Dispatchers.IO) {
                        when {
                            daily -> data = TodayStore.selected(this@TilePanelActivity)?.let { TodayStore.read(this@TilePanelActivity, it) }
                            id == "radar" -> meta = Snapshot.meta(this@TilePanelActivity)
                            else -> PhoneData.load(this@TilePanelActivity)
                        }
                    }
                    loaded = true
                    while (true) {
                        delay(60000 - System.currentTimeMillis() % 60000)
                        if (id == "radar") meta = withContext(Dispatchers.IO) { Snapshot.meta(this@TilePanelActivity) }
                        now = Instant.now()
                    }
                }
                if (!loaded) {
                    androidx.compose.foundation.layout.Box(
                        androidx.compose.ui.Modifier.fillMaxSize(), contentAlignment = androidx.compose.ui.Alignment.Center
                    ) { Text("Reading tile…") }
                    return@HookTheme
                }
                val f = forecast
                val d = data
                val scan = meta?.takeIf { validRadarScan(it.scan, now) }
                val title = if (daily) "Today" else if (id == "radar") "Radar" else "HRRR"
                val plots = remember(d, f, now) {
                    when {
                        daily -> TileMetric.entries.mapNotNull { d?.let { source -> it.series(source, now.epochSecond, settings, settings.tileHours) } }
                        id == "radar" -> emptyList()
                        else -> (settings.tileProducts + id).distinct().mapNotNull { slug ->
                            f?.lines?.firstOrNull { it.product == slug }?.let {
                                TilePlot(slug, ForecastTile.shortName(slug), forecastSeries(it), it.unit, it.decimals)
                            }
                        }
                    }.filter { it.series.values.any { v -> v?.isFinite() == true } }
                }
                val active = plots.firstOrNull { it.id == plot }
                val source = when {
                    daily && d != null -> (if (d.fresh(now.epochSecond)) "Issued " else "Stale ") + stamp(d.hourlyIssued)
                    id == "radar" && scan != null -> tileCaption(scan, now, settings.product)
                    !daily && id != "radar" && f != null -> ForecastTile.header(f, now)
                    else -> "No cached data"
                }
                fun launch(target: String) {
                    startActivity(Intent(this, MapActivity::class.java).putExtra(MapActivity.EXTRA_SCREEN, target))
                    finish()
                }
                fun close() {
                    if (active == null) finish() else plot = null
                }
                BackHandler { close() }
                if (settings.pinchDouble != PinchAction.Off || settings.pinchTriple != PinchAction.Off)
                    PinchNavigation("tile-$plot", settings, false) {
                        launch(when (it) { PinchAction.Today -> "today"; PinchAction.Layers -> "layers"; else -> "radar" })
                    }
                if (active != null) {
                    ChartScreen(active.title, source, listOf(active.series), active.unit, active.decimals,
                        now.epochSecond, now.epochSecond, ::close, "Tile menu" to { plot = null }, tilePanel = true)
                } else {
                    val rows = buildList<Row> {
                        add { ListHeader { Text("$title tile") } }
                        info(source)
                        if (daily && d != null) info(formatPoint(d.point.lat, d.point.lon))
                        if (!daily && id != "radar" && f != null) info(formatPoint(f.lat, f.lon))
                        if (id == "radar" && scan != null) {
                            info(formatPoint(scan.homeLat, scan.homeLon))
                            info((if (scan.strongest == null) "No echo sample" else strongestText(scan, settings.speedUnit) + " " + strongestUnit(scan, settings.speedUnit)) + " within 15 km")
                            info("NWS · " + WarningComplication.view(this@TilePanelActivity).at(now).line)
                            scan.stormAt(now)?.let { info(it) }
                        } else if (plot != null && id != "radar") info("Graph unavailable")
                        for (item in plots) add {
                            GraphRow(item.title, "Explore · ${item.unit}", listOf(item.series)) { plot = item.id }
                        }
                        if (daily) pick("Open Today", "Full forecast") { launch("today") }
                        else if (id != "radar") pick("Forecast", "Full analysis") { launch("forecast") }
                        pick("Radar", "Open map") { launch("radar") }
                        pick("NWS alerts", "Check warnings") { launch("alerts") }
                        pick("Watch tiles", "Customize") { launch("tiles") }
                        pick("Close", "Return to watch") { finish() }
                    }
                    WeatherMenu("tile-$title", rows, ::close)
                }
            }
        }
    }
}
