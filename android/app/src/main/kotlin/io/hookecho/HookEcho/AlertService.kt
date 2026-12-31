package io.hookecho.HookEcho

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.IBinder

/**
 * Watches the user's saved markers for NWS alerts while the app is closed.
 *
 * Deliberately Kotlin-only, with no bridge back into Rust: `api.weather.gov/alerts/active?point=`
 * returns every alert covering a point with no geometry work, so the whole watcher is a fetch, a
 * JSON walk and a notification. The watch list is read from the same `settings.json` the app
 * writes (`markers[].name/lat/lon`, plus the `background_alerts` switch) — a shared file instead
 * of an IPC channel, since the service usually runs when the app does not.
 *
 * A foreground service, not WorkManager: a tornado warning that arrives on the OS's deferred
 * schedule is not a warning. The cost is the permanent notification, which is why this is opt-in.
 * [AlertWorker] is the safety net underneath it, not a replacement — both run the same check,
 * [AlertPoll].
 *
 * [AlertAlarm] is the third leg: an exact alarm is the one schedule Doze honours on time, so a
 * poll still lands when this service has been killed and WorkManager's 15-minute floor is too
 * slow to be a warning.
 */
open class AlertService : Service() {
    @Volatile private var running = false
        set(on) {
            field = on
            // The newest instance speaks for the class: an old one's onDestroy can land after its
            // replacement has started.
            if (on) alive = this else if (alive === this) alive = null
        }

