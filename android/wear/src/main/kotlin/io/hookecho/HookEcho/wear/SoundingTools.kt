package io.hookecho.HookEcho.wear

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.ListHeader
import androidx.wear.compose.material.Text
import io.hookecho.HookEcho.PointLink
import java.io.File
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.roundToInt
import org.json.JSONObject

private val profileDate =
    DateTimeFormatter.ofPattern("MMM d HH:mm'Z'", Locale.US).withZone(ZoneOffset.UTC)

internal fun savedSoundings(dir: File, now: Long): List<WeatherResult> =
    dir.listFiles()
        ?.filter { it.name.length == 64 && it.length() in 1..PointLink.LIMIT.toLong() }
        ?.sortedByDescending { it.lastModified() }
        ?.take(40)
        .orEmpty()
        .mapNotNull { file ->
            runCatching {
                    val b = JSONObject(file.readText())
                    require(b.optString("field") == "profile" && b.has("levels"))
                    val zoom = b.getDouble("_watchZoom")
                    require(zoom in MapMath.MIN_ZOOM..MapMath.MAX_ZOOM)
                    val k =
                        WeatherKey(
                            View(b.getDouble("lat"), b.getDouble("lon"), zoom),
                            b.getString("site"),
                            b.getString("source"),
                            "profile",
                            "sounding",
                            lead = b.getInt("lead"),
                        )
                    require(
                        PointLink.valid(k.request(), k.service) &&
                            k.matches(b, now) &&
                            digest(k.toString().toByteArray()) == file.name
                    )
                    WeatherResult(k, b, true)
                }
                .getOrNull()
        }
        .sortedByDescending { it.body.getLong("now") }

internal fun profileHistoryRows(items: List<WeatherResult>?, open: (WeatherResult) -> Unit) =
    buildList<Row> {
        add { ListHeader { Text("Saved profiles") } }
        if (items == null) info("Reading cache…")
        else if (items.isEmpty()) info("No saved soundings. Open a model profile first.")
        else
            for (item in items) {
                val k = item.key
                val date = profileDate.format(Instant.ofEpochSecond(item.body.getLong("valid")))
                savedRow(
                    "${modelNames[k.source]} F+${k.lead}h",
                    date,
                    formatPoint(k.view.lat, k.view.lon),
                ) {
                    open(item)
                }
            }
        info("Offline · valid times in UTC")
    }

internal val hodoColors =
    listOf(
        Color(0xffeb5050),
        Color(0xff5ac85a),
        Color(0xffebc83c),
        Color(0xff5abeeb),
        Color(0xffadb3ce),
    )

internal fun bandColor(z: Double) =
    hodoColors[
        when {
            z < 1000 -> 0
            z < 3000 -> 1
            z < 6000 -> 2
            z < 9000 -> 3
            else -> 4
        }]

private fun MutableList<Row>.reading(label: String, value: String, tint: Color = Color.White) {
    add {
        Column(Modifier.fillMaxWidth(.85f).padding(vertical = 3.dp)) {
            Text(label, fontSize = 11.sp, color = Color(0xffa9d7e9))
            Text(value, fontSize = 14.sp, color = tint)
        }
    }
}

internal fun layerRows(profile: SoundingAnalysis) =
    buildList<Row> {
        add { ListHeader { Text("Bulk shear") } }
        val bounds = listOf(0, 1000, 3000, 6000, 9000)
        for ((i, layer) in bounds.zipWithNext().withIndex()) {
            val (lo, hi) = layer
            val s = profile.shear(lo, hi)
            reading(
                "${lo/1000}–${hi/1000} km AGL",
                s?.let { "${decimal(it*1.943844)} kt" } ?: "—",
                hodoColors[i],
            )
        }
        for (z in listOf(3000, 6000, 9000)) reading(
            "0–${z/1000} km AGL",
            profile.shear(0, z)?.let { "${decimal(it*1.943844)} kt" } ?: "—",
        )
        info("Vector wind change. Colours match the hodograph. Grey above 9 km.")
    }

