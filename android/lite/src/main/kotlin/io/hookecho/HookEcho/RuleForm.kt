package io.hookecho.HookEcho

import io.hookecho.HookEcho.RuleLink.each
import io.hookecho.HookEcho.RuleLink.text
import io.hookecho.HookEcho.RuleLink.whole
import org.json.JSONObject

/** Everything the chosen watch can do, as it says so itself. The phone adds no product of its own. */
class RuleCatalog(val json: JSONObject) {
    data class Choice(val id: String, val label: String, val note: String = "")
    data class Metric(
        val id: String, val label: String, val unit: String, val source: String, val hourly: Boolean,
        /** Whether it can take a second condition, or show another reading of its source. */
        val second: Boolean, val alternate: Boolean, val direction: Boolean,
        val title: String, val digits: Int, val gauge: String,
        /** Its unit comes with the data, so a threshold has to name the unit it was set in. */
        val namesUnit: Boolean,
        /** Why it cannot be used, or cannot be compared, right now. Empty when it can. */
        val missing: String, val noCompare: String,
    )
    data class Window(val id: String, val label: String, val version: Int, val count: Int,
        /** Whether it works for a reading with no hourly series, and with no comparison. */
        val anywhere: Boolean, val always: Boolean)

    private fun list(key: String) = json.getJSONArray(key).each { it as JSONObject }
    private fun choices(key: String) = list(key).map { Choice(it.text("id"), it.text("label"), it.optString("note")) }

    val versions = json.getJSONArray("versions").each { it as Int }
    val sources = choices("sources")
    val metrics = list("metrics").map {
        Metric(it.text("id"), it.text("label"), it.text("unit"), it.text("source"), it.getBoolean("hourly"),
            it.getBoolean("second"), it.getBoolean("alternate"), it.getBoolean("direction"), it.text("title"),
            it.whole("digits").toInt(), it.optString("gauge"), it.optBoolean("namesUnit"), it.optString("missing"), it.optString("noCompare"))
    }.associateBy { it.id }
    val windows = list("windows").map {
        Window(it.text("id"), it.text("label"), it.whole("v").toInt(), it.whole("count").toInt(),
            it.getBoolean("anywhere"), it.getBoolean("always"))
    }
    val tests = choices("tests")
    /** The comparison that always passes. */
    val always = json.text("always")
    val joins = choices("joins")
    val secondVersion = json.whole("secondV").toInt()
    val taps = choices("taps")
    val outputs = choices("outputs")
    val presets = list("presets").map { it.text("label") to it.text("rule", RuleLink.MAX_RULE) }
    val start = json.text("start", RuleLink.MAX_RULE)
    val titleMax = json.whole("titleMax").toInt()
    val textMax = json.whole("textMax").toInt()
    val limitMax = json.whole("limitMax").toDouble()
    val digitsMax = json.whole("digitsMax").toInt()

    init {
        require(sources.isNotEmpty() && metrics.size in 1..400 && windows.isNotEmpty() && tests.isNotEmpty())
    }

    fun window(id: String) = windows.firstOrNull { it.id == id }
    /** The same reading in its other units. */
    fun units(m: Metric) = metrics.values.filter { it.source == m.source && it.label == m.label }

    companion object {
        fun of(json: JSONObject?): RuleCatalog? = runCatching { RuleCatalog(requireNotNull(json)) }.getOrNull()
        const val OTHER = "@field:"
    }
}

data class RuleSecond(val field: String, val test: String, val limit: Double, val join: String)

/**
 * A rule as the phone's form holds it. This only keeps the choices the catalog allows together;
 * the watch decides whether a rule is valid and what it shows.
 */
