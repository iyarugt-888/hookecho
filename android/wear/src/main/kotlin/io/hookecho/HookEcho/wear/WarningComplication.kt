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
internal data class PointWarning(val event: String, val until: Instant, val alertId: String? = null) {
    companion object {
        fun top(alerts: List<Alert>, checked: Instant): PointWarning? {
            val warning = NwsAlerts.rank(alerts).firstOrNull {
                it.event.endsWith("Warning") && (it.expires ?: Instant.MAX) > checked
            } ?: return null
            return PointWarning(warning.event, minOf(warning.expires ?: Instant.MAX, checked.plusSeconds(900)), warning.id)
        }
    }
}

class WarningComplication : SuspendingComplicationDataSourceService() {
    companion object {
        private const val CACHE = "nws_point_warning"

        internal fun current(context: Context): PointWarning? {
            val app = context.applicationContext
            val settings = WatchSettings.load(app)
            val fix = if (settings.locationMode == LocationMode.Auto) currentFix(app) else null
            val home = settings.home(fix?.let { doubleArrayOf(it.lat, it.lon) }) ?: return null
            val prefs = app.getSharedPreferences(CACHE, Context.MODE_PRIVATE)
            val point = NwsAlerts.pointUrl(home[0], home[1])
            val data = prefs.all
            if (point != data["point"]) return null
            val event = data["event"] as? String ?: return null
            val expires = Instant.ofEpochSecond(data["until"] as? Long ?: 0)
            val until = fix?.let { minOf(expires, Instant.ofEpochMilli(it.measured + 900_000)) } ?: expires
            val now = Instant.now()
            val requested = data["requested"] as? Long ?: return null
            if (now.toEpochMilli() < requested || now.toEpochMilli() - requested >= 900_000L) return null
            return if (until <= now) null else PointWarning(event, until, data["alertId"] as? String)
        }

        fun refresh(context: Context) {
            runCatching { androidx.wear.tiles.TileService.getUpdater(context).requestUpdate(RadarTileService::class.java) }
            runCatching {
                ComplicationDataSourceUpdateRequester.create(context, ComponentName(context, WarningComplication::class.java))
                    .requestUpdateAll()
            }
            PinTile.refresh(context)
            // The map calls this when the home point moves, which moves the storm distance too.
            NearestStormComplication.refresh(context)
        }

        @Synchronized
        fun publish(context: Context, pointUrl: String, alerts: List<Alert>, requested: Instant) {
            val prefs = context.getSharedPreferences(CACHE, Context.MODE_PRIVATE)
            // A worker and the open map can finish out of order. Check the current
            // point and preferences after the fetch, before either surface sees it.
            val settings = WatchSettings.load(context)
            val home = settings.home(if (settings.locationMode == LocationMode.Auto) autoPosition(context) else null)
                ?: return
            if (pointUrl != NwsAlerts.pointUrl(home[0], home[1])) return
            val now = Instant.now()
            if (requested > now || requested <= now.minusSeconds(900)) return
            val previous = prefs.getLong("requested", 0L)
            if (previous in requested.toEpochMilli()..now.toEpochMilli()) return
            val active = alerts.filter { (it.expires ?: Instant.MAX) > now }
            val warning = PointWarning.top(active, requested)
            prefs.edit().putString("alertId", warning?.alertId).putLong("requested", requested.toEpochMilli()).putString("point", pointUrl)
                .putString("event", warning?.event).putLong("until", warning?.until?.epochSecond ?: 0).apply()
            runCatching { WarningNotifier.check(context, settings, active) }
            refresh(context)
        }
    }

    override suspend fun onComplicationRequest(request: ComplicationRequest): ComplicationData? {
        val warning = withContext(Dispatchers.IO) {
            current(applicationContext)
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
