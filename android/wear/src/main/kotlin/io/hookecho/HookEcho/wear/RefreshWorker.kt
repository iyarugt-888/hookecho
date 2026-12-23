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
 * often, which is WorkManager's floor and about what a watch battery should spend on a glance),
 * then asks the tile and the complication to redraw from it.
 */
class RefreshWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val ok = runCatching { Snapshot.make(applicationContext) }.getOrDefault(false)
        notifySurfaces(applicationContext)
        return if (ok) Result.success() else Result.retry()
    }

    companion object {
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
            val p = context.getSharedPreferences("radar_retry", Context.MODE_PRIVATE)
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
