package io.hookecho.HookEcho.wear

import android.content.Context
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.Wearable
import io.hookecho.HookEcho.RadarOffer
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal val defaultWheel = listOf(MapAction.Reading, MapAction.Switch, MapAction.Products,
    MapAction.Layers, MapAction.Today, MapAction.Storms, MapAction.Alerts, MapAction.Settings)

internal val wheelGroups = mapOf(
    MapAction.Navigate to listOf(MapAction.Zoom, MapAction.PanX, MapAction.PanY, MapAction.Centre,
        MapAction.Reading, MapAction.Home, MapAction.NearestRadar, MapAction.Places),
    MapAction.RadarTools to listOf(MapAction.Health, MapAction.Switch, MapAction.Previous, MapAction.Products, MapAction.Tilt,
        MapAction.Sites, MapAction.Frames, MapAction.Loop, MapAction.Archive, MapAction.Earlier,
        MapAction.Later, MapAction.Live),
    MapAction.Analysis to listOf(MapAction.Layers, MapAction.Storms, MapAction.Cells, MapAction.Alerts,
        MapAction.Today, MapAction.Forecast, MapAction.Observations, MapAction.Rivers, MapAction.Weather,
        MapAction.OpenOnPhone, MapAction.Dashboard, MapAction.Settings),
)
internal fun wheelPins(text: String?) = text?.split(',')?.mapNotNull { name ->
    wheelGroups.values.flatten().firstOrNull { it.name == name }
}?.distinct()?.take(8)?.ifEmpty { defaultWheel } ?: defaultWheel

internal fun wheelMenu(s: WatchSettings, group: MapAction? = null): List<MapAction> {
    val available = mapMenuOptions(s.archive != null)
    val actions = wheelGroups[group] ?: (wheelPins(s.wheel) + wheelGroups.keys +
        listOf(MapAction.PhoneView, MapAction.EditWheel))
    return actions.filter { it in available && (it != MapAction.Tilt || s.product.tilted) } +
        if (group == null) MapAction.Close else MapAction.Quick
}

internal fun wheelRows(s: WatchSettings, update: (WatchSettings) -> Unit) = buildList<Row> {
    val pins = wheelPins(s.wheel)
    add { ListHeader { Text("Quick menu · ${pins.size}/8") } }
    pick("Reset favorites", "Restore defaults") { update(s.copy(wheel = null)) }
    info("Remove then add to move a command to the end. Keep at least one.")
    wheelGroups.values.flatten().forEach { action ->
        val i = pins.indexOf(action)
        pick(action.label, when {
            i >= 0 -> "★ ${i+1} · " + if (pins.size == 1) "Last favorite" else "Remove"
            pins.size == 8 -> "Full · remove one first"
            else -> "Add to quick menu"
        }) {
            val next = if (i >= 0) pins - action else pins + action
            if (next.size in 1..8) update(s.copy(wheel = next.joinToString(",") { it.name }))
        }
    }
}

internal fun watchStatus(c: Context, node: String): String {
    val settings = WatchSettings.load(c)
    val cfg = TodayStore.config(c)?.takeIf { it.phone == node && it.minutes > 0 }
    val point = cfg?.point
    val daily = point?.let { TodayStore.read(c, it) }
    return listOf(
        "Radar · " + settings.site.ifBlank { "Nearest" } + " · " + settings.code,
        "Today · " + (cfg?.minutes?.takeIf { it > 0 }?.let { "every $it min" } ?: "manual"),
        daily?.let { "Last fetch · " + stamp(it.fetched) } ?: "No cached Today forecast",
        "HRRR · " + everyLabel(settings.forecastEveryH),
        daily?.let {
            val now = System.currentTimeMillis() / 1000
            val hour = it.window(now, 1).firstOrNull()?.takeIf { h -> h.at <= now }
            val observed = it.current(now)
            val conditions = if (observed?.c != null) it.station + " · " +
                settings.degrees(observed.c * 1.8 + 32) + " · " + stamp(observed.at)
                else "Station unavailable"
            val outlook = if (it.fresh(now) && hour != null)
                "Hourly · ${settings.degrees(hour.f)} · precip ${hour.chance}\n" +
                    "12 h · " + it.window(now, 12).rainSummary(settings.rainThreshold)
                else "No fresh hourly forecast"
            "Watch time · ${formatPoint(it.point.lat,it.point.lon)}\n$conditions\n$outlook"
        } ?: ""

    ).joinToString("\n")
}