internal fun temperatureRows(profile: SoundingAnalysis) =
    buildList<Row> {
        add { ListHeader { Text("Thermal levels") } }
        for (t in listOf(0, -10, -20, -30)) {
            val z = profile.isotherm(t.toDouble())
            reading(
                if (t == 0) "Freezing · 0°C" else "$t°C",
                when (z) {
                    null -> "—"
                    0.0 -> "At surface"
                    else -> "${z.roundToInt()} m AGL"
                },
            )
        }
        val freezing = profile.crossings(0.0)
        if (freezing.size > 1)
            reading(
                "All cooling crossings · m",
                freezing.joinToString(" · ") { it.roundToInt().toString() },
            )
        info(
            "Highest cooling crossing above ground. Surface means the whole sampled profile is at or below that temperature."
        )
        for ((label, v) in
            listOf(
                "0–1 km" to profile.lapse(0, 1000),
                "0–3 km" to profile.lapse(0, 3000),
                "3–6 km" to profile.lapse(3000, 6000),
                "700–500 hPa" to profile.midLapse(),
            )) reading("$label lapse rate", v?.let { "${decimal(it)} °C/km" } ?: "—")
    }

internal fun motionRows(profile: SoundingAnalysis, choose: (String) -> Unit) =
    buildList<Row> {
        add { ListHeader { Text("Motion") } }
        val m = profile.movers
        if (m != null) {
            pick("Bunkers right", m.right.label) { choose("Right mover") }
            pick("Bunkers left", m.left.label) { choose("Left mover") }
            pick("Mean wind", m.mean.label) { choose("Mean wind") }
        } else info("Bunkers unavailable · check 0–6 km wind coverage and shear.")
        pick("Custom motion", "Heading · speed") { choose("Custom") }
        info(
            "Model estimates. Bearings show where storms move, clockwise from true north. The cyan marker shows the chosen motion."
        )
    }

@Composable
internal fun SoundingTools(b: JSONObject, initial: String, back: () -> Unit) {
    val profile = remember(b) { SoundingAnalysis.read(b) }
    var pages by remember(b) { mutableStateOf(listOf(initial)) }
    val page = pages.last()
    var scenario by remember(b) { mutableStateOf("Custom") }
    val start = profile.movers?.right
    var heading by remember(b) { mutableIntStateOf((((start?.bearing ?: 0) + 2) / 5 * 5) % 360) }
    var speed by
        remember(b) {
            mutableIntStateOf(((start?.speed ?: 0.0) * 1.943844).roundToInt().coerceIn(0, 120))
        }
    fun go(name: String) {
        pages = pages + name
    }
    fun leave() {
        if (pages.size == 1) back() else pages = pages.dropLast(1)
    }
    BackHandler { leave() }
    val holder = rememberSaveableStateHolder()
    val vector =
        when (scenario) {
            "Right mover" -> profile.movers?.right
            "Left mover" -> profile.movers?.left
            "Mean wind" -> profile.movers?.mean
            else -> StormVector.towards(heading, speed)
        }
    if (page == "plot") {
        ProfilePlot("hodograph", b, vector, ::leave)
        return
    }
    val rows = mutableListOf<Row>()
    var centre = 1
    when (page) {
        "layers" -> rows += layerRows(profile)
        "temperatures" -> rows += temperatureRows(profile)
        "motions" ->
            rows +=
                motionRows(profile) {
                    scenario = it
                    go("scenario")
                }
        "heading",
        "speed" -> {
            val direction = page == "heading"
            rows.add { ListHeader { Text(if (direction) "To · true" else "Speed") } }
            centre = 1 + if (direction) heading / 5 else speed
            for (value in if (direction) 0..355 step 5 else 0..120) {
                rows.pick(
                    if (direction) "$value°" else "$value kt",
                    if (direction) "Toward" else "Storm speed",
                ) {
                    if (direction) heading = value else speed = value
                    leave()
                }
            }
        }
        "scenario" ->
            if (vector != null) {
                rows.add { ListHeader { Text(scenario) } }
                if (scenario == "Custom") {
                    rows.pick("To $heading°", "True bearing") { go("heading") }
                    rows.pick("Speed", "$speed kt") { go("speed") }
                }
                rows.pick("Hodograph", vector.label) { go("plot") }
                rows.reading("East / north · m/s", "${decimal(vector.u)} / ${decimal(vector.v)}")
                val values =
                    remember(b, vector) {
                        scenarioIndices(profile, vector, b.getJSONObject("indices"))
                    }
                for ((label, value) in values) rows.reading(
                    label + (if (label.startsWith("SRH")) " · m²/s²" else ""),
                    value?.let { String.format(Locale.US, "%.2f", it) } ?: "—",
                )
                rows.info(
                    "Scenario only. The main indices retain the phone’s Bunkers right motion. Composites are diagnostics, not probabilities."
                )
            }
    }
    rows.info("Valid ${profileDate.format(Instant.ofEpochSecond(b.getLong("valid")))}")
    rows.pick("Back", "Previous screen", ::leave)
    val route = pages.joinToString("/")
    holder.SaveableStateProvider(route) { WeatherMenu(page, rows, ::leave, centre) }
}
