package io.hookecho.HookEcho

import android.app.ActivityManager
import android.app.NotificationManager
import android.content.Context
import android.net.ConnectivityManager
import android.os.PowerManager
import android.text.format.DateFormat
import android.util.Log
import java.io.File
import java.util.Calendar
import java.util.Date
import java.util.concurrent.locks.ReentrantLock

/**
 * The one way a background check happens, whichever schedule asked for it: takes the lock, runs an
 * [AlertPass], and writes down what it learned.
 *
 * The schedules live in one process, so a lock and a record read from disk under that lock are
 * enough to keep two of them from announcing the same alert. The service used to keep its own copy
 * of the delivered IDs in memory, and announced again whatever the alarm or worker had just shown.
 */
object AlertPoll {
    private const val PREFS = "alerts"
    private const val KEY_HEALTH = "health"
    private const val KEY_DELIVERED = "delivered"
    private const val KEY_REBOOTED = "rebooted"

    /** The ID list older versions kept, read once and then dropped. */
    private const val KEY_SEEN = "seen"

    /** A backup schedule leaves places alone that were verified this recently. */
    private const val FRESH_MS = 120_000L

    private val lock = ReentrantLock()
    private val record = Any()

    /** Where requests go; replaced in tests. */
    @Volatile var http: Nws.Http = Nws.Http(Nws::get)

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun health(context: Context): DeliveryHealth =
        DeliveryHealth.parse(prefs(context).getString(KEY_HEALTH, null))

    /**
     * Change the health record. Written through at once: Android can end the process as soon as a
     * timeout or broadcast returns, and [MainActivity] ends it itself.
     */
    fun update(context: Context, change: (DeliveryHealth) -> DeliveryHealth) = synchronized(record) {
        prefs(context).edit().putString(KEY_HEALTH, change(health(context)).json()).commit()
    }

    /** The phone restarted, which took every notification off the screen. */
    fun rebooted(context: Context) {
        prefs(context).edit().putBoolean(KEY_REBOOTED, true).commit()
    }

    /**
     * Check every place, unless another schedule is already doing it or has just done it. Returns
     * whether a warning is in effect. Call off the main thread.
     */
    fun run(context: Context, by: Scheduler): Boolean {
        val backup = by == Scheduler.ALARM || by == Scheduler.WORKER
        if (backup) {
            if (!lock.tryLock()) return false
        } else {
            lock.lock()
        }
        try {
            return check(context, by, backup)
        } catch (e: Exception) {
            // The callers' threads have nobody above them: an escape here would end the process,
            // and the service with it.
            Log.w("HookEcho", "alert check failed", e)
            update(context) { it.failed(Failure.INTERNAL, by, System.currentTimeMillis()) }
            return false
        } finally {
            lock.unlock()
        }
    }

    private fun check(context: Context, by: Scheduler, backup: Boolean): Boolean {
        val before = health(context)
        val places = { Nws.watched(context.filesDir) }
        if (backup && AlertService.isAlive()) {
            val watched = runCatching(places).getOrDefault(emptyList())
            if (before.fresh(watched, System.currentTimeMillis(), FRESH_MS)) return false
        }
        val p = prefs(context)
        val log = DeliveredLog.parse(
            p.getString(KEY_DELIVERED, null), p.getString(KEY_SEEN, null), System.currentTimeMillis(),
        )
        val wl = wakeLock(context, "hookecho:alerts")
        val out = try {
            AlertPass(
                http, places, Nws.StateCache(File(context.filesDir, "alert_states.txt")),
                AlertService.sink(context),
                quiet = Nws.inQuietHours(context.filesDir, Calendar.getInstance().get(Calendar.HOUR_OF_DAY)),
                wanted = { by == Scheduler.MANUAL || AlertService.isEnabled(context) },
                clock = System::currentTimeMillis,
                restore = p.getBoolean(KEY_REBOOTED, false),
            ).run(log) { before.places[it]?.verifiedAt ?: 0L }
        } finally {
            // Even if the pass threw: what it already showed must not be shown again.
            p.edit().putString(KEY_DELIVERED, log.json()).remove(KEY_SEEN).commit()
            if (wl.isHeld) wl.release()
        }
        // Switched off part-way: the unanswered places are not a failure.
        if (by != Scheduler.MANUAL && !AlertService.isEnabled(context)) return false
        update(context) { it.after(out, by, System.currentTimeMillis()) }
        if (out.failure == null) {
            AlertAlarm.markPolled(context)
            p.edit().remove(KEY_REBOOTED).apply()
        }
        AlertService.showCoverage(context)
        // The widget's own 30-minute clock is a floor; it stays as fresh as the check just done.
        AlertWidget.refresh(context)
        return out.hot
    }

    /** A CPU lock that lets go by itself, sized to [AlertPass.LIMIT_MS] and one last request. */
    fun wakeLock(context: Context, tag: String): PowerManager.WakeLock =
        context.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, tag).apply { acquire(60_000L) }

    /** What the phone allows right now. */
    fun access(context: Context): DeliveryAccess {
        val net = context.getSystemService(ConnectivityManager::class.java)
        return DeliveryAccess(
            notifications = context.getSystemService(NotificationManager::class.java).areNotificationsEnabled(),
            blockedChannels = AlertService.blockedChannels(context),
            exactAlarms = AlertAlarm.canExact(context),
            batteryExempt = AlertAlarm.isExempt(context),
            backgroundRestricted = context.getSystemService(ActivityManager::class.java).isBackgroundRestricted,
            dataSaver = net.restrictBackgroundStatus == ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED,
        )
    }

    fun now(context: Context) = DeliveryText.Now(
        AlertService.isEnabled(context), AlertService.isAlive(), access(context),
        AlertAlarm.nextAt(context), System.currentTimeMillis(),
    )

    /** A time of day in the phone's own format. */
    fun clock(context: Context, at: Long): String = DateFormat.getTimeFormat(context).format(Date(at))
}
