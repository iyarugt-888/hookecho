package io.hookecho.HookEcho.wear

import android.os.Bundle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.time.Instant

class RuleEditor : CrownActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { HookTheme(WatchSettings.load(this).look()) { Rules(this) } }
    }
}

private fun Double.pretty() = toString().removeSuffix(".0")

private fun String.outputLabel(): String =
    if (startsWith("@field:")) ruleMetrics[removePrefix("@field:")]?.label ?: "Unavailable" else this

internal fun ruleRows(index: Int, rule: WeatherRule, sample: FaceReading?, unit: String, page: (String) -> Unit) =
    buildList<Row> {
        add { ListHeader { Text(RuleStore.name(index)) } }
        pick(sample?.short ?: "Reading…", rule.title + " · Preview") { page("Preview") }
        pick("Reading", rule.metric.label + " " + unit) { page("Source") }
        if (rule.metric.hourly) pick("When", rule.window.label) { page("When") }
        pick("If", rule.test.label + if (rule.test == RuleTest.Always) "" else " ${rule.limit.pretty()} $unit") {
            page("Condition")
        }
        if (rule.test != RuleTest.Always) pick("Threshold", "${rule.limit.pretty()} $unit") { page("Threshold") }
        pick(if (rule.test == RuleTest.Always) "Show" else "Then", rule.yes.outputLabel()) { page("Then") }
        if (rule.test != RuleTest.Always) pick("Otherwise", rule.no.outputLabel()) { page("Otherwise") }
        pick("Short title", rule.title) { page("Title") }
        pick("Decimals", rule.digits.toString()) { page("Decimals") }
        pick("Tap opens", ruleTaps.getValue(rule.tap)) { page("Tap") }
        pick("Presets", "Replace draft") { page("Presets") }
        if (rule.valid()) pick("Save rule", RuleStore.name(index)) { page("Save") }
        else info("Choose a cached HRRR product to set a threshold, or choose Always.")
        pick("Cancel", "Discard changes") { page("Cancel") }
        pick("Clear slot", "Remove rule…") { page("Clear") }
    }

