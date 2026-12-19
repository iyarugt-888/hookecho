package io.hookecho.HookEcho.wear

import android.app.PendingIntent
import android.content.Intent
import androidx.wear.watchface.complications.data.*
import androidx.wear.watchface.complications.datasource.ComplicationRequest
import androidx.wear.watchface.complications.datasource.SuspendingComplicationDataSourceService
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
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
class WindComplication : TemperatureComplication() {
    override val title = "Wind"
    override val code = 94
}

open class TemperatureComplication : SuspendingComplicationDataSourceService() {
    protected open val title = "HRRR"
    protected open val code = 92
    protected open val screen: String get() =
        if (code == 92) MapActivity.SCREEN_TEMPERATURE else MapActivity.SCREEN_TODAY
    override suspend fun onComplicationRequest(request: ComplicationRequest): ComplicationData? {
        val sample = withContext(Dispatchers.IO) {
            if (code != 92) {
                val p = TodayStore.selected(this@TemperatureComplication) ?: return@withContext null
                val data = TodayStore.read(this@TemperatureComplication, p) ?: return@withContext null
                val field = when (code) {
                    97 -> TodayField.CHANCE
                    98 -> TodayField.PEAK
                    94 -> TodayField.WIND
                    else -> TodayField.TEMP
                }
                return@withContext data.sample(Instant.now().epochSecond, field, WatchSettings.load(this@TemperatureComplication))
            }
            PhoneData.load(this@TemperatureComplication)
            PhoneData.background.value?.temperature(Instant.now())
        } ?: return NoDataComplicationData()
        return render(request.complicationType, sample)
    }

    override fun getPreviewData(type: ComplicationType): ComplicationData? =
        render(type, TemperatureSample(when(code){97 -> "40%";98 -> "70%";94 -> "8 kt";else -> "36°F"}, "35.47, -97.52", Instant.MAX))

    private fun render(type: ComplicationType, sample: TemperatureSample): ComplicationData? {
        fun text(s: String) = PlainComplicationText.Builder(s).build()
        val tap = PendingIntent.getActivity(this, code,
            Intent(this, MapActivity::class.java)
                .setAction("$packageName.complication.$code")
                .putExtra(MapActivity.EXTRA_SCREEN, screen)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val desc = text("$title forecast · ${sample.text} · ${sample.point}")
        val valid = if (sample.expires == Instant.MAX) TimeRange.ALWAYS else TimeRange.before(sample.expires)
        return when (type) {
            ComplicationType.SHORT_TEXT -> ShortTextComplicationData.Builder(text(sample.text), desc)
                .setTitle(text(title)).setValidTimeRange(valid).setTapAction(tap).build()
            ComplicationType.LONG_TEXT -> LongTextComplicationData.Builder(desc, desc)
                .setValidTimeRange(valid).setTapAction(tap).build()
            else -> null
        }
    }
}
