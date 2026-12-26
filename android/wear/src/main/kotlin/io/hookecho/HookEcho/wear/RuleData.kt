package io.hookecho.HookEcho.wear

import android.content.Context
import java.time.Instant
import java.time.ZoneId
import kotlin.math.abs
import kotlin.math.pow

// NWS wind chill index. Outside the defined domain we have no wind chill reading.
// https://www.weather.gov/safety/cold-wind-chill-chart
internal fun windChillF(f: Double?, mph: Double?): Double? {
    if (f == null || mph == null || !f.isFinite() || !mph.isFinite() || f > 50 || mph <= 3) return null
    val wind = mph.pow(0.16)
    return 35.74 + 0.6215 * f - 35.75 * wind + 0.4275 * f * wind
}

/** One immutable source snapshot per request. Preview and provider use the same evaluator. */
internal data class RuleData(
    val today: TodayData? = null,
    val model: PhoneForecast? = null,
    val home: DoubleArray? = null,
    val storms: List<StormTable> = emptyList(),
    val radar: Snapshot.Meta? = null,
    val river: RuleSample? = null,
) {
    companion object {
        fun read(c: Context, source: RuleSource): RuleData = when (source) {
            RuleSource.Today, RuleSource.Station -> RuleData(today = TodayStore.selected(c)?.let { TodayStore.read(c, it) })
            RuleSource.River -> RuleData(river = GaugePins.ruleSample(c))
            RuleSource.Model -> {
                PhoneData.load(c)
                RuleData(model = PhoneData.background.value)
            }
            RuleSource.Radar -> {
                PhoneData.load(c)
                val phone = PhoneData.cells.value?.let { StormTable.of(it, loadSites(c)) }
                RuleData(home = WatchSettings.load(c).home(autoPosition(c)),
                    storms = listOfNotNull(StormCache.load(c), phone), radar = Snapshot.meta(c)?.takeUnless { it.origin == "Site" })
            }
        }
    }

    fun line(rule: WeatherRule) = model?.lines?.firstOrNull {
        it.model == "hrrr" && it.product == rule.field.removePrefix("model/")
    }

    private fun value(metric: RuleMetric, at: Long, hour: OutlookHour? = null): Double? {
        val unit = metric.unit
        val id = metric.id
        fun temp(c: Double) = if (unit == "°F") c * 1.8 + 32 else c
        fun fromF(f: Double) = if (unit == "°F") f else (f - 32) / 1.8
        fun difference(c: Double) = if (unit == "°F") c * 1.8 else c
        fun speed(kmh: Double) = when (unit) {
            "mph" -> kmh / 1.609344
            "kt" -> kmh / 1.852
            else -> kmh / 3.6
        }
        if (metric.source == RuleSource.Today) {
            val h = hour ?: today?.hours?.firstOrNull { it.at == at } ?: return null
            return when {
                id == "chance" -> h.pop?.toDouble()
                id == "windDir" -> h.dir?.takeUnless { h.mph == 0.0 }
                id.startsWith("chill") -> windChillF(h.f, h.mph)?.let(::fromF)
                id.startsWith("temp") -> h.f?.let(::fromF)
                id.startsWith("wind") -> h.mph?.let { speed(it * 1.609344) }
                else -> null
            }
        }
        val obs = today?.obs?.lastOrNull()?.takeIf { it.at == at } ?: return null
        return when {
            id.startsWith("stationChill") ->
                windChillF(obs.c?.let { it * 1.8 + 32 }, obs.kmh?.div(1.609344))?.let(::fromF)
            id.startsWith("spread") -> difference((obs.c ?: return null) - (obs.dew ?: return null))
            id.startsWith("delta3") -> {
                val target = at - 10800
                val earlier = today.obs.filter { it.c != null && abs(it.at - target) <= 1800 }
                    .minByOrNull { abs(it.at - target) }?.c ?: return null
                difference((obs.c ?: return null) - earlier)
            }
            id.startsWith("excess") ->
                ((obs.gust ?: return null) - (obs.kmh ?: return null)).takeIf { it >= 0 }?.let(::speed)
            id.startsWith("obsWind") -> obs.kmh?.let(::speed)
            id.startsWith("obs") -> obs.c?.let(::temp)
            id.startsWith("dew") -> obs.dew?.let(::temp)
            id.startsWith("gust") -> obs.gust?.let(::speed)
            id == "pressure" -> obs.pa?.div(100)
            id == "trend" -> today.pressureTrend()
            id == "dir" -> obs.dir
            id == "rh" -> obs.rh
            else -> null
        }
    }

    fun evaluate(rule: WeatherRule, now: Long, zone: ZoneId = ZoneId.systemDefault()): List<FaceSlot> {
        fun empty(reason: String, stale: Boolean = false) = FaceSlot(
            FaceReading(if (stale) ReadingState.Stale else ReadingState.Missing,
                if (stale) "Stale" else "No data", rule.title, reason, rule.title,
                "${rule.title} · ${ruleMetrics[rule.field]?.label ?: "Unknown"} · $reason"), null)
        fun missing(reason: String) = listOf(empty(reason))
        fun stale(source: String) = empty("Stale · $source", true)
        if (!rule.valid()) return missing("Check rule settings")
        val unit = rule.metric.unit
        // Missing data cannot satisfy either branch, even for an OR.
        fun passes(sample: RuleSample): Boolean? {
            if (!sample.value.isFinite()) return null
            val primary = rule.test.passes(sample.value, rule.limit)
            val second = rule.second ?: return primary
            val other = value(ruleMetrics.getValue(second.field), sample.at)?.takeIf { it.isFinite() } ?: return null
            val matches = second.test.passes(other, second.limit)
            return if (second.join == RuleJoin.And) primary && matches else primary || matches
        }
        fun Double.compact() = java.math.BigDecimal.valueOf(this).setScale(3, java.math.RoundingMode.HALF_UP)
            .stripTrailingZeros().toPlainString()
        fun show(sample: RuleSample): FaceReading {
            val passed = passes(sample) ?: return empty("Missing second reading").reading
            val output = if (passed) rule.yes else rule.no
            fun explain(reading: FaceReading): FaceReading {
                if (rule.test == RuleTest.Always) return reading
                val branch = if (passed) "Then" else "Otherwise"
                val primary = "${rule.metric.label} ${sample.value.compact()}${sample.unit} (test ${rule.test.label} ${rule.limit.compact()})"
                val extra = rule.second?.let {
                    val metric = ruleMetrics.getValue(it.field)
                    val other = value(metric, sample.at) ?: return@let null
                    " ${it.join.name.lowercase()} ${metric.label} ${other.compact()}${metric.unit} (test ${it.test.label} ${it.limit.compact()})"
                }.orEmpty()
                return reading.copy(description = "${reading.description}. $branch · $primary$extra")
            }
            if (!output.startsWith("@field:")) return explain(rule.display(sample, zone, passed))
            val metric = ruleMetrics.getValue(output.removePrefix("@field:"))
            val other = WeatherRule(metric.id, rule.title, digits = rule.digits)
            val alternate = if (metric.source == RuleSource.Model) {
                val l = line(other)?.takeIf { it.run == line(rule)?.run }
                l?.values?.getOrNull(l.times.indexOf(sample.at))?.let { sample.copy(value = it, unit = l.unit) }
            } else value(metric, sample.at)?.let { sample.copy(value = it, unit = metric.unit) }
            return if (alternate != null && alternate.value.isFinite()) explain(other.display(alternate, zone))
                else empty("${metric.label} unavailable").reading
        }
        fun slot(sample: RuleSample, expires: Long): List<FaceSlot> {
            if (now >= expires) return listOf(stale(sample.source))
            if (sample.at > now + 60 || !sample.value.isFinite()) return missing("Invalid sample")
            return listOf(FaceSlot(show(sample), Instant.ofEpochSecond(expires)), stale(sample.source))
        }
        fun hourly(samples: List<RuleSample>, issued: Long, lifetime: Long, source: String): List<FaceSlot> {
            if (issued <= 0 || issued > now) return missing("Invalid source time")
            val expires = issued + lifetime
            fun firstMatch(start: Long): RuleSample? {
                // Later gaps cannot change an earlier match. Otherwise needs the entire window.
                for (i in 0 until rule.window.count) {
                    val sample = samples.firstOrNull { it.at == start + i * 3600L && it.value.isFinite() } ?: return null
                    if (passes(sample) ?: return null) return sample
                }
                return samples.first { it.at == start }
            }
            return buildList {
                var start = now - now % 3600
                while (start < expires && now < expires) {
                    val sample = if (rule.window.firstMatch) firstMatch(start) else rule.window.select(start, samples)
                    val reading = sample?.let(::show) ?: empty("Incomplete · $source").reading
                    start += 3600
                    add(FaceSlot(reading, Instant.ofEpochSecond(minOf(start, expires))))
                }
                add(stale(source))
            }
        }
        when (rule.metric.source) {
            RuleSource.Today, RuleSource.Station -> {
                val d = today ?: return missing("Open Today to load")
                if (rule.metric.source == RuleSource.Today) {
                    val source = "${d.source} · ${formatPoint(d.point.lat, d.point.lon)}"
                    val samples = d.hours.mapNotNull { h ->
                        val v = value(rule.metric, h.at, h)
                        v?.let {
                            val dir = if (rule.field == "windDir") compassName(it.toFloat()) else null
                            RuleSample(it, unit, h.at, source, dir.orEmpty())
                        }
                    }
                    return hourly(samples, d.hourlyIssued, 10800, source)
                }
                val obs = d.obs.lastOrNull() ?: return missing("No station report")
                val v = value(rule.metric, obs.at) ?: return missing("Unavailable · ${d.station}")
                return slot(RuleSample(v, unit, obs.at, d.station,
                    obs.dir?.let { compassName(it.toFloat()) }.orEmpty()), obs.at + 5400)
            }
            RuleSource.Model -> {
                val f = model ?: return missing("Set up HRRR tile")
                val l = line(rule) ?: return missing("Add ${rule.metric.label} to HRRR tile")
                val run = l.run ?: return missing("Missing model run")
                if (!f.done || f.generated.epochSecond > now) return missing("HRRR incomplete")
                if (rule.test != RuleTest.Always && rule.modelUnit != l.unit) return missing("Units changed · edit rule")
                val source = "HRRR ${WatchTime.day(run, zone)} · ${formatPoint(f.lat, f.lon)}"
                val samples = l.times.indices.mapNotNull { i ->
                    l.values.getOrNull(i)?.let { RuleSample(it, l.unit, l.times[i], source) }
                }
                return hourly(samples, run.epochSecond, 21600, source)
            }
            RuleSource.River -> {
                val stage = river?.takeIf { it.source == rule.gauge } ?: return missing("Check pin · ${rule.gauge}")
                return slot(stage, stage.at + 7200)
            }
            RuleSource.Radar -> {
                if (rule.field.startsWith("peak/")) {
                    val r = radar?.takeIf { it.product.name == rule.field.substringAfter('/') }
                        ?: return missing("Check radar tile product")
                    val v = r.strongest ?: return missing("No echo sample")
                    return slot(RuleSample(v.toDouble(), unit, r.scan.epochSecond,
                        "${r.site} · ${formatPoint(r.homeLat, r.homeLon)}"), r.scan.epochSecond + 900)
                }
                val p = home ?: return missing("Location not set")
                val tables = storms.filter { it.scan.epochSecond <= now + 60 &&
                    MapMath.km(p[0], p[1], it.lat, it.lon) <= STORM_COVER_KM }
                    .groupBy { it.site }.values.map { group -> group.maxBy { it.scan } }
                if (tables.isEmpty()) return missing("No nearby scan")
                val fresh = tables.filter { it.scan.epochSecond + 900 > now }
                val source = "Radar · ${formatPoint(p[0], p[1])}"
                if (fresh.isEmpty()) return listOf(stale(source))
                val nearest = fresh.flatMap { t -> t.cells.map { cell ->
                    val km = MapMath.km(p[0], p[1], cell.lat, cell.lon)
                    RuleSample(km, "km", t.scan.epochSecond, "${t.site} · $source",
                        if (km < 1) "" else compass(p[0], p[1], cell.lat, cell.lon))
                } }.minByOrNull { it.value } ?: return missing("No tracked cells")
                return slot(nearest, nearest.at + 900)
            }
        }
    }
}