internal fun RadarOffer.watchProduct() = Product.values().firstOrNull { it.short == product }

internal suspend fun sendOffer(c: Context, offer: RadarOffer) = withContext(Dispatchers.IO) {
    runCatching {
        val nodes = Tasks.await(Wearable.getNodeClient(c).connectedNodes, 5, TimeUnit.SECONDS)
        val node = nodes.singleOrNull() ?: return@runCatching if (nodes.isEmpty()) "Phone offline" else "Connect one phone"
        val result = Tasks.await(Wearable.getMessageClient(c).sendRequest(node.id, RadarOffer.PATH,
            offer.json().toByteArray()), 10, TimeUnit.SECONDS).decodeToString()
        if (result == "ready") "Review in Connected watch on phone" else "Declined · check app versions"
    }.getOrDefault("No reply · check phone or update")
}

@Composable
internal fun PhoneViewScreen(out: RadarOffer, canRestore: Boolean, restore: () -> Unit,
    apply: (RadarOffer) -> Unit, back: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf<String?>(null) }
    var incoming by remember { mutableStateOf(RadarOffer.parse(RadarOffer.prefs(context).getString("incoming", null))) }
    val rows = buildList<Row> {
        add { ListHeader { Text("Phone view") } }
        val r = incoming
        if (r != null) {
            val product = r.watchProduct()
            info("Phone · ${r.site} ${r.product} · " + if (r.archive == 0L) "Live" else stamp(r.archive))
            info(formatPoint(r.lat,r.lon))
            pick(if (product != null) "Open ${r.product}" else "Location only",
                if (product != null) "Lowest tilt · watch zoom" else "Keep watch product") {
                if (RadarOffer.parse(r.json()) == null) {
                    incoming = null
                    status = "Expired · resend"
                } else apply(r)
            }
        }
        if (canRestore) pick("Previous view", "Restore watch radar") { restore() }
        pick("Check incoming", "Offers last 10 minutes") {
            incoming = RadarOffer.parse(RadarOffer.prefs(context).getString("incoming", null))
            status = if (incoming == null) "No recent offer" else null
        }
        if (busy) info("Contacting phone…")
        else pick("Send to phone", "${out.site} · ${out.product}") {
            busy = true
            scope.launch {
                status = sendOffer(context, out.copy(sent = System.currentTimeMillis()))
                busy = false
            }
        }
        info(formatPoint(out.lat,out.lon) + " · " + if (out.archive == 0L) "Live" else stamp(out.archive))
        if (out.product !in RadarOffer.moments) info("Phone keeps its own product")
        status?.let { info(it) }
        if (status == "No reply · check phone or update" || status == "Declined · check app versions") {
            pick("Legacy open", "Apply directly on phone") {
                Relay.openOnPhone(context, out.link()) { n ->
                    status = if (n == 1) "Sent to phone" else "Check phone connection"
                }
            }
        }
        pick("Back", "Radar", back)
    }
    WeatherMenu("phone-view", rows, back)
}

internal fun radarHealth(scan: java.time.Instant?, now: java.time.Instant, archive: Boolean,
    cached: Boolean, count: Int, expected: Int) = when {
    scan == null || count == 0 -> "No scan"
    archive -> "Archive"
    scan > now.plusSeconds(60) -> "Check clock"
    cached -> "Cached"
    scan < now.minusSeconds(900) -> "Delayed"
    count < expected -> "Partial"
    else -> "Live"
}