data class RuleForm(
    val field: String, val title: String, val window: String, val test: String, val limit: Double,
    val yes: String, val no: String, val tap: String, val modelUnit: String, val digits: Int,
    val gauge: String, val second: RuleSecond? = null,
) {
    fun metric(c: RuleCatalog) = c.metrics.getValue(field)
    fun compares(c: RuleCatalog) = test != c.always

    fun json(c: RuleCatalog): String {
        val v = maxOf(c.window(window)?.version ?: 1, if (second != null) c.secondVersion else 1)
        return JSONObject().put("v", v).put("field", field).put("title", title).put("window", window)
            .put("test", test).put("limit", limit).put("yes", yes).put("no", no).put("tap", tap)
            .put("modelUnit", modelUnit).put("digits", digits).put("gauge", gauge).apply {
                second?.let { put("second", JSONObject().put("field", it.field).put("test", it.test)
                    .put("limit", it.limit).put("join", it.join)) }
            }.toString()
    }

    /** A new reading starts a new rule: an old threshold means nothing in another unit. */
    fun reading(m: RuleCatalog.Metric, c: RuleCatalog): RuleForm =
        if (m.id == field) this else requireNotNull(of(c.start, c)).copy(
            field = m.id, title = m.title, digits = m.digits, gauge = m.gauge, tap = tap,
            test = c.always, window = c.windows.first { it.anywhere }.id)

    fun window(w: RuleCatalog.Window) = copy(window = w.id)

    fun windowNote(w: RuleCatalog.Window, c: RuleCatalog) = when {
        !w.anywhere && !metric(c).hourly -> "Hourly readings only"
        !w.always && !compares(c) -> "Choose a comparison first"
        else -> ""
    }

    fun compare(id: String, c: RuleCatalog): RuleForm {
        val m = metric(c)
        if (id != c.always) return copy(test = id, modelUnit = if (m.namesUnit) m.unit else "")
        return copy(test = id, second = null, modelUnit = "",
            window = if (c.window(window)?.always == true) window else c.windows.first { it.anywhere }.id)
    }

    fun secondNote(c: RuleCatalog) = when {
        !metric(c).second -> "Not available for this source"
        !compares(c) -> "Choose a comparison first"
        else -> ""
    }

    fun join(id: String?, c: RuleCatalog): RuleForm = copy(second = when {
        id == null -> null
        second != null -> second.copy(join = id)
        else -> RuleSecond((alternates(c).firstOrNull() ?: metric(c)).id, c.tests.first { it.id != c.always }.id, 0.0, id)
    })

    /** Other readings of the same source: same place, same time. */
    fun alternates(c: RuleCatalog) = c.metrics.values.filter { it.source == metric(c).source && it.id != field }

    private fun shows(text: String, c: RuleCatalog) =
        if (text.startsWith(RuleCatalog.OTHER)) c.metrics.getValue(text.removePrefix(RuleCatalog.OTHER)).label.lowercase()
        else c.outputs.firstOrNull { it.id == text && it.id.startsWith("{") }?.label?.lowercase() ?: "“$text”"

    /** The rule in words. */
    fun sentence(c: RuleCatalog): String {
        fun on(m: RuleCatalog.Metric, test: String, limit: Double, unit: String = m.unit): String {
            val sign = c.tests.first { it.id == test }.note
            return "${m.label} $sign ${number(limit)}" + (if (unit.isEmpty() || unit == "%" || unit[0] == '°') "" else " ") + unit
        }
        val m = metric(c)
        val w = c.window(window)?.takeIf { !it.anywhere }?.let { ", " + it.label.replaceFirstChar(Char::lowercase) }.orEmpty()
        if (!compares(c)) return "${m.label}$w: show ${shows(yes, c)}"
        val also = second?.let { " ${it.join.lowercase()} " + on(c.metrics.getValue(it.field), it.test, it.limit) }.orEmpty()
        return "If ${on(m, test, limit, modelUnit.ifEmpty { m.unit })}$also$w, show ${shows(yes, c)}. Otherwise ${shows(no, c)}"
    }

    fun problems(c: RuleCatalog): List<String> = buildList {
        val m = metric(c)
        if (m.missing.isNotEmpty()) add(m.missing)
        if (compares(c) && m.noCompare.isNotEmpty()) add(m.noCompare)
        if (title.isBlank()) add("Give it a short title")
        if (yes.isBlank() || no.isBlank()) add("Choose what it shows")
        if (listOf(limit, second?.limit ?: 0.0).any { it !in -c.limitMax..c.limitMax }) add("The threshold is out of range")
    }

    companion object {
        fun number(n: Double) = java.math.BigDecimal(n.toString()).stripTrailingZeros().toPlainString()

        private val keys = setOf("v", "field", "title", "window", "test", "limit", "yes", "no", "tap", "modelUnit",
            "digits", "gauge", "second")
        private val keys2 = setOf("field", "test", "limit", "join")

        /**
         * Null when the form could not show all of [rule]: an unknown version, field, choice or key.
         * Such a rule is shown as it is and never rewritten.
         */
        fun of(rule: String?, c: RuleCatalog): RuleForm? = runCatching {
            val o = JSONObject(requireNotNull(rule))
            require(o.keys().asSequence().all { it in keys } && o.get("v") in c.versions)
            fun test(j: JSONObject) = j.text("test").also { t -> require(c.tests.any { it.id == t }) }
            val second = if (!o.has("second")) null else o.getJSONObject("second").let { s ->
                require(s.keys().asSequence().all { it in keys2 } && s.text("field") in c.metrics)
                RuleSecond(s.text("field"), test(s), s.getDouble("limit"),
                    s.text("join").also { j -> require(c.joins.any { it.id == j }) })
            }
            RuleForm(o.text("field").also { require(it in c.metrics) }, o.text("title"),
                o.text("window").also { require(c.window(it) != null) }, test(o), o.getDouble("limit"),
                o.text("yes"), o.text("no"), o.text("tap").also { t -> require(c.taps.any { it.id == t }) },
                o.text("modelUnit"), o.whole("digits").toInt().also { require(it in 0..c.digitsMax) },
                o.optString("gauge"), second).also { f ->
                    for (t in listOf(f.yes, f.no)) if (t.startsWith(RuleCatalog.OTHER))
                        require(t.removePrefix(RuleCatalog.OTHER) in c.metrics)
                }
        }.getOrNull()
    }
}
