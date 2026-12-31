package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.*
import java.io.File
import java.time.Instant

class TodayTileService : ForecastTileService() {
    override val today = true
}

internal enum class TodayField { CHANCE, WIND, TEMP, PEAK }

internal fun TodayData.sample(now: Long, field: TodayField, s: WatchSettings): TemperatureSample? {
    if (!fresh(now)) return null
    val h = upcoming(now).firstOrNull()?.takeIf { it.at <= now } ?: return null
    val text =
        when (field) {
            TodayField.PEAK -> peakSix(now)?.chance
            TodayField.CHANCE -> h.pop?.let { "$it%" }
            TodayField.WIND -> h.mph?.let { formatKnots((it / 1.15077945).toFloat(), s.speedUnit) }
            TodayField.TEMP -> h.f?.takeIf { it.isFinite() }?.let {
                if (s.fahrenheit) ChartMath.format(it, "°F", 0)
                else ChartMath.format((it - 32) / 1.8, "°C", 0)
            }
        }
    return TemperatureSample(
        text ?: return null,
        formatPoint(point.lat, point.lon),
        Instant.ofEpochSecond(minOf(h.at + 3600, hourlyIssued + 10800)),
    )
}

internal object TodayTile {
    /** When the picture drawn at [now] stops being true: its station report, its forecast or its hour. Null when it says so already. */
    fun holdsUntil(d: TodayData?, now: Long): Instant? {
        d ?: return null
        val report = d.current(now)?.takeIf { it.c != null }?.let { it.at + 5400 }
        val hour = if (report != null) null else d.upcoming(now).firstOrNull()?.takeIf { it.at <= now && it.f != null }?.let { it.at + 3600 }
        return listOfNotNull(report, hour, (d.hourlyIssued + 10800).takeIf { d.fresh(now) }).minOrNull()?.takeIf { it > now }?.let(Instant::ofEpochSecond)
    }

    /** Draws it and says how long the drawing holds. */
    fun write(c: Context): Instant? {
        val d = TodayStore.selected(c)?.let { TodayStore.read(c, it) }
        val now = Instant.now().epochSecond
        val bitmap = render(d, WatchSettings.load(c), now)
        val tmp = File(c.filesDir, "today.tmp")
        tmp.outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
        check(tmp.renameTo(File(c.filesDir, "today.png")))
        return holdsUntil(d, now)
    }

    fun render(d: TodayData?, s: WatchSettings, now: Long): Bitmap {
        val bitmap = Bitmap.createBitmap(384, 384, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(android.graphics.Color.BLACK)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { textAlign = Paint.Align.CENTER }
        fun label(text: String, y: Int, size: Int, color: Long = Ink.TEXT, width: Int = 310) {
            paint.textSize = size.toFloat()
            paint.color = color.toInt()
            val shown =
                if (paint.measureText(text) > width)
                    text.take(paint.breakText(text, true, width - 22f, null)) + "…"
                else text
            canvas.drawText(shown, 192f, y.toFloat(), paint)
        }
        label("Today", 51, 23, s.accent.argb)
        if (d == null) {
            label("Open Today", 180, 36)
            label("Get weather from phone", 222, 23, Ink.QUIET)
            return bitmap
        }
        val obs = d.current(now)?.takeIf { it.c != null }
        val hours = d.window(now, s.tileHours)
        val h = hours.firstOrNull()?.takeIf { it.at <= now }
        label(formatPoint(d.point.lat, d.point.lon), 81, 21, Ink.QUIET, 248)
        label(s.degrees(obs?.c?.let { it * 1.8 + 32 } ?: h?.f), 146, 70)
        label(
            if (obs != null) d.station + " · " + WatchTime.time(Instant.ofEpochSecond(obs.at))
            else "Forecast · " + stamp(d.hourlyIssued),
            180,
            21,
            Ink.QUIET,
        )
        label(
            if (!d.fresh(now)) "Forecast stale"
            else h?.text?.ifBlank { "Hourly precip" } ?: "Hourly precip",
            215,
            25,
            if (d.fresh(now)) Ink.TEXT else Ink.CAUTION,
        )
        val spacing = 276f / s.tileHours
        if (s.tileMetric != TileMetric.Rain) {
            val chart = s.tileMetric.series(d, now, s, s.tileHours)
            val values = chart.series.values.filterNotNull()
            val low = values.minOrNull() ?: 0.0
            val high = values.maxOrNull() ?: 0.0
            var previous: Pair<Float, Float>? = null
            paint.strokeWidth = 4f
            paint.color = s.tileMetric.tint.toInt()
            chart.series.values.forEachIndexed { i, value ->
                if (value == null) previous = null
                else {
                    val x = 54f + (i + .5f) * spacing
                    val y = if (high == low) 255f else 277f - ((value - low) * 44 / (high - low)).toFloat()
                    previous?.let { canvas.drawLine(it.first, it.second, x, y, paint) }
                    canvas.drawCircle(x, y, 4f, paint)
                    previous = x to y
                }
            }
            val range = if (values.isEmpty()) "Unavailable" else
                ChartMath.format(low, chart.unit, 0) + " – " + ChartMath.format(high, chart.unit, 0)
            label("${s.tileHours} h ${chart.title}", 308, 21, s.tileMetric.tint, 250)
            label(if (values.size in 1 until s.tileHours) "Partial · $range" else range, 338, 20, Ink.QUIET, 210)
            return bitmap
        }
        for (v in hours) {
            val i = (v.at / 3600 - now / 3600).toInt()
            val x = 54f + (i + .15f) * spacing
            paint.color =
                if (v.pop == null) Ink.LINE.toInt()
                else if (v.pop >= s.rainThreshold) s.accent.argb.toInt() else Ink.MUTED.toInt()
            canvas.drawRoundRect(x, 276f - (v.pop ?: 0) * .46f, x + spacing * .7f, 281f, 4f, 4f, paint)
        }
        val peak = hours.filter { it.pop != null }.maxByOrNull { it.pop!! }
        val caption = when {
            hours.none { it.pop != null } -> "No hourly chances"
            !d.fresh(now) -> "Cached · ${s.tileHours} h precip"
            hours.count { it.pop != null } != s.tileHours -> "Partial · peak ${peak?.chance}"
            else -> "${s.tileHours} h peak ${peak?.chance} · ≥${s.rainThreshold}%"
        }
        label(caption, 312, 21, width = 260)
        val timing = when {
            hours.isEmpty() -> "Open Today to refresh"
            !d.fresh(now) -> "Open Today to refresh"
            hours.any { (it.pop ?: -1) >= s.rainThreshold } -> hours.rainSummary(s.rainThreshold)
            peak != null -> "Peak · " + peak.clock
            else -> "Open Today for details"
        }
        label(timing, 341, 20, Ink.QUIET, 213)
        return bitmap
    }
}
