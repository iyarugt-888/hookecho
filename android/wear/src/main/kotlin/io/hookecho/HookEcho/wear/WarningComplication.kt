package io.hookecho.HookEcho.wear

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import androidx.wear.watchface.complications.data.*
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import androidx.wear.watchface.complications.datasource.ComplicationRequest
import androidx.wear.watchface.complications.datasource.SuspendingComplicationDataSourceService
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.time.Instant

/** Positive reports only. Absence of data cannot establish safety. */
internal data class PointWarning(val event: String, val until: Instant) {
    companion object {
        fun top(alerts: List<Alert>, checked: Instant): PointWarning? {
            val warning = NwsAlerts.rank(alerts).firstOrNull {
                it.event.endsWith("Warning") && (it.expires ?: Instant.MAX) > checked
            } ?: return null
            return PointWarning(warning.event, minOf(warning.expires ?: Instant.MAX, checked.plusSeconds(900)))
        }
    }
}

class WarningComplication : SuspendingComplicationDataSourceService() {
    companion object {
        private const val CACHE = "nws_point_warning"

        fun refresh(context: Context) {
            runCatching {
                ComplicationDataSourceUpdateRequester.create(context, ComponentName(context, WarningComplication::class.java))
                    .requestUpdateAll()
            }
            // The map calls this when the home point moves, which moves the storm distance too.
            NearestStormComplication.refresh(context)
        }

        @Synchronized
        fun publish(context: Context, pointUrl: String, alerts: List<Alert>, requested: Instant) {
            val prefs = context.getSharedPreferences(CACHE, Context.MODE_PRIVATE)
            if (requested.toEpochMilli() < prefs.getLong("requested", 0L)) return
            val warning = PointWarning.top(alerts, requested)
            prefs.edit().putLong("requested", requested.toEpochMilli()).putString("point", pointUrl)
                .putString("event", warning?.event).putLong("until", warning?.until?.epochSecond ?: 0).apply()
            refresh(context)
        }
    }

    override suspend fun onComplicationRequest(request: ComplicationRequest): ComplicationData? {
        val warning = withContext(Dispatchers.IO) {
            val app = applicationContext
            val home = WatchSettings.load(app).home(autoPosition(app)) ?: return@withContext null
            val prefs = getSharedPreferences(CACHE, Context.MODE_PRIVATE)
            val point = NwsAlerts.pointUrl(home[0], home[1])
            val data = prefs.all
            if (point != data["point"]) return@withContext null
            val event = data["event"] as? String ?: return@withContext null
            val until = Instant.ofEpochSecond(data["until"] as? Long ?: 0)
            if (until <= Instant.now()) null else PointWarning(event, until)
        } ?: return NoDataComplicationData()
        return render(request.complicationType, warning)
    }

    override fun getPreviewData(type: ComplicationType): ComplicationData? =
        render(type, PointWarning("Flood Warning", Instant.MAX))

    private fun render(type: ComplicationType, warning: PointWarning): ComplicationData? {
        fun text(s: String) = PlainComplicationText.Builder(s).build()
        val desc = text("NWS · ${warning.event}")
        val tap = PendingIntent.getActivity(this, 93, MapActivity.alertsIntent(this),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val valid = if (warning.until == Instant.MAX) TimeRange.ALWAYS else TimeRange.before(warning.until)
        return when (type) {
            ComplicationType.SHORT_TEXT -> ShortTextComplicationData.Builder(text("Warning"), desc)
                .setTitle(text("NWS")).setValidTimeRange(valid).setTapAction(tap).build()
            ComplicationType.LONG_TEXT -> LongTextComplicationData.Builder(desc, desc)
                .setValidTimeRange(valid).setTapAction(tap).build()
            else -> null
        }
    }
}
