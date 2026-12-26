package io.hookecho.HookEcho.wear

import java.time.Instant
import java.time.ZoneId
import java.util.Locale
import org.json.JSONObject

internal enum class RuleSource(val label: String, val screen: String) {
    Today("Hourly", "today"), Station("Station", "today"), Model("HRRR", "forecast"), Radar("Radar", "radar"), River("River", "gauges")
}

internal data class RuleMetric(val id: String, val label: String, val unit: String, val source: RuleSource) {
    val supportsDirection get() = id == "storm" || id == "dir" || id == "windDir"
    val defaultDigits get() = if (id == "trend" || id == "stage" || id.startsWith("spread") || id.startsWith("delta3")) 1 else 0
    val hourly get() = source == RuleSource.Today || source == RuleSource.Model
}

// Metric IDs include the unit when a user has a choice. Changing app units never
// silently reinterprets a saved threshold. HRRR uses the unit on the cached line.
internal val ruleMetrics = buildList {
    fun metric(source: RuleSource, id: String, name: String, unit: String) =
        add(RuleMetric(id, name, unit, source))
    metric(RuleSource.Today, "chance", "Rain chance", "%")
    metric(RuleSource.Today, "windDir", "Wind from", "°")
    for (unit in listOf("°F", "°C")) {
        metric(RuleSource.Today, "chill$unit", "Wind chill", unit)
        metric(RuleSource.Station, "stationChill$unit", "Wind chill", unit)
        metric(RuleSource.Station, "spread$unit", "Dew point spread", unit)
        metric(RuleSource.Station, "delta3$unit", "Temp change · 3 h", unit)
        metric(RuleSource.Today, "temp$unit", "Temperature", unit)
        metric(RuleSource.Station, "obs$unit", "Temperature", unit)
        metric(RuleSource.Station, "dew$unit", "Dew point", unit)
    }
    for (unit in listOf("mph", "kt", "m/s")) {
        metric(RuleSource.Today, "wind$unit", "Wind", unit)
        metric(RuleSource.Station, "obsWind$unit", "Wind", unit)
        metric(RuleSource.Station, "excess$unit", "Gust − wind", unit)
        metric(RuleSource.Station, "gust$unit", "Gust", unit)
    }
    metric(RuleSource.Station, "rh", "Humidity", "%")
    metric(RuleSource.Station, "dir", "Wind direction", "°")
    metric(RuleSource.Station, "pressure", "Pressure", "hPa")
    metric(RuleSource.Station, "trend", "3 h change", "hPa")
    metric(RuleSource.Radar, "storm", "Nearest storm", "km")
    for (p in Product.entries.filter { it.hasStrength })
        metric(RuleSource.Radar, "peak/${p.name}", "Peak ${p.short} · 15 km", p.unit)
    metric(RuleSource.River, "stage", "Pinned stage", "ft")
    for ((id, label) in ForecastTile.PRODUCTS) metric(RuleSource.Model, "model/$id", label, "")
}.associateBy { it.id }

internal enum class RuleWindow(val label: String, val offset: Int = 0, val count: Int = 1) {
    Now("Current hour"), Next("+1 hour", 1), Three("+3 hours", 3), Six("+6 hours", 6),
    Peak("6 h maximum", count = 6), Low("6 h minimum", count = 6),
    Peak12("12 h maximum", count = 12), Low12("12 h minimum", count = 12),
    First6("First match · 6 h", count = 6), First12("First match · 12 h", count = 12);

    val firstMatch get() = this == First6 || this == First12
}

internal enum class RuleTest(val label: String) {
    Always("Always"), AtLeast("≥"), Below("<"), AtMost("≤"), Above(">");
    fun passes(value: Double, limit: Double) = when (this) {
        Always -> true
        AtLeast -> value >= limit
        Below -> value < limit
        AtMost -> value <= limit
        Above -> value > limit
    }
}

internal val ruleTaps = linkedMapOf("auto" to "Source", "today" to "Today", "precip" to "Rain timing",
    "forecast" to "Forecast", "radar" to "Radar", "alerts" to "NWS alerts", "gauges" to "Gauges", "layers" to "Map layers")

internal enum class RuleJoin { And, Or }

internal data class SecondCondition(val field: String, val test: RuleTest, val limit: Double, val join: RuleJoin)

