package io.hookecho.HookEcho

import android.content.Context
import android.os.Build
import androidx.work.*
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.Wearable
import org.json.JSONObject
import java.util.concurrent.TimeUnit

/** Interactive work survives activity/process loss. One active native request per phone.
 * Stopping a request cancels the private Rust runtime and suppresses delivery.
 */
class PointWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    @Volatile private var running: String? = null

    override fun onStopped() {
        running?.let { token -> runCatching { ForecastWorker.nativeCancel(token) } }
        super.onStopped()
    }

    override fun doWork(): Result {
        val node = inputData.getString("node") ?: return Result.failure()
        val data = inputData.getString("request") ?: return Result.failure()
        val rpc = PointLink.decode(data.toByteArray(), System.currentTimeMillis(), 4096) ?: return Result.failure()
        val token = rpc.getString("token")
        val point = rpc.getJSONObject("body").put("service", rpc.getString("service")).put("token", token)
        val app = applicationContext
        fun report(stage: String, body: JSONObject? = null) = runCatching {
            if (isStopped) return false
            val reply = rpc.reply(stage).put("body", body)
            val bytes = reply.toString().toByteArray()
            if (bytes.size > PointLink.LIMIT) {
                require(rpc.getString("service") in PointLink.weather && bytes.size <= PointLink.MAX_FRAME)
                // One replaceable synchronized asset per peer. Never put imagery in a Message.
                val item = com.google.android.gms.wearable.PutDataMapRequest.create(PointLink.ASSET + node.hashCode().toUInt().toString(16))
                item.dataMap.putString("token", token)
                item.dataMap.putAsset("frame", com.google.android.gms.wearable.Asset.createFromBytes(bytes))
                Tasks.await(Wearable.getDataClient(app).putDataItem(item.asPutDataRequest().setUrgent()), 20, TimeUnit.SECONDS)
                return true
            }
            Tasks.await(Wearable.getMessageClient(app).sendMessage(node, PointLink.RESPONSE, bytes), 6, TimeUnit.SECONDS)
            true
        }.getOrDefault(false)

        if (!lock.tryAcquire()) return if (runAttemptCount < 4) Result.retry() else {
            report("busy")
            Result.failure()
        }
        try {
            val cache = if (rpc.getString("service") in PointLink.weather) AnalysisCache(app.cacheDir, point) else null
            cache?.read(System.currentTimeMillis() / 1000)?.let { cached ->
                return if (report("done", cached) || report("done", cached)) Result.success() else Result.failure()
            }
            if (point.optBoolean("unmetered") && app.getSystemService(android.net.ConnectivityManager::class.java).isActiveNetworkMetered) {
                report("metered")
                return Result.failure()
            }
            if (!report("processing")) return if (runAttemptCount < 1) Result.retry() else Result.failure()
            val result = runCatching {
                System.loadLibrary("hookecho")
                if (point.optString("source") in setOf("goes", "storm")) ForecastWorker.nativeMapCache(app.filesDir.absolutePath)
                running = token
                if (isStopped) return Result.failure()
                HrrrInventory.execute(point, { isStopped }) { request ->
                    JSONObject(ForecastWorker.nativeForecast(request.toString(), ForecastWorker.Config.load(app).fahrenheit))
                }
            }.getOrNull()
            if (isStopped) return Result.failure()
            if (result == null || result.toString().toByteArray().size > PointLink.MAX_FRAME - 512) {
                report("failed")
                return Result.failure()
            }
            if (result.optString("unavailable") == "coverage") {
                report("noCoverage")
                return Result.failure()
            }
            cache?.save(result)
            val stage = if (result.optBoolean("done")) "done" else "partial"
            return if (report(stage, result) || report(stage, result)) Result.success() else Result.failure()
        } finally {
            running = null
            lock.release()
        }
    }

    companion object {
        internal val lock = java.util.concurrent.Semaphore(1, true)
        private fun JSONObject.reply(stage: String) =
            PointLink.envelope(getString("token"), getString("service"), System.currentTimeMillis()).put("stage", stage)

        fun receive(context: Context, event: MessageEvent) {
            val rpc = PointLink.decode(event.data, System.currentTimeMillis(), 4096) ?: return
            val node = event.sourceNodeId
            val tag = "point-$node-${rpc.getString("token")}"
            val wm = WorkManager.getInstance(context)
            if (event.path == PointLink.CANCEL) {
                wm.cancelAllWorkByTag(tag)
                return
            }
            if (!PointLink.valid(rpc.optJSONObject("body") ?: return, rpc.getString("service"))) return
            val work = OneTimeWorkRequestBuilder<PointWorker>()
                .setInputData(workDataOf("node" to node, "request" to rpc.toString()))
                .addTag(tag)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .setBackoffCriteria(BackoffPolicy.LINEAR, 15, TimeUnit.SECONDS)
                .apply {
                    if (Build.VERSION.SDK_INT >= 31) setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
                }.build()
            wm.enqueueUniqueWork(tag, ExistingWorkPolicy.KEEP, work)
            Wearable.getMessageClient(context).sendMessage(node, PointLink.RESPONSE, rpc.reply("queued").toString().toByteArray())
        }
    }
}
