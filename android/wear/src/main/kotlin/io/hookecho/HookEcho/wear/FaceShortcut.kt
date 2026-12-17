package io.hookecho.HookEcho.wear

import android.app.PendingIntent
import android.content.Intent
import androidx.wear.watchface.complications.data.ComplicationData
import androidx.wear.watchface.complications.data.ComplicationType
import androidx.wear.watchface.complications.data.PlainComplicationText
import androidx.wear.watchface.complications.data.ShortTextComplicationData
import androidx.wear.watchface.complications.datasource.ComplicationRequest
import androidx.wear.watchface.complications.datasource.SuspendingComplicationDataSourceService

/** Static shortcuts stay usable without a current snapshot. No polling or phone requests. */
abstract class FaceShortcut(private val label: String, private val screen: String) :
    SuspendingComplicationDataSourceService() {
    override suspend fun onComplicationRequest(request: ComplicationRequest) =
        shortcut(request.complicationType, true)

    override fun getPreviewData(type: ComplicationType) = shortcut(type, false)

    private fun shortcut(type: ComplicationType, active: Boolean): ComplicationData? {
        if (type != ComplicationType.SHORT_TEXT) return null
        fun text(value: String) = PlainComplicationText.Builder(value).build()
        val builder = ShortTextComplicationData.Builder(text(label), text("Open HookEcho $label"))
            .setTitle(text("Open"))
        if (active) {
            // Extras alone do not distinguish pending intents.
            val intent = Intent(this, MapActivity::class.java)
                .setAction("$packageName.shortcut.$screen")
                .putExtra(MapActivity.EXTRA_SCREEN, screen)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            builder.setTapAction(PendingIntent.getActivity(this, 0, intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        }
        return builder.build()
    }
}

class RadarShortcut : FaceShortcut("Radar", MapActivity.SCREEN_RADAR)
class TodayShortcut : FaceShortcut("Today", MapActivity.SCREEN_TODAY)
class AlertsShortcut : FaceShortcut("Alerts", MapActivity.SCREEN_ALERTS)
class RainShortcut : FaceShortcut("Rain", MapActivity.SCREEN_RAIN)
class GaugesShortcut : FaceShortcut("Gauges", MapActivity.SCREEN_GAUGES)
class ForecastShortcut : FaceShortcut("Models", MapActivity.SCREEN_FORECAST)
