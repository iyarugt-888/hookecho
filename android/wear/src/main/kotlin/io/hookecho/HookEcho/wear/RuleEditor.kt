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
        if (rule.test != RuleTest.Always && rule.supportsSecond) {
            val second = rule.second
            pick("Second condition", second?.let { "${it.join} · ${ruleMetrics.getValue(it.field).label}" } ?: "Add AND / OR") { page("Join") }
            if (second != null) pick("Second threshold", "${second.test.label} ${second.limit.pretty()} ${ruleMetrics.getValue(second.field).unit}") { page("Limit 2") }
        }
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

internal fun ruleTimelineRows(slots: List<FaceSlot>, select: (Long) -> Unit) = buildList<Row> {
    slots.firstOrNull()?.let { info("Now · ${it.reading.short}") }
    for ((prior, next) in slots.zipWithNext()) {
        val start = requireNotNull(prior.until)
        val label = WatchTime.day(start)
        if (next.reading.state == ReadingState.Stale) info("$label · Expires")
        else pick(next.reading.short, label) { select(start.epochSecond) }
    }
    if (slots.size < 2) info("No upcoming entries")
}

@Composable
private fun Rules(c: RuleEditor) {
    var index by rememberSaveable { mutableIntStateOf(0) }
    var page by rememberSaveable { mutableStateOf("Slots") }
    var baseRevision by rememberSaveable { mutableLongStateOf(-1L) }
    var draft by rememberSaveable { mutableStateOf(WeatherRule().json()) }
    var source by rememberSaveable { mutableStateOf(RuleSource.Today) }
    var join by rememberSaveable { mutableStateOf(RuleJoin.And) }
    var field2 by rememberSaveable { mutableStateOf("chance") }
    var edit by rememberSaveable { mutableStateOf("") }
    val rule = remember(draft) { WeatherRule.parse(draft) ?: WeatherRule() }
    val settings = remember { WatchSettings.load(c) }
    var clock by remember { mutableLongStateOf(Instant.now().epochSecond) }
    val screen = screenLifecycle()
    LaunchedEffect(screen) {
        while (true) {
            screen.shownDelay(60000 - System.currentTimeMillis() % 60000)
            clock = Instant.now().epochSecond
        }
    }
    val data by produceState<RuleData?>(null, rule.metric.source, index, clock, page == "Slots") {
        value = null
        if (page != "Slots") value = withContext(Dispatchers.IO) { RuleData.read(c, rule.metric.source) }
    }
    val unit = data?.line(rule)?.unit ?: rule.metric.unit
    val slots = remember(rule, data, clock) { data?.evaluate(rule, clock).orEmpty() }
    val sample = slots.firstOrNull()?.reading
    var selectedStart by rememberSaveable { mutableLongStateOf(0L) }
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
            "Timeline" -> go("Preview")
            "At time" -> go("Timeline")
            "Field" -> go("Source")
            "Reading 2" -> go("Join")
            "Compare 2" -> go("Reading 2")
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
                RuleStore.write(c, index, rule, baseRevision)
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
            "Limit 2" -> rule.second!!.limit.pretty()
            "Then" -> rule.yes.outputLabel()
            else -> rule.no.outputLabel()
        }
        RuleInput(edit, start, ::back) { value ->
            change(when (edit) {
                "Title" -> rule.copy(title = value)
                "Then" -> rule.copy(yes = value)
                "Limit 2" -> rule.copy(second = rule.second!!.copy(limit = value.replace(',', '.').toDouble()))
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
                    val slot = RuleStore.slot(c, i)
                    if (!slot.known) {
                        info("${RuleStore.name(i)} · Update HookEcho to edit this rule")
                        continue
                    }
                    val saved = slot.rule?.let { WeatherRule.parse(it) }
                    pick(RuleStore.name(i), saved?.let { "${it.title} · ${it.metric.label}" } ?: "Create a rule") {
                        index = i
                        baseRevision = slot.rev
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
                        digits = m.defaultDigits, gauge = pin.orEmpty()))
                }
                if (source == RuleSource.Model) info("Enable products under Watch tiles. Only downloaded HRRR lines can be evaluated.")
            }
            "When" -> {
                for (w in RuleWindow.entries) {
                    if (w.firstMatch && rule.test == RuleTest.Always) continue
                    pick(w.label, if (w.count > 1) "Includes this hour" else "Valid hour") { change(rule.copy(window = w)) }
                }
                if (rule.test == RuleTest.Always) info("Set an If threshold to unlock First match.")
                else info("First match uses the earliest qualifying hour. Otherwise uses this hour if none match. Min and max test both conditions at the primary extreme.")
            }
            "Join" -> {
                if (rule.second != null) pick("Remove second", "Keep first condition") { change(rule.copy(second = null)) }
                for (j in RuleJoin.entries) pick(j.name, if (j == RuleJoin.And) "Both must match" else "Either can match") {
                    join = j
                    go("Reading 2")
                }
                info("Both readings must be available at the same time and place.")
            }
            "Reading 2" -> for (m in ruleMetrics.values.filter { it.source == rule.metric.source }) {
                pick(m.label, m.unit) { field2 = m.id; go("Compare 2") }
            }
            "Compare 2" -> for (op in RuleTest.entries.filter { it != RuleTest.Always }) {
                pick(op.label, ruleMetrics.getValue(field2).label) {
                    val limit = rule.second?.takeIf { it.field == field2 }?.limit ?: 0.0
                    change(rule.copy(second = SecondCondition(field2, op, limit, join)))
                    go("Limit 2")
                }
            }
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
                        change(rule.copy(test = test,
                            second = rule.second.takeUnless { test == RuleTest.Always },
                            window = if (test == RuleTest.Always && rule.window.firstMatch) RuleWindow.Now else rule.window,
                            modelUnit = if (rule.metric.source == RuleSource.Model) unit else ""))
                        if (test != RuleTest.Always) go("Threshold")
                    }
                }
                if (unit.isBlank()) info("Load this HRRR graph first to confirm its units.")
            }
            "Threshold", "Limit 2" -> {
                val second = rule.second?.takeIf { page == "Limit 2" }
                val limit = second?.limit ?: rule.limit
                val suffix = second?.let { ruleMetrics.getValue(it.field).unit } ?: unit
                pick("Enter number", "${limit.pretty()} $suffix") { edit = page; go("Input") }
                for (step in listOf(1.0, 10.0, 0.1, 100.0, 1000.0)) {
                    for (sign in listOf(1, -1)) {
                        val v = kotlin.math.round((limit + step * sign) * 1000) / 1000
                        if (v in -999999.0..999999.0) pick((if (sign > 0) "+" else "−") + step.pretty(), "${v.pretty()} $suffix") {
                            draft = (if (second == null) rule.copy(limit = v) else rule.copy(second = second.copy(limit = v))).json()
                        }
                    }
                }
                pick("Done", "${limit.pretty()} $suffix") { go("Edit") }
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
                if (rule.metric.supportsDirection) pick("Direction", "{d}") { set("{d}") }
                for (label in listOf("High", "Low", "Wet", "Dry", "Cold", "Hot", "Windy", "Bring ☂")) pick(label, "Fixed text") { set(label) }
                info("Use {v} for value, {u} for unit or {t} for time. Short slots fit 7 characters.")
            }
            "Decimals" -> for (n in 0..2) pick("$n decimals", listOf("1", "1.2", "1.23")[n]) { change(rule.copy(digits = n)) }
            "Tap" -> for ((id, label) in ruleTaps) pick(label, if (id == "auto") rule.metric.source.label else "Open in HookEcho") { change(rule.copy(tap = id)) }
            "Presets" -> for ((name, preset) in rulePresets) pick(name, preset.metric.label) { change(preset) }
            "Preview" -> {
                info("${rule.title} · ${sample?.short ?: "…"}")
                if (slots.size > 1) {
                    val expiry = requireNotNull(slots[slots.lastIndex - 1].until)
                    pick("Timeline", "Expires ${WatchTime.day(expiry)}") { go("Timeline") }
                }
                sample?.let { info(it.long); info(it.description) }
                if (rule.field.startsWith("chill") || rule.field.startsWith("stationChill"))
                    info("Wind chill needs air at or below 50°F (10°C) and wind above 3 mph.")
                info("Tap → ${ruleTaps.getValue(rule.tap)}")
                pick("Save rule", RuleStore.name(index)) { navigate("Save") }
            }
            "Timeline" -> {
                addAll(ruleTimelineRows(slots) { start ->
                    selectedStart = start
                    go("At time")
                })
            }
            "At time" -> {
                val entry = slots.zipWithNext().firstOrNull { it.first.until?.epochSecond == selectedStart }?.second
                if (entry == null) info("Timeline updated. Select a time again.")
                else {
                    info(WatchTime.day(Instant.ofEpochSecond(selectedStart)))
                    info("${rule.title} · ${entry.reading.short}")
                    info(entry.reading.long)
                    info(entry.reading.description)
                }
            }
            "Clear" -> {
                pick("Keep rule", "Cancel", ::back)
                pick("Clear ${RuleStore.name(index)}", "Cannot undo") { RuleStore.write(c, index, null, baseRevision); go("Slots") }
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
    val valid = text.isNotBlank() && (label !in listOf("Threshold", "Limit 2") ||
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
