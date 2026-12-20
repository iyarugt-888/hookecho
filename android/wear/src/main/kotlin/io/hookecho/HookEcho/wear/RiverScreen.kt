package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import java.io.File
import java.time.Instant
import kotlinx.coroutines.*
import org.json.JSONObject

@Composable
internal fun <T> riverLoad(
    url: String,
    refresh: Int,
    ttl: Long,
    delayMs: Long = 0,
    parse: (JSONObject) -> T,
): Pair<RiverReply<T>?, String?> {
    val ctx = LocalContext.current
    var reply by remember(url, refresh) { mutableStateOf<RiverReply<T>?>(null) }
    var label by remember(url, refresh) { mutableStateOf<String?>("Loading NOAA…") }
    LaunchedEffect(url, refresh) {
        delay(delayMs)
        try {
            val result = riverFetch(File(ctx.cacheDir, "rivers-v1"), url, ttl, refresh != 0, parse)
            reply = result
            label = if (result.offline) "Saved · refresh failed" else null
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            label =
                when (e.message) {
                    "too large" -> "Too large for watch"
                    "HTTP 429" -> "NOAA busy · try later"
                    else -> "NOAA unavailable"
                }
        }
    }
    return reply to label
}

internal fun MutableList<Row>.riverHeader(title: String) {
    add { ListHeader { Text(title) } }
}

private fun MutableList<Row>.note(text: String) {
    text.chunked(90).forEach { part ->
        add {
            Text(
                part,
                fontSize = 12.sp,
                modifier = Modifier.fillMaxWidth(.86f).padding(vertical = 3.dp),
            )
        }
    }
}

