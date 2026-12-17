package io.hookecho.HookEcho.wear

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material.Text
import io.hookecho.HookEcho.PointLink
import java.time.*
import java.time.format.DateTimeFormatter
import java.time.format.ResolverStyle
import java.util.Locale

internal val rainFields =
    PointLink.rain.associateWith {
        if (it == "preciprate") "Rain rate" else "Rain · ${it.removePrefix("qpe").dropLast(1)} h"
    }

internal fun rainDescription(field: String) =
    if (field == "preciprate") "MRMS · mm/hr" else "Pass 2 · mm"

internal fun rainfallRows(
    start: View,
    site: String,
    load: (WeatherKey) -> Unit,
    outlook: () -> Unit,
) =
    buildList<Row> {
        add { Text("Rain maps", color = Color(0xff65ead1), fontSize = 14.sp) }
        weatherReading("Rain rate", "MRMS · mm/hr") {
            load(WeatherKey(start, site, "mrms", "preciprate"))
        }
        weatherReading("Flood outlook", "WPC · days 1–5", outlook)
        info("Gauge-corrected estimates · delayed")
        for (field in PointLink.accumulation) weatherReading(
            rainFields.getValue(field),
            rainDescription(field),
        ) {
            load(WeatherKey(start, site, "mrms", field))
        }
        info("CONUS · liquid equivalent. Each map uses its own timestamp.")
    }

internal fun wpcRows(start: View, site: String, load: (WeatherKey) -> Unit) =
    buildList<Row> {
        add { Text("WPC", color = Color(0xff65ead1), fontSize = 14.sp) }
        for (d in 1..5) weatherReading("Day $d", "Excess rain · 500 km") {
            load(WeatherKey(start, site, "wpc", "ero", "wpc", day = d))
        }
        info("Risk of exceeding flash flood guidance. Check official warnings separately.")
    }

// The WPC feature carries a UTC interval, e.g. 16Z 08/01/26 - 12Z 08/02/26.
private val wpcClock =
    DateTimeFormatter.ofPattern("HH'Z' MM/dd/uu", Locale.US).withResolverStyle(ResolverStyle.STRICT)

internal fun localOutlook(
    raw: String,
    zone: ZoneId = ZoneId.systemDefault(),
    now: Instant = Instant.now(),
): String {
    val risk =
        raw.lineSequence()
            .firstOrNull { it.startsWith("Risk: ") }
            ?.removePrefix("Risk: ")
            ?.takeIf { it.isNotBlank() } ?: "Risk unavailable"
    val times = raw.substringAfter("Valid: ", "").trim().split(Regex("\\s*[-–]\\s*"))
    val span =
        runCatching {
                require(times.size == 2)
                val (from, until) =
                    times.map { LocalDateTime.parse(it, wpcClock).toInstant(ZoneOffset.UTC) }
                require(until > from)
                val label =
                    when {
                        now >= until -> "Expired"
                        now < from -> "Upcoming"
                        else -> "Valid"
                    }
                "$label\n" + WatchTime.date(from, zone) + " – " + WatchTime.date(until, zone)
            }
            .getOrDefault("Validity unavailable")
    return "$risk\n$span"
}

// An amount belongs to the full hour ending at the line's timestamp. Keep missing
// differences as gaps even if the probability forecast is unavailable.
internal fun ForecastLine.rainChart(now: Long, hours: Int, metric: Boolean): ChartSeries? {
    if (product != HOURLY_PRECIP || unit != "mm" || times.size != values.size) return null
    val until = now - now % 3600 + hours * 3600L
    val indices = times.indices.filter { times[it] in now + 1..until }
    val amounts =
        indices.map { i ->
            values[i]?.takeIf { it.isFinite() && it >= 0 }?.let { if (metric) it else it / 25.4 }
        }
    if (amounts.none { it != null }) return null
    return ChartSeries("1 h", 0xff65ead1, indices.map { times[it] }.toLongArray(), amounts, 3600)
}

internal fun SpeedUnit.fromKmh(value: Double?) =
    value?.let {
        when (this) {
            SpeedUnit.Knots -> it / 1.852
            SpeedUnit.MilesPerHour -> it / 1.609344
            SpeedUnit.MetresPerSecond -> it / 3.6
        }
    }
