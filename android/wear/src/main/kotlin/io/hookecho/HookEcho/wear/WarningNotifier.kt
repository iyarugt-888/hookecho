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
 * warnings (not watches or advisories), each only once: the NWS sends an update every few minutes
 * under a new id, so a warning is known by its VTEC event ([Alert.key]) and an update only changes the
 * notification already there. It buzzes again when the NWS raises the damage threat. What was notified
 * is kept, pruned to what is still in force, so the list stays as short as the alerts themselves.
 */
object WarningNotifier {
    private const val CHANNEL = "warnings"
    private const val PREFS = "warning_notifier"
    private const val SEEN = "seen"
    /** The message a notification shows, to tell an update from a repeat. */
    private const val MESSAGE = "hookecho.alert"

    /** What to remember of a told warning: its key, and each damage threat up to the one it had. */
    private fun marks(a: Alert, threat: Int = a.threat): List<String> = listOf(a.key) + (1..threat).map { "${a.key}^$it" }

    /** Warnings in [alerts] not yet in [seen], most severe first, once each. Older versions kept message ids. */
    fun fresh(alerts: List<Alert>, seen: Set<String>): List<Alert> =
        NwsAlerts.rank(alerts).filter { it.event.endsWith("Warning") && !it.ended && (it.id !in seen && it.key !in seen || it.threat > 0 && marks(it).last() !in seen) }
            .sortedByDescending { it.threat }.distinctBy { it.key }.let(NwsAlerts::rank)

    /** What to keep after a refresh: everything notified that is still in force. */
    fun keep(alerts: List<Alert>, seen: Set<String>, notified: List<Alert>): Set<String> {
        val live = alerts.filter { !it.ended }
        return (seen intersect live.flatMap { marks(it, 2) + it.id }.toSet()) + notified.flatMap { marks(it) } +
            // Told under its message id by an older version: known by its key from here on.
            live.filter { it.id in seen }.map { it.key }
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
        for (a in new) post(context, a, again = false)
        // An update moves the end and the area. One swiped away stays away.
        val shown = nm.activeNotifications.associate { it.id to it.notification.extras.getString(MESSAGE) }
        val told = new.map { it.key }.toSet()
        if (enabled) for (a in NwsAlerts.rank(alerts).filter { !it.ended && it.key !in told }.distinctBy { it.key })
            shown[a.key.hashCode()]?.let { if (it != a.id) post(context, a, again = true) }
        // With notifications off nothing is marked seen, so turning them on later still tells.
        p.edit().putStringSet(SEEN, retained).apply()
    }

    private fun allowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun post(context: Context, a: Alert, again: Boolean) {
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
            .setOnlyAlertOnce(again)
            .addExtras(android.os.Bundle().apply { putString(MESSAGE, a.id) })
            .build()
        nm.notify(a.key.hashCode(), n)
    }
}
