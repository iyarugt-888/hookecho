package io.hookecho.HookEcho.wear

import java.time.Instant

internal data class TemperatureSample(val text: String, val point: String, val expires: Instant)

/** A model value at the tile point, never presented as an observation or a GPS reading. */
internal fun PhoneForecast.temperature(now: Instant): TemperatureSample? {
    if (generated > now || !done) return null
    val line = lines.firstOrNull { it.model == "hrrr" && it.product == "t2m" } ?: return null
    val run = line.run ?: return null
    if (run > now || line.times.isEmpty() || line.unit !in setOf("°F", "°C")) return null
    val index = ChartMath.nearest(line.times, now.epochSecond)
    val at = Instant.ofEpochSecond(line.times[index])
    val until = minOf(run.plusSeconds(21600), at.plusSeconds(2700))
    if (now < at.minusSeconds(2700) || now >= until) return null
    val value = line.values.getOrNull(index)?.takeIf { it.isFinite() } ?: return null
    return TemperatureSample(ChartMath.format(value, line.unit, 0), formatPoint(lat, lon), until)
}

class TodayTemperatureComplication : TemperatureComplication() {
    override val title = "Temp"
    override val code = 96
}

class ChanceComplication : TemperatureComplication() {
    override val title = "Precip"
    override val code = 97
    override val screen = MapActivity.SCREEN_PRECIP
}

class PeakChanceComplication : TemperatureComplication() {
    override val title = "6h peak"
    override val code = 98
    override val screen = MapActivity.SCREEN_PRECIP
}

internal enum class StationMetric { Gust, Dew, Pressure }

internal fun TodayData.stationSample(now: Long, metric: StationMetric, settings: WatchSettings): TemperatureSample? {
    val report = current(now)?.takeIf { it.at + 5400 > now } ?: return null
    val value = when (metric) {
        StationMetric.Gust -> report.gust?.let { formatKnots((it / 1.852).toFloat(), settings.speedUnit) }
        StationMetric.Dew -> report.dew?.let { settings.degrees(it * 1.8 + 32) }
        StationMetric.Pressure -> pressureTrend()?.let { "%+.1f".format(java.util.Locale.US, it) }
    } ?: return null
    return TemperatureSample(value, station + " · " + WatchTime.time(Instant.ofEpochSecond(report.at)),
        Instant.ofEpochSecond(report.at + 5400))
}

class GustComplication : TemperatureComplication() {
    override val title = "Gust"
    override val code = 101
    override val metric = StationMetric.Gust
}
class DewComplication : TemperatureComplication() {
    override val title = "Dew"
    override val code = 102
    override val metric = StationMetric.Dew
}
class PressureComplication : TemperatureComplication() {
    override val title = "Δ3h hPa"
    override val code = 103
    override val metric = StationMetric.Pressure
}

class WindComplication : TemperatureComplication() {
    override val title = "Wind"
    override val code = 94
}

open class TemperatureComplication : StatefulComplication() {
    internal open val metric: StationMetric? = null
    protected open val title = "HRRR"
    override val code = 92
    override val icon: Int? = null
    override val screen: String get() =
        if (code == 92) MapActivity.SCREEN_TEMPERATURE else MapActivity.SCREEN_TODAY
    private val kind get() = if (metric == null && code != 104) "forecast" else "observed"
    override val example get() = reading(TemperatureSample(when(code){104 -> "8.2 ft";101 -> "20 kt";102 -> "12°C";103 -> "+1.2";97 -> "40%";98 -> "70%";94 -> "8 kt";else -> "36°F"}, "35.47, -97.52", Instant.MAX))

    private fun sample(now: Instant): TemperatureSample? {
        if (code == 104) return GaugePins.read(this)
        if (code != 92) {
            val data = TodayStore.read(this, TodayStore.selected(this) ?: return null) ?: return null
            metric?.let { return data.stationSample(now.epochSecond, it, WatchSettings.load(this)) }
            val field = when (code) {
                97 -> TodayField.CHANCE
                98 -> TodayField.PEAK
                94 -> TodayField.WIND
                else -> TodayField.TEMP
            }
            return data.sample(now.epochSecond, field, WatchSettings.load(this))
        }
        PhoneData.load(this)
        return PhoneData.background.value?.temperature(now)
    }

    private fun reading(s: TemperatureSample) = FaceReading(ReadingState.Reading, s.text, title, "${s.text} · ${s.point}",
        "$title $kind", "$title $kind · ${s.text} · ${s.point}")

    override fun slots(now: Instant): List<FaceSlot> {
        val open = when (code) { 104 -> "Open Gauges"; 92 -> "Open Forecast"; else -> "Open Today" }
        val s = sample(now) ?: return listOf(FaceSlot(FaceReading(ReadingState.Missing, "No data", title,
            "No current reading", "$title $kind", "$title $kind unavailable. $open to refresh."), null))
        return listOf(FaceSlot(reading(s), s.expires), FaceSlot(FaceReading(ReadingState.Stale, "Stale", title,
            "Out of date · ${s.point}", "$title $kind", "$title $kind is out of date. ${s.point}. $open to refresh."), null))
    }
}