@Composable
private fun Rules(c: RuleEditor) {
    var index by rememberSaveable { mutableIntStateOf(0) }
    var page by rememberSaveable { mutableStateOf("Slots") }
    var draft by rememberSaveable { mutableStateOf(WeatherRule().json()) }
    var source by rememberSaveable { mutableStateOf(RuleSource.Today) }
    var edit by rememberSaveable { mutableStateOf("") }
    val rule = remember(draft) { WeatherRule.parse(draft) ?: WeatherRule() }
    val settings = remember { WatchSettings.load(c) }
    var clock by remember { mutableLongStateOf(Instant.now().epochSecond) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(60000 - System.currentTimeMillis() % 60000)
            clock = Instant.now().epochSecond
        }
    }
    val data by produceState<RuleData?>(null, rule.metric.source, index, clock, page == "Slots") {
        value = null
        if (page != "Slots") value = withContext(Dispatchers.IO) { RuleData.read(c, rule.metric.source) }
    }
    val unit = data?.line(rule)?.unit ?: rule.metric.unit
    val sample = remember(rule, data, clock) { data?.evaluate(rule, clock)?.first()?.reading }
    fun go(next: String) {
        CrownBus.quiet()
        page = next
    }
    fun change(next: WeatherRule) {
        if (!next.valid()) return
        draft = next.json()
        go("Edit")
    }
    fun back() {
        when (page) {
            "Slots" -> c.finish()
            "Edit" -> go("Slots")
            "Field" -> go("Source")
            "Other reading" -> go(edit)
            "Input" -> go(if (edit == "Title") "Edit" else edit)
            else -> go("Edit")
        }
    }
    BackHandler { back() }
    if (settings.pinchDouble != PinchAction.Off || settings.pinchTriple != PinchAction.Off)
        PinchNavigation("rules-$page", settings, false) {
            c.startActivity(android.content.Intent(c, MapActivity::class.java).putExtra(MapActivity.EXTRA_SCREEN,
                when (it) { PinchAction.Today -> "today"; PinchAction.Layers -> "layers"; else -> "radar" }))
        }
    fun navigate(next: String) {
        when (next) {
            "Save" -> {
                RuleStore.write(c, index, rule)
                go("Slots")
            }
            "Cancel" -> go("Slots")
            "Title" -> { edit = "Title"; go("Input") }
            else -> go(next)
        }
    }
    if (page == "Input") {
        val start = when (edit) {
            "Title" -> rule.title
            "Threshold" -> rule.limit.pretty()
            "Then" -> rule.yes.outputLabel()
            else -> rule.no.outputLabel()
        }
        RuleInput(edit, start, ::back) { value ->
            change(when (edit) {
                "Title" -> rule.copy(title = value)
                "Then" -> rule.copy(yes = value)
                "Threshold" -> rule.copy(limit = value.replace(',', '.').toDouble())
                else -> rule.copy(no = value)
            })
        }
        return
    }
    val rows = buildList<Row> {
        if (page != "Edit") add { ListHeader { Text(if (page == "Slots") "Face rules" else page) } }
        when (page) {
            "Slots" -> {
                for (i in RuleStore.providers.indices) {
                    val saved = RuleStore.read(c, i)
                    pick(RuleStore.name(i), saved?.let { "${it.title} · ${it.metric.label}" } ?: "Create a rule") {
                        index = i
                        draft = (saved ?: WeatherRule()).json()
                        go("Edit")
                    }
                }
                info("In the watch face editor choose HookEcho · Custom A, B, C or D. Each letter shares its rule across faces.")
                info("Display only. No notifications. Stale or missing readings never trigger a condition.")
            }
            "Edit" -> addAll(ruleRows(index, rule, sample, unit, ::navigate))
            "Source" -> for (s in RuleSource.entries) pick(s.label, when (s) {
                RuleSource.Today -> "Today location"
                RuleSource.Station -> "Today station"
                RuleSource.Radar -> "Local scan"
                RuleSource.Model -> "HRRR tile point"
                RuleSource.River -> "First pinned gauge"
            }) { source = s; go("Field") }
            "Field" -> {
                val pin = if (source == RuleSource.River) GaugePins.load(c).firstOrNull() else null
                if (source == RuleSource.River && pin == null) info("Pin a gauge in Rivers first.")
                else for (m in ruleMetrics.values.filter { it.source == source }) pick(m.label, pin ?: m.unit.ifEmpty { "HRRR tile" }) {
                    if (m == rule.metric && pin == null) go("Edit")
                    else change(WeatherRule(m.id, pin?.take(7) ?: m.label.take(7).trim(),
                        digits = if (m.id in listOf("trend", "stage")) 1 else 0, gauge = pin.orEmpty()))
                }
                if (source == RuleSource.Model) info("Enable products under Watch tiles. Only downloaded HRRR lines can be evaluated.")
            }
            "When" -> for (w in RuleWindow.entries) pick(w.label, if (w.count > 1) "Includes this hour" else "Valid hour") { change(rule.copy(window = w)) }
            "Condition" -> {
                for (test in RuleTest.entries) {
                    if (test != RuleTest.Always && unit.isBlank()) continue
                    pick(when (test) {
                        RuleTest.Always -> "Always"
                        RuleTest.AtLeast -> "At least"
                        RuleTest.AtMost -> "At most"
                        RuleTest.Above -> "Above"
                        RuleTest.Below -> "Below"
                    }, test.label) {
                        change(rule.copy(test = test, modelUnit = if (rule.metric.source == RuleSource.Model) unit else ""))
                        if (test != RuleTest.Always) go("Threshold")
                    }
                }
                if (unit.isBlank()) info("Load this HRRR graph first to confirm its units.")
            }
            "Threshold" -> {
                pick("Enter number", "${rule.limit.pretty()} $unit") { edit = page; go("Input") }
                for (step in listOf(1.0, 10.0, 0.1, 100.0, 1000.0)) {
                    for (sign in listOf(1, -1)) {
                        val v = kotlin.math.round((rule.limit + step * sign) * 1000) / 1000
                        if (v in -999999.0..999999.0) pick((if (sign > 0) "+" else "−") + step.pretty(), "${v.pretty()} $unit") {
                            draft = rule.copy(limit = v).json()
                        }
                    }
                }
                pick("Done", "${rule.limit.pretty()} $unit") { go("Edit") }
            }
            "Other reading" -> {
                for (m in ruleMetrics.values.filter { it.source == rule.metric.source && it != rule.metric }) {
                    pick(m.label, m.unit.ifEmpty { "Same HRRR run" }) {
                        val output = "@field:${m.id}"
                        change(if (edit == "Then") rule.copy(yes = output) else rule.copy(no = output))
                    }
                }
                info("Uses the same place and exact time as the condition.")
            }
            "Then", "Otherwise" -> {
                fun set(text: String) = change(if (page == "Then") rule.copy(yes = text) else rule.copy(no = text))
                pick("Custom text", "Keyboard · 36 chars") { edit = page; go("Input") }
                if (rule.metric.source in listOf(RuleSource.Today, RuleSource.Station, RuleSource.Model))
                    pick("Other reading", "Same time and place") { edit = page; go("Other reading") }
                pick("Value + unit", "{v}{u}") { set("{v}{u}") }
                pick("Number", "{v}") { set("{v}") }
                pick("Local time", "{t}") { set("{t}") }
                if (rule.field == "storm" || rule.field == "dir") pick("Direction", "{d}") { set("{d}") }
                for (label in listOf("High", "Low", "Wet", "Dry", "Cold", "Hot", "Windy", "Bring ☂")) pick(label, "Fixed text") { set(label) }
                info("Use {v} for value, {u} for unit or {t} for time. Short slots fit 7 characters.")
            }
            "Decimals" -> for (n in 0..2) pick("$n decimals", listOf("1", "1.2", "1.23")[n]) { change(rule.copy(digits = n)) }
            "Tap" -> for ((id, label) in ruleTaps) pick(label, if (id == "auto") rule.metric.source.label else "Open in HookEcho") { change(rule.copy(tap = id)) }
            "Presets" -> for ((name, preset) in rulePresets) pick(name, preset.metric.label) { change(preset) }
            "Preview" -> {
                info("${rule.title} · ${sample?.short ?: "…"}")
                sample?.let { info(it.long); info(it.description) }
                info("Tap → ${ruleTaps.getValue(rule.tap)}")
                pick("Save rule", RuleStore.name(index)) { navigate("Save") }
            }
            "Clear" -> {
                pick("Keep rule", "Cancel", ::back)
                pick("Clear ${RuleStore.name(index)}", "Cannot undo") { RuleStore.write(c, index, null); go("Slots") }
            }
        }
        if (page != "Edit") pick("Back", if (page == "Slots") "Settings" else "Return", ::back)
    }
    WeatherMenu(page, rows, ::back)
}

@Composable
private fun RuleInput(label: String, initial: String, cancel: () -> Unit, save: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf(initial) }
    val focus = remember { FocusRequester() }
    val valid = text.isNotBlank() && (label != "Threshold" ||
        text.trim().replace(',', '.').toDoubleOrNull()?.let { it in -999999.0..999999.0 } == true)
    fun done() { if (valid) save(text.trim()) }
    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center) {
        Text(label)
        BasicTextField(text, { if (it.length <= if (label == "Title") 7 else 36) text = it },
            modifier = Modifier.fillMaxWidth(.76f).focusRequester(focus)
                .background(Ink.raised, RoundedCornerShape(16.dp)).padding(10.dp),
            textStyle = TextStyle(color = Color.White, textAlign = TextAlign.Center, fontSize = 15.sp),
            cursorBrush = SolidColor(Color.Cyan), singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { done() }))
        CompactChip(onClick = ::done, enabled = valid, label = { Text("Apply") })
        CompactChip(onClick = cancel, label = { Text("Cancel") })
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}
