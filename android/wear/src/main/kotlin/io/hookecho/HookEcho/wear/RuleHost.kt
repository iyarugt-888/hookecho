package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.RuleAct
import io.hookecho.HookEcho.RuleAsk
import io.hookecho.HookEcho.RuleLink
import io.hookecho.HookEcho.RulePreview
import io.hookecho.HookEcho.RuleReply
import java.time.Instant
import java.time.ZoneId
import org.json.JSONArray
import org.json.JSONObject

/**
 * The watch's side of the phone editor. The rules, the evaluator and the saved slots are the ones
 * the watch already uses; this answers one request with one reply and keeps nothing itself.
 */
internal class RuleHost(
    private val book: RuleBook,
    private val pin: () -> String?,
    private val data: (RuleSource) -> RuleData,
    private val now: () -> Long,
    /** A slot was saved: redraw it and tell other devices its revision. */
    private val saved: (Int) -> Unit,
) {
    fun answer(bytes: ByteArray): ByteArray {
        val read = RuleAsk.read(bytes)
        val ask = read.ask ?: return read.refusal!!.bytes()
        return when (ask.act) {
            RuleAct.catalog -> RuleReply(ask.id, "ok", book.store, List(RuleLink.SLOTS, book::slot),
                catalog = ruleCatalog(data(RuleSource.Model), pin()))
            RuleAct.preview -> {
                val rule = RuleBook.exact(ask.rule!!) ?: return RuleReply(ask.id, "invalid").bytes()
                RuleReply(ask.id, "ok", preview = rulePreview(rule, data(rule.metric.source), now()))
            }
            RuleAct.save -> save(ask)
        }.bytes()
    }

    private fun save(ask: RuleAsk): RuleReply {
        val rule = ask.rule?.let { RuleBook.exact(it) ?: return RuleReply(ask.id, "invalid") }
        val result = book.save(ask.slot, rule, ask.base, "phone", ask.op, ask.store)
        // After a retry too: the watch may have stopped between saving and redrawing.
        if (result is RuleBook.Result.Saved) saved(ask.slot)
        return RuleReply(ask.id, when (result) {
            is RuleBook.Result.Saved -> "saved"
            RuleBook.Result.Conflict -> "conflict"
            RuleBook.Result.Failed -> "failed"
        }, book.store, slot = ask.slot, state = book.slot(ask.slot), applied = (result as? RuleBook.Result.Saved)?.rev ?: 0)
    }
}

internal fun rulePreview(rule: WeatherRule, data: RuleData, now: Long, zone: ZoneId = ZoneId.systemDefault()): RulePreview {
    val slot = data.evaluate(rule, now).first()
    val r = slot.reading
    val real = r.state == ReadingState.Reading || r.state == ReadingState.Clear
    // The evaluator picks the sample. Asking it for the same rule showing only the time gives the
    // hour it picked, without a second evaluator here.
    val valid = if (!real) "" else data.evaluate(rule.copy(yes = "{t}", no = "{t}"), now).first().reading
        .takeIf { it.state == ReadingState.Reading }?.short.orEmpty()
    return RulePreview(r.state.name, r.short, r.title, r.long, r.longTitle, r.description,
        if (real) r.longTitle.removePrefix(rule.title + " · ") else "", valid,
        slot.until?.let { WatchTime.day(it, zone) }.orEmpty(), slot.until?.epochSecond ?: 0)
}

/** Built from the registry each time, by asking [WeatherRule.valid] what goes with what. */
internal fun ruleCatalog(model: RuleData, pin: String?): JSONObject {
    fun choice(id: String, label: String, note: String = "") =
        JSONObject().put("id", id).put("label", label).apply { if (note.isNotEmpty()) put("note", note) }
    fun <T> array(items: Iterable<T>, make: (T) -> JSONObject) = JSONArray(items.map(make))
    fun version(r: WeatherRule) = JSONObject(r.json()).getInt("v")
    val tests = RuleTest.entries
    val real = tests.first { it != RuleTest.Always }
    fun probe(m: RuleMetric) = WeatherRule(m.id, test = real, modelUnit = "?", gauge = "AAA")
    val series = ruleMetrics.values.first { it.hourly }
    val single = ruleMetrics.values.first { !it.hourly }
    val joined = ruleMetrics.values.map(::probe).map { it.copy(second = SecondCondition(it.field, real, 0.0, RuleJoin.And)) }
        .filter { it.valid() }
    val places = mapOf("Today" to "Today location", "Station" to "Today station", "Radar" to "Local scan",
        "Model" to "HRRR tile point", "River" to "First pinned gauge")
    return JSONObject()
        .put("versions", JSONArray(listOf(1, 2)))
        .put("start", WeatherRule().json())
        .put("always", RuleTest.Always.name)
        .put("sources", array(RuleSource.entries) { choice(it.name, it.label, places[it.name].orEmpty()) })
        .put("metrics", array(ruleMetrics.values) { m ->
            val unit = m.unit.ifEmpty { model.line(WeatherRule(m.id))?.unit.orEmpty() }
            val river = m.source == RuleSource.River
            JSONObject().put("id", m.id).put("label", m.label).put("unit", unit).put("source", m.source.name)
                .put("hourly", m.hourly).put("second", joined.any { it.field == m.id })
                .put("alternate", probe(m).copy(yes = "@field:${m.id}").valid())
                .put("direction", m.id == "storm" || m.id == "dir")
                .put("title", (if (river) pin else null)?.take(7) ?: m.label.take(7).trim())
                .put("digits", if (m.id == "trend" || m.id == "stage") 1 else 0).apply {
                    if (river) put("gauge", pin.orEmpty())
                    if (!probe(m).copy(modelUnit = "").valid()) put("namesUnit", true)
                    if (river && pin == null) put("missing", "Pin a gauge on the watch first, under Rivers.")
                    if (unit.isEmpty()) put("noCompare",
                        "Turn on this graph under Watch tiles on the watch and let it load, to confirm its unit.")
                }
        })
        .put("windows", array(RuleWindow.entries) { w ->
            val with = probe(series).copy(window = w)
            choice(w.name, w.label).put("v", version(with)).put("count", w.count)
                .put("anywhere", probe(single).copy(window = w).valid())
                .put("always", with.copy(test = RuleTest.Always).valid())
        })
        .put("tests", array(tests) { t ->
            choice(t.name, t.name.replace(Regex("(?<=[a-z])[A-Z]")) { " " + it.value.lowercase() },
                if (t == RuleTest.Always) "" else t.label)
        })
        .put("joins", array(RuleJoin.entries) {
            choice(it.name, it.name, if (it == RuleJoin.And) "Both must match" else "Either can match")
        })
        .put("secondV", joined.firstOrNull()?.let(::version) ?: 1)
        .put("taps", array(ruleTaps.entries) { choice(it.key, it.value) })
        .put("outputs", array(listOf("{v}{u}" to "Value and unit", "{v}" to "Number", "{t}" to "Local time", "{d}" to "Direction") +
            listOf("High", "Low", "Wet", "Dry", "Cold", "Hot", "Windy", "Bring ☂").map { it to it }) { choice(it.first, it.second) })
        .put("presets", array(rulePresets.entries) { JSONObject().put("label", it.key).put("rule", it.value.json()) })
        .put("titleMax", 7).put("textMax", 36).put("limitMax", 999999).put("digitsMax", 2)
}
