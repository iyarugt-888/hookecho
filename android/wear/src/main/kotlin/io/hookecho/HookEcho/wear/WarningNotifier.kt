package io.hookecho.HookEcho.wear

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.app.Notification

/**
 * Buzzes the watch once for each new warning in force at "me", from either point refresh. Only
 * warnings (not watches or advisories), each only once: the ids already notified are kept, pruned
 * to the ones still in force, so the list stays as short as the alerts themselves.
 */
object WarningNotifier {
    private const val CHANNEL = "warnings"
    private const val PREFS = "warning_notifier"
    private const val SEEN = "seen"

    /** Warnings in [alerts] not yet in [seen], most severe first. */
    fun fresh(alerts: List<Alert>, seen: Set<String>): List<Alert> =
        NwsAlerts.rank(alerts).filter { it.event.endsWith("Warning") && it.id !in seen }

    /** The ids to keep after a refresh: everything notified that is still in force. */
    fun keep(alerts: List<Alert>, seen: Set<String>, notified: List<Alert>): Set<String> {
        val live = alerts.map { it.id }.toSet()
        return (seen intersect live) + notified.map { it.id }
    }

    /** "Tornado Warning" over "Until 4:45 pm · Oklahoma County": a notification's two lines. */
    fun text(a: Alert, now: java.time.Instant = java.time.Instant.now()): Pair<String, String> =
        a.event to listOf(WatchTime.expiry(a.expires, now), a.area).filter { it.isNotBlank() }.joinToString(" · ")

    /** Notify the fresh warnings in [alerts] (the ones at "me") when the setting allows it. */
    @Synchronized
    fun check(context: Context, settings: WatchSettings, alerts: List<Alert>) {
        val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val seen = p.getStringSet(SEEN, emptySet()).orEmpty()
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val enabled = settings.notifyWarnings && allowed(context) && nm.areNotificationsEnabled() &&
            nm.getNotificationChannel(CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
        val new = if (enabled) fresh(alerts, seen) else emptyList()
        val retained = keep(alerts, seen, new)
        // Only a verified point response reaches here. A failed fetch cannot retract a warning.
        for (id in seen - retained) nm.cancel(id.hashCode())
        for (a in new) post(context, a)
        // With notifications off nothing is marked seen, so turning them on later still tells.
        p.edit().putStringSet(SEEN, retained).apply()
    }

    private fun allowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun post(context: Context, a: Alert) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        if (nm.getNotificationChannel(CHANNEL) == null) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, "Warnings at your location", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "A new NWS warning covers your location"
                    enableVibration(true)
                    vibrationPattern = longArrayOf(0, 400, 200, 400)
                },
            )
        }
        val open = PendingIntent.getActivity(
            context,
            93,
            MapActivity.alertsIntent(context),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val (title, body) = text(a)
        val n = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_radar)
            .setContentTitle("NWS · $title")
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(listOf(body, a.headline, a.instruction).filter { it.isNotBlank() }.joinToString("\n\n")))
            .setColor(NwsAlerts.color(a.event))
            .setCategory(Notification.CATEGORY_ALARM)
            .setContentIntent(open)
            .apply {
                a.expires?.let { setTimeoutAfter((it.toEpochMilli() - System.currentTimeMillis()).coerceAtLeast(1)) }
            }
            .setAutoCancel(true)
            .build()
        nm.notify(a.id.hashCode(), n)
    }
}
