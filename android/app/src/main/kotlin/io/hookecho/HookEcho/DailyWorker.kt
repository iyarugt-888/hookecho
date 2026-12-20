package io.hookecho.HookEcho

import android.content.Context
import androidx.work.*
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.*
import java.util.UUID
import java.util.concurrent.TimeUnit
import org.json.JSONObject

/** One independently replaceable subscription per watch. No location access or implicit HRRR. */
class DailyWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    private val token = UUID.randomUUID().toString()

    override fun onStopped() {
        runCatching { ForecastWorker.nativeCancel(token) }
        super.onStopped()
    }

    override fun doWork(): Result {
        val node = inputData.getString("watch") ?: return Result.failure()
        val cfg = DailyConfig.parse(inputData.getString("config")) ?: return Result.failure()
        fun active() =
            !isStopped &&
                cfg.minutes > 0 &&
                prefs(applicationContext).getString(node, null) == cfg.json()
        if (!active()) return Result.success()
        if (!PointWorker.lock.tryAcquire()) return Result.retry()
        try {
            if (!active()) return Result.success()
            val q = cfg.point.request().put("service", PointLink.DAILY).put("token", token)
            val result = runCatching {
                System.loadLibrary("hookecho")
                val text = ForecastWorker.nativeForecast(q.toString(), true)
                require(text.toByteArray().size in 1..PointLink.LIMIT)
                val body = JSONObject(text)
                require(cfg.point.matches(body) && body.getInt("v") == 1)
                if (!active()) return Result.success()
                runCatching { TodayWidget.accept(applicationContext, node, cfg, body) }
                val item = PutDataMapRequest.create(DailyConfig.SNAPSHOT + node)
                item.dataMap.putString("config", cfg.json())
                item.dataMap.putString("json", text)
                Tasks.await(
                    Wearable.getDataClient(applicationContext).putDataItem(item.asPutDataRequest()),
                    15,
                    TimeUnit.SECONDS,
                )
            }
            return if (result.isSuccess || runAttemptCount >= 2) Result.success()
            else Result.retry()
        } finally {
            PointWorker.lock.release()
        }
    }

    companion object {
        private fun prefs(context: Context) =
            context.getSharedPreferences("daily-jobs", Context.MODE_PRIVATE)

        @Synchronized
        fun configure(context: Context, node: String, cfg: DailyConfig) {
            val local =
                runCatching {
                        Tasks.await(Wearable.getNodeClient(context).localNode, 5, TimeUnit.SECONDS)
                            .id
                    }
                    .getOrNull() ?: return
            val store = prefs(context)
            val old = DailyConfig.parse(store.getString(node, null))
            if (old != null && old.revision > cfg.revision) return
            val name = "daily-$node"
            val manager = WorkManager.getInstance(context)
            if (cfg.phone != local || cfg.minutes == 0) {
                store.edit().putString(node, cfg.json()).commit()
                runCatching { TodayWidget.configure(context, node, cfg, false) }
                manager.cancelUniqueWork(name)
                Wearable.getDataClient(context)
                    .deleteDataItems(
                        android.net.Uri.parse("wear://$local" + DailyConfig.SNAPSHOT + node)
                    )
                return
            }
            if (!store.edit().putString(node, cfg.json()).commit()) return
            runCatching { TodayWidget.configure(context, node, cfg, true) }
            val request =
                PeriodicWorkRequestBuilder<DailyWorker>(cfg.minutes.toLong(), TimeUnit.MINUTES)
                    .setConstraints(
                        Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()
                    )
                    .setInputData(workDataOf("watch" to node, "config" to cfg.json()))
                    .build()
            manager.enqueueUniquePeriodicWork(
                name,
                if (old == cfg) ExistingPeriodicWorkPolicy.KEEP
                else ExistingPeriodicWorkPolicy.CANCEL_AND_REENQUEUE,
                request,
            )
        }
    }
}
