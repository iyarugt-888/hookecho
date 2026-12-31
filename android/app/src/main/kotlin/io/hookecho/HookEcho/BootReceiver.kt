package io.hookecho.HookEcho

import android.app.AlarmManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Re-arms background alerting after a reboot, after an app update, and when exact alarms are
 * granted.
 *
 * After a reboot it enqueues the worker and nothing else: Android 15 (targetSdk 35) forbids starting a `dataSync`
 * foreground service from BOOT_COMPLETED, so the real service comes back on the next app open —
 * until then [AlertAlarm] and [AlertWorker] carry the polls. Installing an update ends the service
 * too, but there Android does allow the start.
 *
 * BOOT_COMPLETED comes after the first unlock, and the saved locations are not readable before it:
 * a phone that restarts overnight checks nothing until it is unlocked.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED &&
            intent.action != Intent.ACTION_MY_PACKAGE_REPLACED &&
            intent.action != AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED
        ) return
        if (!AlertService.isEnabled(context)) return
        AlertWorker.enqueue(context)
        // Alarms do not survive a reboot; this is the only thing that re-arms them.
        AlertAlarm.arm(context)
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED -> AlertPoll.rebooted(context)
            Intent.ACTION_MY_PACKAGE_REPLACED ->
                if (AlertService.stoppedByOs(context) == 0L) AlertService.requestStart(context, Scheduler.SERVICE)
        }
    }
}