    /** Its own method so a test can refuse the start the way Android 15 does. */
    protected open fun startForegroundNow(n: Notification) = startForeground(FOREGROUND_ID, n)

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (running) return START_STICKY
        createChannels(this)
        try {
            startForegroundNow(statusNotification(this))
        } catch (e: Exception) {
            // After Android 15's six-hour `dataSync` cap is spent, starting the foreground
            // service again is refused until the user opens the app. That refusal must not
            // crash the process: record it, stop, and leave the polls to [AlertAlarm] and
            // [AlertWorker].
            if (e !is IllegalStateException && e !is SecurityException) throw e
            markStoppedByOs(this)
            AlertPoll.update(this) {
                it.failed(Failure.START_REFUSED, Scheduler.SERVICE, System.currentTimeMillis())
            }
            showPaused(this)
            stopSelf()
            return START_NOT_STICKY
        }
        running = true
        clearStoppedByOs(this)
        manager(this).cancel(PAUSED_ID)
        Thread { pollLoop() }.start()
        return START_STICKY
    }

    /**
     * Android 15 limits a `dataSync` foreground service to six hours in any 24. At the limit the
     * system calls this and allows a few seconds to stop; not stopping is a fatal
     * `RemoteServiceException`. That is a crash after a long severe-weather day with background
     * alerts on (expansion.md §6.2).
     *
     * Stop cleanly and record when, so the settings panel can say why the persistent
     * notification went away. A dismissible notice says so where that one was. Polling does not stop: [AlertAlarm]'s exact alarm and [AlertWorker]
     * run the same check ([AlertPoll]). Opening the app resets the window, and [MainActivity] restarts the
     * service then.
     */
    override fun onTimeout(startId: Int, fgsType: Int) {
        running = false
        markStoppedByOs(this)
        AlertPoll.update(this) { it.copy(timedOutAt = System.currentTimeMillis()) }
        // Whatever is left of the alarm's five minutes is the gap; the alarm may also have been
        // lost, so make sure one is armed.
        AlertAlarm.arm(this)
        showPaused(this)
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        running = false
        super.onDestroy()
    }

    private fun pollLoop() {
        while (running) {
            // Wake lock only around the network pass: holding it across the sleep would keep the
            // CPU up for five minutes to do a second of work.
            val hot = AlertPoll.run(this, Scheduler.SERVICE)
            // Tighten the cadence while something is actually warned at a watched point. Battery
            // saver stretches the calm case only: once a warning is up, the user has bigger
            // problems than battery, and the tight loop is the whole reason this service exists.
            // A failed check is retried sooner than the calm cadence too.
            val waitMs = DeliveryHealth.serviceWaitMs(
                hot, batterySaver(this), AlertPoll.health(this).failuresInARow,
            )
            AlertPoll.update(this) { it.copy(serviceNextAt = System.currentTimeMillis() + waitMs) }
            var slept = 0L
            while (running && slept < waitMs) {
                Thread.sleep(5_000L.coerceAtMost(waitMs - slept))
                slept += 5_000L
            }
        }
    }

    companion object {
        private const val FOREGROUND_ID = 1
        private const val PAUSED_ID = 2
        private const val COVERAGE_ID = 3

        /** The running instance, if any. Dies with the process, as the service does. */
        @Volatile private var alive: AlertService? = null

        /** Whether the service is running in this process, which is the only one there is. */
        fun isAlive(): Boolean = alive != null

        private const val CH_STATUS = "status"
        private const val CH_WATCH = "watch"
        // Versioned id: a channel's vibration is fixed at creation and the OS ignores later
        // edits, so correcting it means a new channel. The old one is deleted in
        // [createChannels] rather than left behind as a second "Warnings" row in settings.
        private const val CH_WARNING = "warning_v2"
        private const val CH_WARNING_OLD = "warning"
        private const val CH_EMERGENCY = "emergency"
        private const val PREFS = "alerts"
        private const val KEY_ENABLED = "enabled"
        private const val KEY_SAVER = "battery_saver"
        private const val KEY_STOPPED_BY_OS = "stopped_by_os"
        private const val KEY_COVERAGE_TOLD = "coverage_told"
        private const val KEY_BLOCKED_TOLD = "blocked_told"

        private fun prefs(context: Context) =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

        /**
         * When Android last stopped the service at its foreground-service time limit (epoch ms),
         * or 0. It stays set until the service runs again, so the health readout can explain the
         * missing notification and [AlertWorker] stops retrying a start the OS will refuse.
         */
        @JvmStatic
        fun stoppedByOs(context: Context): Long = prefs(context).getLong(KEY_STOPPED_BY_OS, 0L)

        private fun markStoppedByOs(context: Context) {
            prefs(context).edit().putLong(KEY_STOPPED_BY_OS, System.currentTimeMillis()).apply()
        }

        private fun clearStoppedByOs(context: Context) {
            prefs(context).edit().remove(KEY_STOPPED_BY_OS).apply()
        }

        /**
         * Bring the service back when the app comes to the foreground: opening the app is what
         * resets Android 15's `dataSync` window, and a foreground start is always allowed.
         */
        @JvmStatic
        fun resumeIfStoppedByOs(context: Context) {
            if (!isEnabled(context) || stoppedByOs(context) == 0L) return
            requestStart(context, Scheduler.SERVICE)
        }

        // Android can refuse the request before onStartCommand gets a chance to handle it.
        // Keep backup delivery independent of the foreground service.
        internal fun requestStart(context: Context, by: Scheduler) {
            val started = try {
                context.startForegroundService(Intent(context, AlertService::class.java)) != null
            } catch (_: IllegalStateException) {
                false // includes ForegroundServiceStartNotAllowedException on API 31+
            } catch (_: SecurityException) {
                false
            }
            if (!started) AlertPoll.update(context) {
                it.failed(Failure.START_REFUSED, by, System.currentTimeMillis())
            }
        }

        /** Whether the user's switch is on — survives process death, unlike the service itself. */
        @JvmStatic
        fun isEnabled(context: Context): Boolean = prefs(context).getBoolean(KEY_ENABLED, false)

        /** A low-importance notification about the watch itself, opening [AlertHealthActivity]. */
        private fun status(context: Context, title: String, text: String) =
            Notification.Builder(context, CH_STATUS)
                .setSmallIcon(android.R.drawable.ic_menu_compass)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(Notification.BigTextStyle().bigText(text))
                .setOnlyAlertOnce(true)
                .setContentIntent(
                    PendingIntent.getActivity(
                        context, 0, Intent(context, AlertHealthActivity::class.java),
                        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                    )
                )

        /** Say that the service is gone and what carries on, instead of just vanishing. */
        private fun showPaused(context: Context) {
            manager(context).notify(
                PAUSED_ID,
                status(
                    context, "Background watch paused by Android",
                    "Backup checks continue. Open HookEcho to resume the full watch.",
                ).build(),
            )
        }

        private fun lost(context: Context) =
            DeliveryText.lost(AlertPoll.health(context), System.currentTimeMillis()) { AlertPoll.clock(context, it) }

        private fun statusNotification(context: Context): Notification {
            val lost = lost(context)
            return status(
                context, lost?.first ?: "HookEcho is watching your locations",
                lost?.second ?: AlertPoll.health(context).takeIf { it.lastRunAt > 0 }
                    ?.let { h -> DeliveryText.summary(h) { AlertPoll.clock(context, it) } }
                    ?: "Alerts arrive even with the app closed",
            ).setOngoing(true).build()
        }

        /**
         * Bring the notification about the watch itself up to date after a check. The service's own
         * carries it while there is one. Without it, places that keep going unchecked get a notice:
         * once per lapse, so dismissing it is respected, and gone when the checks work again.
         */
        fun showCoverage(context: Context) {
            val m = manager(context)
            if (isAlive()) {
                m.notify(FOREGROUND_ID, statusNotification(context))
                // Stopped in between: an ongoing notification with nothing behind it cannot be dismissed.
                if (!isAlive()) m.cancel(FOREGROUND_ID)
            }
            val lost = lost(context).takeIf { isEnabled(context) }
            if (lost == null || isAlive()) {
                m.cancel(COVERAGE_ID)
                if (lost == null) prefs(context).edit().remove(KEY_COVERAGE_TOLD).apply()
            } else if (!prefs(context).getBoolean(KEY_COVERAGE_TOLD, false) ||
                m.activeNotifications.any { it.id == COVERAGE_ID }
            ) {
                m.notify(COVERAGE_ID, status(context, lost.first, lost.second).build())
                prefs(context).edit().putBoolean(KEY_COVERAGE_TOLD, true).apply()
            }
        }

        /**
         * Words for a dialog when alerting is on but Android will not show the alerts, which no
         * notification can say. Null once said, until what is blocked changes.
         */
        fun blockedNotice(context: Context): String? {
            createChannels(context)
            val a = DeliveryAccess(manager(context).areNotificationsEnabled(), blockedChannels(context))
            val why = if (isEnabled(context)) a.missing().joinToString("\n") else ""
            val p = prefs(context)
            if (why == p.getString(KEY_BLOCKED_TOLD, "")) return null
            p.edit().putString(KEY_BLOCKED_TOLD, why).apply()
            return why.ifEmpty { null }
        }

        /** Alert channels the user has switched off, by name. */
        fun blockedChannels(context: Context): List<String> =
            listOf(CH_EMERGENCY, CH_WARNING, CH_WATCH).mapNotNull { id ->
                manager(context).getNotificationChannel(id)
                    ?.takeIf { it.importance == NotificationManager.IMPORTANCE_NONE }?.name?.toString()
            }

        /** Puts [AlertPass]'s decisions on screen. */
        fun sink(context: Context) = object : AlertPass.Sink {
            private val m = manager(context)

            override fun show(post: AlertPass.Post, sound: Boolean): Boolean {
                if (post.expiresAt != null && post.expiresAt <= System.currentTimeMillis()) return false
                val channel = channelFor(post.tier)
                if (!m.areNotificationsEnabled() ||
                    m.getNotificationChannel(channel)?.importance == NotificationManager.IMPORTANCE_NONE
                ) return false
                val what = if (post.cancelled) "Cancelled: ${post.event}" else post.event
                m.notify(post.slot, alert(context, post, channel, what, post.headline, !sound))
                return true
            }

            override fun revise(post: AlertPass.Post, ended: Boolean) {
                if (m.activeNotifications.none { it.id == post.slot && it.tag == null }) return
                val what = when {
                    ended -> "Ended: ${post.event}"
                    post.cancelled -> "Cancelled: ${post.event}"
                    else -> post.event
                }
                val text = if (!ended) post.headline else
                    "No longer in the active alerts as of ${AlertPoll.clock(context, System.currentTimeMillis())}. " +
                        "Was: ${post.headline}"
                m.notify(post.slot, alert(context, post, channelFor(post.tier), what, text, true))
            }
        }

        private fun channelFor(tier: Int) = when (tier) {
            Nws.TIER_EMERGENCY -> CH_EMERGENCY
            Nws.TIER_WARNING -> CH_WARNING
            else -> CH_WATCH
        }

        private fun alert(
            context: Context, p: AlertPass.Post, channel: String, what: String, text: String, silent: Boolean,
        ): Notification {
            // Deep-link back to the watched point. The site field is left empty: the app keeps
            // whichever radar it was on and just flies the camera there.
            val goto = ",%.4f,%.4f,9".format(java.util.Locale.US, p.lon, p.lat)
            val intent = Intent(context, MainActivity::class.java)
                .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .putExtra(MainActivity.EXTRA_GOTO, goto)
            val pending = PendingIntent.getActivity(
                context, p.slot, intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            return Notification.Builder(context, channel)
                .setSmallIcon(android.R.drawable.ic_dialog_alert)
                .setContentTitle("$what — ${p.names.joinToString()}")
                .setContentText(text)
                .setStyle(Notification.BigTextStyle().bigText(text))
                .setContentIntent(pending)
                .setAutoCancel(true)
                // Android retires the active bulletin even if the next poll cannot run.
                // Zero disables timeouts, so never round a near-expiry deadline down to zero.
                .apply {
                    if (!p.cancelled && p.expiresAt != null) {
                        setTimeoutAfter((p.expiresAt - System.currentTimeMillis()).coerceAtLeast(1L))
                    }
                }
                .setOnlyAlertOnce(silent)
                // That alone still sounds when the notification was dismissed or lost to a reboot.
                // A group that only its summary may sound for does not (as in androidx setSilent).
                .apply { if (silent) setGroup("silent").setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY) }
                .build()
        }

        private fun manager(context: Context) = context.getSystemService(NotificationManager::class.java)

        /** One channel per tier so the user can silence watches without silencing warnings. */
        @JvmStatic
        fun createChannels(context: Context) {
            val m = manager(context)
            m.createNotificationChannel(
                NotificationChannel(CH_STATUS, "Background watch", NotificationManager.IMPORTANCE_LOW)
            )
            m.createNotificationChannel(
                NotificationChannel(CH_WATCH, "Watches", NotificationManager.IMPORTANCE_DEFAULT)
            )
            m.deleteNotificationChannel(CH_WARNING_OLD)
            m.createNotificationChannel(
                NotificationChannel(CH_WARNING, "Warnings", NotificationManager.IMPORTANCE_HIGH)
                    // IMPORTANCE_HIGH does not imply vibration, which is how a tornado warning
                    // arrived silent-to-the-wrist: `mVibrationEnabled=false` on the device. This
                    // is also the whole Wear story — a bridged notification buzzes the watch on
                    // the phone channel's terms, so the watch needed nothing of its own.
                    .apply { enableVibration(true) }
            )
            m.createNotificationChannel(
                NotificationChannel(CH_EMERGENCY, "Emergencies", NotificationManager.IMPORTANCE_HIGH)
                    .apply { enableVibration(true); setBypassDnd(true) }
            )
        }

        /** Whether the user asked for the relaxed polling schedule (see `Settings::battery_saver`). */
        @JvmStatic
        fun batterySaver(context: Context): Boolean = prefs(context).getBoolean(KEY_SAVER, false)

        /**
         * Battery saver, pushed from the in-app switch over JNI. Re-arms the alarm so the new
         * cadence starts now rather than after one more poll on the old one.
         */
        @JvmStatic
        fun setBatterySaver(context: Context, on: Boolean) {
            prefs(context).edit().putBoolean(KEY_SAVER, on).apply()
            if (isEnabled(context)) AlertAlarm.arm(context)
        }

        /**
         * Start/stop entry point, called from Rust over JNI (see `platform::set_background_alerts`)
         * so the in-app switch is the only control surface.
         */
        @JvmStatic
        fun setEnabled(context: Context, enabled: Boolean) {
            prefs(context).edit().putBoolean(KEY_ENABLED, enabled).apply()
            val intent = Intent(context, AlertService::class.java)
            if (enabled) {
                // API 33+ won't show a thing without the runtime grant, and the moment the user
                // flips the switch is the only moment the prompt makes sense.
                if (Build.VERSION.SDK_INT >= 33 && context is android.app.Activity &&
                    context.checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) !=
                    android.content.pm.PackageManager.PERMISSION_GRANTED
                ) {
                    context.requestPermissions(
                        arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 1
                    )
                }
                AlertWorker.enqueue(context)
                AlertAlarm.arm(context)
                requestStart(context, Scheduler.SERVICE)
            } else {
                context.stopService(intent)
                AlertWorker.cancel(context)
                AlertAlarm.cancel(context)
                manager(context).cancel(PAUSED_ID)
                manager(context).cancel(COVERAGE_ID)
                prefs(context).edit().remove(KEY_COVERAGE_TOLD).apply()
            }
        }
    }
}
