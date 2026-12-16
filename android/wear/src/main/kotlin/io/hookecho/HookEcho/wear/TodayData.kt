package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.DailyPoint
import java.time.*
import kotlin.math.*
import org.json.JSONObject

internal data class OutlookHour(
    val at: Long,
    val f: Double?,
    val pop: Int?,
    val text: String,
    val mph: Double?,
    val dir: Double?,
    val day: Boolean,
) {
    fun date(zone: ZoneId = ZoneId.systemDefault()) =
        Instant.ofEpochSecond(at).atZone(zone).toLocalDate()

    val clock
        get() = WatchTime.day(Instant.ofEpochSecond(at))

    val chance
        get() = pop?.let { "$it%" } ?: "—"
}

internal data class StationReading(
    val at: Long,
    val c: Double?,
    val dew: Double?,
    val rh: Double?,
    val kmh: Double?,
    val gust: Double?,
    val dir: Double?,
    val pa: Double?,
)

internal data class TodayData(
    val point: DailyPoint,
    val fetched: Long,
    val source: String,
    val issued: Long,
    val hourlyIssued: Long,
    val hours: List<OutlookHour>,
    val periods: List<OutlookHour>,
    val station: String,
    val obs: List<StationReading>,
) {
    fun upcoming(now: Long) = hours.filter { it.at + 3600 > now }.take(48)

    fun current(now: Long) = obs.lastOrNull()?.takeIf { now - it.at in 0..5400 }

    fun fresh(now: Long) = now - hourlyIssued in 0..10799

    /** Include the current hour, keeping gaps in their original time slots. */
    fun window(now: Long, count: Int): List<OutlookHour> {
        val start = now - now % 3600
        return upcoming(now).takeWhile { it.at < start + count * 3600 }
    }

    fun pressureTrend(): Double? {
        val last = obs.lastOrNull() ?: return null
        val target = last.at - 10800
        val past =
            obs.filter { it.pa != null && abs(it.at - target) <= 1800 }
                .minByOrNull { abs(it.at - target) } ?: return null
        return ((last.pa ?: return null) - requireNotNull(past.pa)) / 100
    }

    companion object {
        fun parse(p: DailyPoint, o: JSONObject, now: Long): TodayData? =
            runCatching {
                    require(p.matches(o) && o.getInt("v") == 1)
                    val at = o.getLong("now")
                    require(at in 1..now + 60)
                    val fc = o.optJSONObject("forecast")
                    val st = o.optJSONObject("station")
                    fun JSONObject.num(k: String, min: Double, max: Double) =
                        optDouble(k).takeIf { it in min..max }
                    fun rows(parent: JSONObject?, k: String, max: Int): List<JSONObject> {
                        val a = parent?.optJSONArray(k) ?: return emptyList()
                        require(a.length() <= max)
                        return (0 until a.length())
                            .mapNotNull { a.optJSONObject(it) }
                            .distinctBy { it.optLong("at") }
                            .sortedBy { it.optLong("at") }
                    }
                    fun periods(k: String, max: Int) =
                        rows(fc, k, max).mapNotNull {
                            val t = it.optLong("at")
                            if (t !in at - 86400..at + 8 * 86400) return@mapNotNull null
                            OutlookHour(
                                t,
                                it.num("f", -150.0, 160.0),
                                it.num("pop", 0.0, 100.0)?.roundToInt(),
                                it.optString("text").take(72),
                                it.num("mph", 0.0, 300.0),
                                it.num("dir", 0.0, 360.0),
                                it.optBoolean("day"),
                            )
                        }
                    val obs =
                        rows(st, "rows", 72)
                            .filter { it.optLong("at") in at - 86400..min(at, now) }
                            .map {
                                StationReading(
                                    it.getLong("at"),
                                    it.num("c", -100.0, 65.0),
                                    it.num("dew", -110.0, 65.0),
                                    it.num("rh", 0.0, 100.0),
                                    it.num("kmh", 0.0, 500.0),
                                    it.num("gust", 0.0, 500.0),
                                    it.num("dir", 0.0, 360.0),
                                    it.num("pa", 30000.0, 110000.0),
                                )
                            }
                    val xy = st?.optJSONArray("xy")
                    val distance =
                        if (
                            xy != null &&
                                xy.optDouble(0) in -180.0..180.0 &&
                                xy.optDouble(1) in -90.0..90.0
                        )
                            " · " +
                                MapMath.km(p.lat, p.lon, xy.getDouble(1), xy.getDouble(0))
                                    .roundToInt() +
                                " km"
                        else ""
                    val hours = periods("hourly", 168)
                    val daily = periods("daily", 14)
                    require(obs.isNotEmpty() || hours.isNotEmpty() || daily.isNotEmpty())
                    fun issue(k: String) =
                        (fc?.optLong(k, at) ?: at).also { require(it in 1..at + 60) }
                    TodayData(
                        p,
                        at,
                        fc?.optString("source").orEmpty(),
                        issue("issued"),
                        issue("hourlyIssued"),
                        hours,
                        daily,
                        st?.optString("id").orEmpty() + distance,
                        obs,
                    )
                }
                .getOrNull()
    }
}

internal fun rainLine(point: DailyPoint, forecasts: List<PhoneForecast>, now: Long) =
    forecasts
        .asSequence()
        .filter {
            it.done &&
                it.generated.epochSecond <= now &&
                it.lat in -90.0..90.0 &&
                it.lon in -180.0..180.0 &&
                DailyPoint.of(it.lat, it.lon) == point
        }
        .flatMap { it.lines.asSequence() }
        .filter { it.model == "hrrr" && it.run != null && now - it.run.epochSecond in 0..21599 }
        .mapNotNull { it.hourlyPrecip() }
        .maxByOrNull { it.run!! }

internal fun ForecastLine.amount(hour: OutlookHour) =
    values.getOrNull(times.indexOf(hour.at + 3600))

internal fun List<OutlookHour>.rainSummary(threshold: Int): String {
    val first = firstOrNull { (it.pop ?: -1) >= threshold }
    return if (first != null) first.clock + " · " + first.chance
    else
        maxOfOrNull { it.pop ?: -1 }?.takeIf { it >= 0 }?.let { "Peak $it% · available hours" }
            ?: "Chances unavailable"
}

internal fun WatchSettings.degrees(f: Double?) =
    f?.let { if (fahrenheit) "${it.roundToInt()}°F" else "${((it-32)/1.8).roundToInt()}°C" } ?: "—"
