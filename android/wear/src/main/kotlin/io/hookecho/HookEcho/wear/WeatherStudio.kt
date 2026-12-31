package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.wear.compose.material.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal val modelNames =
    mapOf("hrrr" to "HRRR", "hrrr15" to "HRRR 15 min", "rap" to "RAP", "nam-nest" to "NAM 3 km")
internal val fields =
    mapOf(
        *stormLayers.map { it.key to it.value.name }.toTypedArray(),
        *rainFields.toList().toTypedArray(),
        "ir" to "IR · band 13",
        "refc" to "Composite",
        "low" to "Low level",
        "lowest" to "Lowest altitude",
        "temp" to "2 m temp",
        "dew" to "2 m dewpoint",
        "cape" to "Surface CAPE",
        "pressure" to "MSLP",
        "srh" to "0–1 km SRH",
        "wind" to "10 m wind",
        "gust" to "Gust",
        "snow" to "Snow depth",
        "REF" to "Reflectivity",
        "VEL" to "Velocity",
        "SW" to "Spectrum width",
        "ZDR" to "Diff. reflectivity",
        "CC" to "Correlation",
        "PHI" to "Diff. phase",
        "KDP" to "Specific phase",
        "srv" to "Storm relative",
        "vil" to "VIL",
        "etop" to "Echo tops",
        "section" to "Cross section",
    )

internal fun MutableList<Row>.pick(name: String, info: String, action: () -> Unit) {
    add { ValueChip(name, info, action) }
}

internal fun MutableList<Row>.info(line: String) {
    add {
        Text(
            line, color = Ink.quiet, fontSize = 12.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 2.dp),
        )
    }
}

internal fun analysisRows(site: String, shortcut: MapShortcut? = null, go: (String) -> Unit) =
    buildList<Row> {
        add { ListHeader { Text("Phone analysis") } }
        if (shortcut != null)
            pick("★ " + fields.getValue(shortcut.field), shortcut.name + " · latest") {
                go("shortcut")
            }
        pick("Future radar", "Model maps") { go("models") }
        pick("Recent maps", "Offline · saved frames") { go("recent") }
        pick("Level II · $site", "Volume · gates") { go("volume") }
        pick("Rain & flood risk", "MRMS · WPC"){go("rainfall")}
        pick("GOES infrared", "NOAA · day & night") { go("goes") }
        pick("Storm analysis", "Lightning · hail · tops") { go("storm") }
        pick("MRMS", "Regional mosaic") { go("mrms") }
        pick("Soundings", "Profiles · indices") { go("profiles") }
        pick("SPC", "Outlooks · MDs · watches") { go("spc") }
    }

@Composable
internal fun WeatherMenu(
    id: String, rows: List<Row>, leave: () -> Unit, centre: Int = 1,
    /** End with a Back row. Most of these menus bring their own, naming where it leads. */
    back: Boolean = false,
    clock: String? = null,
    lift: androidx.compose.ui.unit.Dp = 0.dp,
) {
    val holder = rememberSaveableStateHolder()
    key(id) {
        SwipeToDismissBox(onDismissed = leave) { behind ->
            if (!behind) holder.SaveableStateProvider(id) { WatchList(rows, centre = centre, clock = clock, lift = lift, back = back) }
        }
    }
}

internal fun cuts(manifest: JSONObject?, field: String): List<Pair<Int, Double>> {
    val a =
        manifest?.optJSONObject("cuts")?.optJSONArray(if (field == "srv") "VEL" else field)
            ?: return emptyList()
    return (0 until a.length()).mapNotNull { i ->
        a.optJSONArray(i)
            ?.let { it.optInt(0, -1) to it.optDouble(1) }
            ?.takeIf { it.first in 0..100 && it.second.isFinite() }
    }
}

