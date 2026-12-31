package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import androidx.wear.tiles.TileService
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit

/**
 * Refreshes the [Snapshot] on the schedule set in the radar settings (15 minutes at the most
 * often, which is WorkManager's floor and about what a watch battery should spend on a glance)
 * and checks for NWS warnings at "me", then asks the tile and the complications to redraw.
 */
class RefreshWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        // Warnings first and by themselves: neither feed waits for the other or hides its failure.
        val warned = runCatching { WarningComplication.check(applicationContext) }.getOrDefault(false)
        val drawn = runCatching { Snapshot.make(applicationContext) }.getOrDefault(false)
        val retry = retries(warned && drawn, runAttemptCount)
        // The tiles redraw next and may ask again; not straight after giving up.
        if (!retry) attempts(applicationContext).edit().putLong("last", System.currentTimeMillis()).apply()
        notifySurfaces(applicationContext)
        return if (retry) Result.retry() else Result.success()
    }

    companion object {
        /**
         * After these the work waits for its next turn. WorkManager's backoff doubles up to five
         * hours and holds back the schedule too, so a radar that is down all evening must not keep
         * retrying: the warnings are checked by the same work.
         */
        private const val RETRIES = 2
        internal fun retries(done: Boolean, attempt: Int) = !done && attempt < RETRIES
        private fun attempts(context: Context) = context.getSharedPreferences("radar_retry", Context.MODE_PRIVATE)
        private const val PERIODIC = "wear-radar-refresh"
        private const val NOW = "wear-radar-refresh-now"

        private val online = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()

        /** (Re)schedule the periodic refresh every [minutes]. */
        fun schedule(context: Context, minutes: Int, replace: Boolean = true) {
            val req = PeriodicWorkRequestBuilder<RefreshWorker>(minutes.toLong().coerceAtLeast(15), TimeUnit.MINUTES)
                .setConstraints(online)
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(
                PERIODIC,
                if (replace) ExistingPeriodicWorkPolicy.UPDATE else ExistingPeriodicWorkPolicy.KEEP,
                req,
            )
        }

        @Synchronized
        fun requestStale(context: Context) {
            val p = attempts(context)
            val now = System.currentTimeMillis()
            if (now - p.getLong("last", 0) in 0L..299999L) return
            p.edit().putLong("last", now).apply()
            enqueue(context, ExistingWorkPolicy.KEEP)
        }

        fun runNow(context: Context) = enqueue(context, ExistingWorkPolicy.REPLACE)

        private fun enqueue(context: Context, policy: ExistingWorkPolicy) {
            WorkManager.getInstance(context).enqueueUniqueWork(
                NOW,
                policy,
                OneTimeWorkRequestBuilder<RefreshWorker>().setConstraints(online).build(),
            )
        }

        fun notifySurfaces(context: Context) {
            TileService.getUpdater(context).requestUpdate(RadarTileService::class.java)
            ComplicationDataSourceUpdateRequester
                .create(context, ComponentName(context, RadarComplicationService::class.java))
                .requestUpdateAll()
            NearestStormComplication.refresh(context)
        }
    }
}