internal data class WeatherRule(
    val field: String = "chance",
    val title: String = "Rain",
    val window: RuleWindow = RuleWindow.Now,
    val test: RuleTest = RuleTest.Always,
    val limit: Double = 0.0,
    val yes: String = "{v}{u}",
    val no: String = "{v}{u}",
    val tap: String = "auto",
    val modelUnit: String = "",
    val digits: Int = 0,
    val gauge: String = "",
    val second: SecondCondition? = null,
) {
    val metric get() = ruleMetrics.getValue(field)
    val screen get() = if (tap == "auto") metric.source.screen else tap
    val supportsSecond get() = metric.source == RuleSource.Today || metric.source == RuleSource.Station
    private val version get() = if (second != null || window.firstMatch) 2 else 1
    fun valid() = field in ruleMetrics && (metric.hourly || window == RuleWindow.Now) &&
        (!window.firstMatch || test != RuleTest.Always) &&
        (second == null || (supportsSecond && test != RuleTest.Always && second.test != RuleTest.Always &&
            second.limit in -999999.0..999999.0 && ruleMetrics[second.field]?.source == metric.source)) &&
        title.isNotBlank() && title.length <= 7 && limit in -999999.0..999999.0 &&
        listOf(yes, no).all { it.isNotBlank() && it.length <= 36 && it.none(Char::isISOControl) } &&
        (field != "stage" || gauge.matches(Regex("[A-Z0-9]{3,10}"))) &&
        listOf(yes, no).all { !it.startsWith("@field:") ||
            (metric.source in listOf(RuleSource.Today, RuleSource.Station, RuleSource.Model) &&
                ruleMetrics[it.removePrefix("@field:")]?.source == metric.source) } &&
        tap in ruleTaps && digits in 0..2 && modelUnit.length <= 24 &&
        (metric.source != RuleSource.Model || test == RuleTest.Always || modelUnit.isNotBlank())

    fun json() = JSONObject().put("v", version).put("field", field).put("title", title)
        .put("window", window.name).put("test", test.name).put("limit", limit)
        .put("yes", yes).put("no", no).put("tap", tap).put("modelUnit", modelUnit).put("digits", digits).put("gauge", gauge)
        .apply {
            second?.let { put("second", JSONObject().put("field", it.field).put("test", it.test.name)
                .put("limit", it.limit).put("join", it.join.name)) }
        }.toString()

    companion object {
        fun parse(raw: String) = runCatching {
            val j = JSONObject(raw)
            val second = if (!j.has("second")) null else j.getJSONObject("second").let {
                SecondCondition(it.getString("field"), RuleTest.valueOf(it.getString("test")),
                    it.getDouble("limit"), RuleJoin.valueOf(it.getString("join")))
            }
            WeatherRule(j.getString("field"), j.getString("title"), RuleWindow.valueOf(j.getString("window")),
                RuleTest.valueOf(j.getString("test")), j.getDouble("limit"), j.getString("yes"), j.getString("no"),
                j.getString("tap"), j.getString("modelUnit"), j.getInt("digits"), j.optString("gauge"), second).also {
                    require(j.get("v") == it.version && it.valid())
                }
        }.getOrNull()
    }
}

internal val rulePresets = linkedMapOf(
    "Rain or temp" to WeatherRule(test = RuleTest.AtLeast, limit = 40.0, no = "@field:temp°F", title = "Outside"),
    "Rain ≥50%" to WeatherRule(title = "PoP 50%", window = RuleWindow.First12, test = RuleTest.AtLeast,
        limit = 50.0, yes = "{t}", no = "<50%12h", tap = "precip"),
    "Cold rain" to WeatherRule(title = "Cold", window = RuleWindow.First6, test = RuleTest.AtLeast,
        limit = 50.0, yes = "{t}", no = "No hit", tap = "precip",
        second = SecondCondition("temp°F", RuleTest.AtMost, 40.0, RuleJoin.And)),
    "Umbrella" to WeatherRule(window = RuleWindow.Peak, test = RuleTest.AtLeast, limit = 50.0, yes = "Bring ☂", tap = "precip"),
    "Freezing" to WeatherRule("temp°F", "Temp", test = RuleTest.AtMost, limit = 32.0, yes = "Freeze"),
    "Gusts" to WeatherRule("gustmph", "Gust", test = RuleTest.AtLeast, limit = 30.0, yes = "Windy"),
    "Storm nearby" to WeatherRule("storm", "Storm", test = RuleTest.AtMost, limit = 20.0, yes = "By {d}"),
    "Peak time" to WeatherRule("chance", "Peak 6h", window = RuleWindow.Peak, yes = "{t}", tap = "precip"),
    "Wind from" to WeatherRule("windDir", "Wind", yes = "{d}"),
    "Wind chill" to WeatherRule("chill°F", "Chill"),
    "Dew spread" to WeatherRule("spread°C", "T − Td", digits = 1),
    "Temp change" to WeatherRule("delta3°F", "ΔT 3h", digits = 1),
    "Pressure drop" to WeatherRule("trend", "Δ3h", test = RuleTest.Below, limit = -2.0, yes = "Falling", digits = 1),
)

internal data class RuleSample(val value: Double, val unit: String, val at: Long, val source: String, val direction: String = "")

internal fun WeatherRule.display(sample: RuleSample, zone: ZoneId = ZoneId.systemDefault(),
    passed: Boolean = test.passes(sample.value, limit)): FaceReading {
    val text = String.format(Locale.US, "%.${digits}f", sample.value)
    val time = hourText(sample.at, zone)
    val template = if (passed) yes else no
    val message = template.replace("{v}", text).replace("{u}", sample.unit)
        .replace("{t}", time).replace("{d}", sample.direction).trim().ifEmpty { "—" }
    val short = when {
        message.length <= 7 -> message
        template.contains("{v}") && text.length <= 7 -> text
        else -> message.take(6).dropLastWhile { it.isHighSurrogate() } + "…"
    }
    val context = "${metric.label} · ${sample.source}"
    val detail = "$text ${sample.unit} ${sample.direction} · ${WatchTime.day(Instant.ofEpochSecond(sample.at), zone)}"
    val long = if (template.contains("{t}")) message else "$message · $time"
    return FaceReading(ReadingState.Reading, short, title, long, "$title · ${sample.source}",
        "$context. $detail. $message", sampleAt = sample.at)
}

internal fun RuleWindow.select(start: Long, samples: List<RuleSample>): RuleSample? {
    require(!firstMatch)
    val byTime = samples.associateBy { it.at }
    // A partial window cannot establish a maximum or a negative condition.
    val values = List(count) { byTime[start + (it + offset) * 3600L]?.takeIf { s -> s.value.isFinite() } ?: return null }
    return if (this == RuleWindow.Low || this == RuleWindow.Low12) values.minBy { it.value } else values.maxBy { it.value }
}