@Composable
internal fun WeatherStudio(start: View, site: String, base: Basemap, dismiss: () -> Unit, rainFirst: Boolean = false) {
    val context = LocalContext.current
    val preferences = remember {
        context.getSharedPreferences(ANALYSIS_PREFS, android.content.Context.MODE_PRIVATE)
    }
    var shortcut by remember {
        mutableStateOf(MapShortcut.parse(preferences.getString("shortcut", null)))
    }
    var stack by remember { mutableStateOf(listOf(if (rainFirst) "rainfall" else "home")) }
    val page = stack.last()
    var src by remember { mutableStateOf("hrrr") }
    var query by remember { mutableStateOf(WeatherKey(start, site, src, "refc")) }
    var payload by remember { mutableStateOf<WeatherResult?>(null) }
    var saved by remember { mutableStateOf<List<WeatherResult>?>(null) }
    var volume by remember { mutableStateOf<JSONObject?>(null) }
    var status by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableIntStateOf(0) }
    var item by remember { mutableIntStateOf(0) }
    var east by remember { mutableIntStateOf(0) }
    var north by remember { mutableIntStateOf(0) }
    fun go(next: String) {
        stack = stack + next
    }
    fun back() {
        if (stack.size == 1) return dismiss()
        stack = stack.dropLast(1)
        if (stack.last() == "volume" && query.service != "map-manifest") {
            query = WeatherKey(start, site, "l2", "REF", "map-manifest")
            payload = null
        }
    }
    fun select(key: WeatherKey, next: String) {
        query = key
        payload = null
        status = null
        go(next)
    }
    BackHandler { back() }
    val offline = "savedProfiles" in stack
    LaunchedEffect(stack, retry) {
        if (page == "savedProfiles")
            saved =
                withContext(Dispatchers.IO) {
                    savedSoundings(
                        java.io.File(context.cacheDir, "weather-v1"),
                        java.time.Instant.now().epochSecond,
                    )
                }
        if (offline) return@LaunchedEffect
        if (
            page in listOf("volume", "report", "indices") &&
                (payload == null || payload?.cached == true)
        ) {
            fetchWeather(context, query, status = { status = it }) {
                payload = it
                if (page == "volume") volume = it.body
            }
        }
    }
    val b = payload?.body
    val holder = rememberSaveableStateHolder()
    if (page in listOf("motions", "layers", "temperatures") && b != null) {
        SoundingTools(b, page, ::back)
        return
    }
    if (page == "recent") {
        RecentMaps(::back)
        return
    }
    if (page == "map") {
        WeatherMap(
            query,
            base,
            volume,
            shortcut,
            { next ->
                shortcut = next
                preferences.edit().putString("shortcut", next?.id).apply()
            },
            ::back,
        )
        return
    }
    if (page in listOf("thermal", "hodograph", "winds", "section") && b != null) {
        ProfilePlot(page, b, back = ::back)
        return
    }
    if (page == "polygon" && b != null) {
        AreaMap(
            start.copy(zoom = minOf(start.zoom, 6.0)),
            base,
            b.getJSONArray("items").getJSONObject(item),
            ::back, if (query.service == "wpc") "WPC" else "SPC",
        )
        return
    }
    val rows = mutableListOf<Row>()
    fun header(title: String) {
        rows.add { ListHeader { Text(title) } }
    }
    fun load(k: WeatherKey) = select(k, if (k.service == "map-frame") "map" else "report")
    fun radar(field: String) {
        val tilt = cuts(volume, field).firstOrNull()?.first ?: 0
        val k =
            WeatherKey(
                start,
                site,
                "l2",
                field,
                run = volume!!.getLong("run"),
                lead = tilt,
                east = east,
                north = north,
            )
        select(k, if (field == "section") "report" else "map")
    }
    if (page in listOf("report", "volume", "indices")) {
        header(
            when (page) {
                "volume" -> "$site · II"
                "indices" -> modelNames[query.source] ?: "Profile"
                else ->
                    if (query.service == "wpc") "WPC · D${query.day}"
                    else if (query.service == "spc") "SPC · D${query.day}"
                    else fields[query.field] ?: "Profile"
            }
        )
        status?.let { rows.info(it) }
        if (payload?.cached == true) rows.info("Cached · ${stamp(b!!.getLong("now"))}")
        if (!offline)
            rows.pick(
                "Refresh",
                if (b == null) "Retry phone" else "Fetched ${stamp(b.getLong("now"))}",
            ) {
                payload = null
                retry++
            }
    }
    when (page) {
        "home" -> {
            rows +=
                analysisRows(site, shortcut) {
                    if (it == "shortcut") shortcut?.let { saved -> load(saved.open(start, site)) }
                    else if (it == "goes") load(WeatherKey(start, site, "goes", "ir"))
                    else if (it == "volume")
                        select(WeatherKey(start, site, "l2", "REF", "map-manifest"), it)
                    else go(it)
                }
            rows.info(formatPoint(start.lat, start.lon))
            rows.info("Large phone downloads possible. Local times.")
        }
        "savedProfiles" ->
            rows +=
                profileHistoryRows(saved) {
                    query = it.key
                    status = null
                    payload = it
                    go("indices")
                }
        "models",
        "profiles" -> {
            header(if (page == "models") "Model maps" else "Soundings")
            if (page == "profiles")
                rows.pick("Saved profiles", "Offline · past requests") { go("savedProfiles") }
            for ((id, name) in modelNames) {
                if (page == "profiles" && id == "hrrr15") continue
                rows.pick(
                    name,
                    if (id == "hrrr15") "Simulated radar"
                    else "Select ${if (page == "models") "field" else "hour"}",
                ) {
                    src = id
                    go(if (page == "models") "fields" else "hours")
                }
            }
        }
        "hours" -> {
            header(modelNames.getValue(src))
            for (h in 0..18) rows.pick("F+${h}h", "Latest available run") {
                select(WeatherKey(start, site, src, "profile", "sounding", lead = h), "indices")
            }
        }
        "fields",
        "storm" -> {
            header("MRMS storms")
            for ((field, layer) in stormLayers) rows.pick(layer.name, layer.description) {
                load(WeatherKey(start, site, "storm", field))
            }
        }
        "mrms" -> {
            val mosaic = page == "mrms"
            header(if (mosaic) "MRMS" else modelNames.getValue(src))
            val products = mapProducts(if (mosaic) "mrms" else src)
            for (field in products) rows.pick(
                fields.getValue(field),
                when {
                    field in rainFields -> rainDescription(field)
                    mosaic -> "Observed · MRMS"
                    field == "refc" -> "Simulated radar"
                    else -> "Forecast"
                },
            ) {
                load(WeatherKey(start, site, if (mosaic) "mrms" else src, field))
            }
        }
        "volume" ->
            if (b != null) {
                rows.info("Scan ${stamp(b.getLong("run"))}")
                for (field in fields.keys) {
                    val n = cuts(b, field).size
                    if (n > 0)
                        rows.pick(
                            fields.getValue(field),
                            if (field == "srv") "Set motion" else "$field · $n tilts",
                        ) {
                            if (field == "srv") go("motion") else radar(field)
                        }
                }
                if (cuts(b, "REF").size >= 3)
                    for (field in listOf("vil", "etop", "section")) {
                        rows.pick(
                            fields.getValue(field),
                            if (field == "section") "120 km west–east" else "Derived · experimental",
                        ) {
                            radar(field)
                        }
                    }
            }
        "motion" -> {
            header("Motion · m/s")
            rows.pick("East $east", "Negative west") { go("east") }
            rows.pick("North $north", "Negative south") { go("north") }
            if (east != 0 || north != 0)
                rows.pick("Apply motion", "$east E · $north N") { radar("srv") }
        }
        "east",
        "north" -> {
            header("$page · m/s")
            for (v in listOf(0) + (1..60).flatMap { listOf(it, -it) }) rows.pick("$v m/s", page) {
                if (page == "east") east = v else north = v
                back()
            }
        }
        "rainfall" -> rows += rainfallRows(start,site,::load) { go("wpc") }
        "wpc" -> rows += wpcRows(start,site,::load)
        "spc" -> {
            header("SPC · 500 km")
            for (d in 1..3) rows.pick("Day $d", "Categorical") {
                load(WeatherKey(start, site, "spc", "cat", "spc", day = d))
            }
            for ((code, title) in
                mapOf(
                    "torn" to "Tornado",
                    "wind" to "Wind",
                    "hail" to "Hail",
                    "md" to "Discussions",
                    "watch" to "Watches",
                )) rows.pick(
                title,
                if (code in setOf("md", "watch")) "SPC bulletin" else "Day 1 probability",
            ) {
                load(WeatherKey(start, site, "spc", code, "spc"))
            }
        }
        "report" ->
            if (b != null) {
                if (query.field == "section")
                    rows.pick("Beam samples", stamp(b.getLong("valid"))) { go("section") }
                else {
                    val a = b.getJSONArray("items")
                    if (query.service == "wpc") {
                        rows.info("WPC outlook · check warnings separately")
                        rows.info(formatPoint(query.view.lat, query.view.lon))
                        if (a.length() == 0) rows.info("No nearby risk polygons returned")
                    }
                    rows.info("${a.length()} of ${b.getInt("total")} areas · 500 km")
                    for (i in 0 until a.length()) {
                        val f = a.getJSONObject(i)
                        rows.pick(
                            f.optString("title"),
                            if (f.optBoolean("inside")) "At point" else "${f.optInt("km")} km away",
                        ) {
                            item = i
                            go("detail")
                        }
                    }
                }
            }
        "detail" ->
            if (b != null) {
                val f = b.getJSONArray("items").getJSONObject(item)
                header(if (query.service == "wpc") "WPC" else "SPC")
                rows.info("Fetched ${stamp(b.getLong("now"))}")
                rows.info(f.optString("title"))
                if (f.optJSONArray("rings")?.length() ?: 0 > 0)
                    rows.pick("Show area", "Simplified outline") { go("polygon") }
                for (k in listOf("issue", "valid", "expires")) if (!f.isNull(k))
                    rows.info("$k ${WatchTime.outlook(f.optString(k))}")
                val detail = if (query.service == "wpc") localOutlook(f.optString("detail")) else f.optString("detail")
                detail.chunked(90).forEach { rows.add { Text(it) } }
            }
        "indices" ->
            if (b != null) {
                rows.info(formatPoint(query.view.lat, query.view.lon))
                rows.info("Run ${stamp(b.getLong("run"))}\nValid ${stamp(b.getLong("valid"))}")
                rows.pick("Temp · dew", "Vertical profile") { go("thermal") }
                rows.pick("Wind profile", "Height AGL") { go("winds") }
                rows.pick("Hodograph", "u / v · kt") { go("hodograph") }
                rows.pick("Storm motion", "Bunkers · custom SRH") { go("motions") }
                rows.pick("Layer shear", "0–9 km · kt") { go("layers") }
                rows.pick("Thermal levels", "Freezing · lapse rates") { go("temperatures") }
                val values = b.getJSONObject("indices")
                for ((code, label) in
                    mapOf(
                        "sb" to "SBCAPE J/kg",
                        "ml" to "MLCAPE J/kg",
                        "mu" to "MUCAPE J/kg",
                        "cin" to "SBCIN J/kg",
                        "lcl" to "LCL m AGL",
                        "shear" to "0–6 km kt",
                        "srh1" to "SRH 1 km m²/s²",
                        "srh3" to "SRH 3 km m²/s²",
                        "stp" to "Fixed STP",
                        "scp" to "Fixed SCP",
                        "pwat" to "PW mm",
                        "dcape" to "DCAPE J/kg",
                        "lapse" to "0–3 km °C/km",
                    )) rows.info("$label\n${decimal(values.optDouble(code))}")
            }
    }
    rows.pick("Back", if (stack.size == 1) "Exit analysis" else "Previous screen", ::back)
    holder.SaveableStateProvider(stack.joinToString("/")) { WeatherMenu(page, rows, ::back) }
}