internal fun gaugeRows(list: List<Gauge>, origin: View, now: Long, choose: (Gauge) -> Unit) =
    buildList<Row> {
        if (list.isEmpty()) note("No gauges in this area. Move the radar cursor and try again.")
        for (g in list) add {
            CrownChip(
                onClick = { choose(g) },
                label = { Text("${g.lid} · ${feet(g.stage)}", fontSize = 13.sp) },
                secondaryLabel = {
                    Column {
                        Text(g.name, fontSize = 11.sp, maxLines = 2)
                        Text(
                            "${g.label(now)} · ${measure(origin,g.point).km.toInt()} km",
                            fontSize = 11.sp,
                            color =
                                when (g.label(now)) {
                                    "major" -> Color(0xffff8eff)
                                    "moderate" -> Color(0xffff7373)
                                    "minor" -> Color(0xffffa458)
                                    "action" -> Color(0xffffd15a)
                                    else -> Color(0xffabe0ff)
                                },
                        )
                    }
                },
                colors = androidx.wear.compose.material.ChipDefaults.secondaryChipColors(),
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }

internal fun gaugeDetails(d: GaugeInfo, now: Long, go: (String) -> Unit, show: () -> Unit) =
    buildList<Row> {
        val g = d.gauge
        if (!d.active) note("Gauge out of service")
        add {
            Column(Modifier.fillMaxWidth(.84f).padding(vertical = 3.dp)) {
                Text("Obs ${feet(g.stage)}", fontSize = 14.sp, color = Color(0xff5ddfff))
                Text("${g.label(now)} · ${riverDate(g.time)}", fontSize = 11.sp)
                if (g.forecast != null) {
                    val label =
                        if (g.valid != null && g.valid < now) "Past forecast" else "Forecast"
                    Text("$label ${feet(g.forecast)}", fontSize = 13.sp, color = Color(0xffffb54c))
                    Text("Valid ${riverDate(g.valid)}", fontSize = 11.sp)
                }
            }
        }
        pick("Hydrograph", "Stage · flow · forecast") { go("History") }
        pick("Flood map", "NOAA CatFIM stages") { go("Stages") }
        pick("Rain at gauge", "MRMS · WPC outlook") { go("Rain") }
        if (d.crests.isNotEmpty()) pick("Past crests", "${d.crests.size} recorded") { go("Crests") }
        if (d.impacts.isNotEmpty()) pick("Impacts", "By gauge height") { go("Impacts") }
        note(g.name)
        for ((z, name) in d.levels) note("$name · ${feet(z)}")
        pick("Radar here", formatPoint(g.point.lat, g.point.lon), show)
    }

@Composable
internal fun RiverScreen(
    origin: View,
    base: Basemap,
    now: Instant,
    show: (Double, Double) -> Unit,
    dismiss: () -> Unit,
    site: String,
    publish: (List<Gauge>) -> Unit = {},
) {
    var stack by remember { mutableStateOf(listOf("Gauges")) }
    val page = stack.last()
    val context = LocalContext.current
    var pins by remember { mutableStateOf(GaugePins.load(context)) }
    var selected by remember { mutableStateOf("") }
    fun select(id: String) {
        selected = id
        stack = stack + "Detail"
    }
    var info by remember { mutableStateOf<GaugeInfo?>(null) }
    var levels by remember { mutableStateOf(emptyList<FloodLevel>()) }
    var index by remember { mutableIntStateOf(0) }
    var hours by remember { mutableIntStateOf(24) }
    var plot by remember { mutableStateOf<List<ChartSeries>?>(null) }
    var flow by remember { mutableStateOf(false) }
    val holder = rememberSaveableStateHolder()
    fun go(name: String) {
        stack = stack + name
    }
    fun back() {
        when {
            plot != null -> plot = null
            stack.size > 1 -> stack = stack.dropLast(1)
            else -> dismiss()
        }
    }
    BackHandler { back() }
    val id = selected
    val chart = plot
    if (chart != null) {
        ChartScreen(
            id,
            if (flow) "Flow · cfs" else "Stage · ft",
            chart,
            if (flow) "cfs" else "ft",
            if (flow) 0 else 2,
            now.epochSecond,
            null,
            ::back,
        )
        return
    }
    if (page == "Rain") {
        val point = requireNotNull(info).gauge.point
        WeatherStudio(point.copy(zoom = 8.0), site, base, ::back, rainFirst = true)
        return
    }
    if (page == "Map") {
        FloodMap(requireNotNull(info), levels, index, base, { index = it }, ::back)
        return
    }
    val route = if (page == "Gauges") page else "$id-$page"
    key(route) {
        var refresh by remember { mutableIntStateOf(0) }
        val rows = mutableListOf<Row>()
        rows.riverHeader(
            when (page) {
                "Gauges" -> "NWS · Gauges"
                "Detail" -> id
                else -> page
            }
        )
        fun footer(result: RiverReply<*>?, label: String?) {
            if (result != null) rows.note("NOAA · fetched ${riverDate(result.fetched)}")
            if (label != null)
                rows.add(1, { Text(label, fontSize = 12.sp, color = Color(0xffffce70)) })
            if (label != "Loading NOAA…") rows.pick("Refresh", "From NOAA") { refresh++ }
        }
        when (page) {
            "Gauges" -> {
                val (result, msg) =
                    riverLoad(nearbyUrl(origin), refresh, 300) { gauges(it, origin) }
                LaunchedEffect(result) {
                    result?.let { reply ->
                        publish(reply.value)
                        reply.value.firstOrNull { it.lid == pins.firstOrNull() }?.let { GaugePins.update(context, it) }
                    }
                }
                pins.forEachIndexed { i, lid ->
                    rows.pick("★ $lid", if (i == 0) "Watch face gauge" else "Saved gauge") {
                        info = null
                        select(lid)
                    }
                }
                if (result != null)
                    rows +=
                        gaugeRows(result.value, origin, now.epochSecond) {
                            info = null
                            select(it.lid)
                        }
                rows.note("Near ${formatPoint(origin.lat,origin.lon)} · nearest 80 within ±0.5°")
                footer(result, msg)
            }
            "Detail" -> {
                val pinned = id in pins
                if (pinned || pins.size < 8) rows.pick(if (pinned) "Unpin $id" else "Pin $id",
                    if (pins.isEmpty()) "Use on watch face" else "Saved gauges · ${pins.size}/8") {
                    pins = if (pinned) pins - id else pins + id
                    GaugePins.save(context, pins)
                }
                if (pinned && pins.first() != id) rows.pick("Use on face", "Move $id to first") {
                    pins = listOf(id) + (pins - id)
                    GaugePins.save(context, pins)
                }
                val (result, msg) = riverLoad("$NWPS/$id", refresh, 300) { gaugeInfo(it, id) }
                if (result != null) {
                    val d = result.value
                    LaunchedEffect(result, pins) { GaugePins.update(context, d.gauge) }
                    rows +=
                        gaugeDetails(
                            d,
                            now.epochSecond,
                            {
                                info = d
                                go(it)
                            },
                            { show(d.gauge.point.lat, d.gauge.point.lon) },
                        )
                    if (id.length <= 8) {
                        val scope = rememberCoroutineScope()
                        var sending by remember { mutableStateOf(false) }
                        var sent by remember { mutableStateOf<String?>(null) }
                        if (!sending) rows.pick("Send gauge", "Review on phone · $id") {
                            sending = true
                            scope.launch {
                                val point = d.gauge.point
                                sent = sendOffer(context, io.hookecho.HookEcho.RadarOffer(
                                    site, point.lat, point.lon, point.zoom, "REF", 0, 0,
                                    System.currentTimeMillis(), id))
                                sending = false
                            }
                        }
                        if (sending) rows.note("Sending…") else sent?.let { rows.note(it) }
                    }
                } else if (msg != "Loading NOAA…") {
                    rows.pick("Hydrograph", "Stage · flow") { go("History") }
                }
                footer(result, msg)
            }
            "History" -> {
                val (result, msg) = riverLoad("$NWPS/$id/stageflow", refresh, 600, parse = ::hydro)
                if (result != null) {
                    val h = result.value
                    val available =
                        remember(h, hours) {
                            listOf(false, true).associateWith { h.lines(it, hours) }
                        }
                    val label = if (hours == 24) "24 hours" else "${hours/24} days"
                    rows.pick("Lookback", label) {
                        hours =
                            when (hours) {
                                24 -> 168
                                168 -> 720
                                else -> 24
                            }
                    }
                    for ((isFlow, lines) in available) if (lines.isNotEmpty())
                        rows.pick(
                            if (isFlow) "Flow · cfs" else "Stage · ft",
                            lines.joinToString(" + ") { it.label },
                        ) {
                            plot = lines
                            flow = isFlow
                        }
                    val peak =
                        h.obs
                            .filter {
                                it.at >= (h.obs.lastOrNull()?.at ?: 0) - hours * 3600L &&
                                    it.stage != null
                            }
                            .maxByOrNull { it.stage!! }
                    if (peak != null)
                        rows.note("Observed high · ${feet(peak.stage)}\n${riverDate(peak.at)}")
                    h.stageChange(now.epochSecond)?.let { change ->
                        val trend = when {
                            change >= .01 -> "Rising"
                            change <= -.01 -> "Falling"
                            else -> "Steady"
                        }
                        rows.note("$trend · ${feet(kotlin.math.abs(change))} in ~3 h")
                    }
                    val highest = h.fc.filter { it.stage != null && it.at >= now.epochSecond }.maxByOrNull { it.stage!! }
                    if (highest != null)
                        rows.note(
                            "Forecast high · ${feet(highest.stage)}\n${riverDate(highest.at)}" +
                                if (h.issued != null && now.epochSecond - h.issued in 0..43200)
                                    " · in ${(highest.at - now.epochSecond + 3599)/3600} h" else " · check issue time"
                        )
                    if (h.obs.isNotEmpty())
                        rows.note("Last observation\n${riverDate(h.obs.last().at)}")
                    if (h.fc.isNotEmpty()) rows.note("Forecast issued\n${riverDate(h.issued)}")
                    if (available.values.all { it.isEmpty() }) rows.note("No usable readings")
                    rows.note("Lookback ends at the last observation. Charts use local time.")
                }
                footer(result, msg)
            }
            "Crests" -> for ((z, date) in info!!.crests) rows.note("${feet(z)} · $date")
            "Impacts" ->
                for ((z, text) in info!!.impacts) {
                    rows.info(feet(z))
                    rows.note(text)
                }
            "Stages" -> {
                val (result, msg) =
                    riverLoad(libraryUrl(id), refresh, 86400) { floodLevels(it, id) }
                if (result != null) {
                    val list = result.value
                    rows.note(
                        if (list.isEmpty()) "No published CatFIM maps for $id."
                        else "Model scenarios by gauge height. Shading shows estimated extent only."
                    )
                    for ((i, level) in list.withIndex()) rows.pick(
                        feet(level.height),
                        level.name.ifBlank { "Scenario" },
                    ) {
                        levels = list
                        index = i
                        go("Map")
                    }
                }
                footer(result, msg)
            }
        }
        rows.pick("Back", if (stack.size > 1) stack[stack.lastIndex - 1] else "Exit gauges", ::back)
        holder.SaveableStateProvider(route) { WeatherMenu(route, rows, ::back) }
    }
}
