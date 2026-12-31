package io.hookecho.HookEcho

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews
import java.io.File

/**
 * Home-screen widget: what is currently warned at your saved locations, and a tap that opens the
 * app on the first one.
 *
 * Pure Kotlin — the widget cannot host the Rust renderer, so it shows text rather than a radar
 * snapshot. It reuses [Nws], which means it works with the background service switched off; the
 * service just pushes an extra refresh whenever it polls.
 */
class AlertWidget : AppWidgetProvider() {
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
        // Network on the main thread would crash; goAsync keeps the broadcast alive meanwhile.
        val pending = goAsync()
        Thread {
            runCatching { render(context, manager, ids) }
            pending.finish()
        }.start()
    }

    private fun render(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val watched = Nws.watched(context.filesDir)
        val results = watched.flatMap { place ->
            widgetAnswer(place.name, runCatching { Nws.answerAt(place.lat, place.lon) }.getOrNull())
        }
        val now = System.currentTimeMillis()
        val summary = widgetSummary(results, now) { AlertPoll.clock(context, it) }
        var text = summary.text
        // The storm caption is supplemental. It never determines warning status.
        runCatching {
            File(context.filesDir, RadarWidget.CAPTION).takeIf { it.exists() }?.readText()?.trim()
        }.getOrNull()?.takeIf { it.isNotEmpty() }?.let { text = "$text\n$it" }
        // Tapping opens the app at the first watched point (site left empty: keep the current
        // radar, just fly there), same deep-link string the notifications use.
        val intent = Intent(context, MainActivity::class.java)
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        watched.firstOrNull()?.let {
            intent.putExtra(MainActivity.EXTRA_GOTO, ",%.4f,%.4f,9".format(java.util.Locale.US, it.lon, it.lat))
        }
        val tap = PendingIntent.getActivity(
            context, 0, intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val views = RemoteViews(context.packageName, R.layout.widget_alerts).apply {
            val status = if (summary.incomplete) "Partial check" else "HookEcho"
            val time = android.text.format.DateUtils.formatDateTime(context, now,
                android.text.format.DateUtils.FORMAT_SHOW_TIME or android.text.format.DateUtils.FORMAT_SHOW_DATE)
            setTextViewText(R.id.widget_alerts_header, "$status · $time")
            setTextViewText(R.id.widget_alerts_text, text)
            setOnClickPendingIntent(R.id.widget_alerts_root, tap)
        }
        for (id in ids) manager.updateAppWidget(id, views)
    }

    companion object {
        /** Re-render every placed widget now (called by the service after each poll). */
        @JvmStatic
        fun refresh(context: Context) {
            val manager = AppWidgetManager.getInstance(context)
            val ids = manager.getAppWidgetIds(ComponentName(context, AlertWidget::class.java))
            if (ids.isEmpty()) return
            context.sendBroadcast(
                Intent(context, AlertWidget::class.java)
                    .setAction(AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                    .putExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS, ids)
            )
        }
    }
}

/** What [body] says of a place, and a null beside it when any of that could not be read: that may be a warning. */
internal fun widgetAnswer(name: String, body: String?): List<Pair<String, List<Nws.Alert>?>> = runCatching {
    listOfNotNull(name to Nws.parseAlerts(body!!), (name to null).takeIf { !Nws.complete(body) })
}.getOrElse { listOf(name to null) }

internal data class WidgetSummary(val text: String, val incomplete: Boolean)

/** A failed point must neither erase other warnings nor imply an all-clear. */
internal fun widgetSummary(
    results: List<Pair<String, List<Nws.Alert>?>>,
    now: Long,
    clock: (Long) -> String,
): WidgetSummary {
    if (results.isEmpty()) return WidgetSummary("No saved locations yet", false)
    val incomplete = results.any { (_, alerts) -> alerts == null || alerts.any { it.expiredAt(now) && !it.runsOut } }
    val lines = results.flatMap { (name, alerts) ->
        val replaced = alerts.orEmpty().flatMap { it.replaces }.toSet()
        alerts.orEmpty().filterNot { it.cancelled || it.expiredAt(now) || it.id in replaced }
            .map { it to name }
    }.sortedByDescending { it.first.tier }.map { (alert, name) ->
        val expiry = alert.expiresAt?.let { " · expires ${clock(it)}" }.orEmpty()
        "${alert.event} — $name$expiry"
    }.distinct()
    val text = when {
        lines.isNotEmpty() -> lines.take(4).joinToString("\n")
        incomplete -> "Could not verify all locations"
        else -> "No active alerts at saved points"
    }
    return WidgetSummary(text, incomplete)
}
