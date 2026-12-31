package io.hookecho.HookEcho

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.TimeUnit

/**
 * The phone's half of the experimental watch self-update (the watch's is `WatchUpdater.kt`).
 *
 * After the phone app has been replaced by a newer build (ACTION_MY_PACKAGE_REPLACED, which
 * Android sends only once the install is done, never for a download or a started install),
 * [AnnounceWorker] puts the installed build on the Data Layer as `/hookecho/update`: a persistent
 * DataItem, so a watch out of reach gets it when it reconnects. The watch downloads and installs
 * the matching watch build itself and reports back on `/hookecho/update-status`, one item per
 * watch; [onStatus] keeps each watch's report in `watch_update_status.json`, which the Rust
 * settings show (Settings › Software updates).
 *
 * Opt-in: nothing is announced until "Automatically synchronize watch updates" is on. A local
 * build (no CI run number) is never announced.
 */
object WatchUpdateSync {
    const val TAG = "HookEchoUpdater"
    const val PROTOCOL = 1
    const val PATH_UPDATE = "/hookecho/update"
    const val PATH_STATUS = "/hookecho/update-status"
    const val PATH_BUILD_INFO = "/hookecho/build-info"
    const val PATH_COMMAND = "/hookecho/update-command"
    /** Shared with Rust (`paths::watch_update_status`): Kotlin writes it, the settings read it. */
    const val FILE = "watch_update_status.json"

    private val lock = Any()

    /** The announcement for the installed build, or null for a local build (never announced). */
    fun announcement(build: Int, sha: String, version: String, code: Long, wearSha256: String, now: Long): JSONObject? {
        if (build <= 0 || !Regex("[0-9a-f]{40}").matches(sha)) return null
        return JSONObject()
            .put("protocol", PROTOCOL).put("build", build).put("sha", sha).put("version", version)
            .put("code", code).put("wear_sha256", wearSha256).put("at", now)
    }

    private fun code(context: Context): Long =
        runCatching { context.packageManager.getPackageInfo(context.packageName, 0).longVersionCode }.getOrDefault(0)

    private fun buildInfo(context: Context): JSONObject = JSONObject()
        .put("side", "phone").put("build", BuildConfig.HOOKECHO_BUILD).put("sha", BuildConfig.HOOKECHO_SHA)
        .put("version", runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() ?: "")
        .put("code", code(context)).put("wear_sha256", BuildConfig.WEAR_APK_SHA256)

    // ---- the status file ----

    fun read(context: Context): JSONObject = synchronized(lock) {
        runCatching { JSONObject(File(context.filesDir, FILE).readText()) }.getOrDefault(JSONObject())
    }

    private fun edit(context: Context, f: (JSONObject) -> Unit) = synchronized(lock) {
        val o = read(context)
        f(o)
        o.put("phone", buildInfo(context))
        val tmp = File(context.filesDir, "$FILE.tmp")
        tmp.writeText(o.toString())
        tmp.renameTo(File(context.filesDir, FILE))
    }

    fun autoSync(context: Context): Boolean = read(context).optBoolean("auto", false)

    // ---- announcing ----

    /**
     * Publish the phone's build (always) and, with automatic sync on or [force], the update
     * announcement. [why] goes in the log and the status file.
     */
    fun announce(context: Context, why: String, force: Boolean = false) {
        val app = context.applicationContext
        val info = buildInfo(app)
        put(app, PATH_BUILD_INFO, info.toString(), side = "phone")
        val a = announcement(
            BuildConfig.HOOKECHO_BUILD, BuildConfig.HOOKECHO_SHA, info.optString("version"), code(app),
            BuildConfig.WEAR_APK_SHA256, System.currentTimeMillis(),
        )
        when {
            a == null -> {
                Log.i(TAG, "not announcing ($why): local build without a CI run number")
                edit(app) { it.put("last_announce", JSONObject().put("at", System.currentTimeMillis()).put("result", "Local build: nothing to announce")) }
            }
            !force && !autoSync(app) -> {
                Log.i(TAG, "not announcing #${BuildConfig.HOOKECHO_BUILD} ($why): automatic sync is off")
                edit(app) { it.put("last_announce", JSONObject().put("at", System.currentTimeMillis()).put("result", "Automatic sync is off")) }
            }
            else -> {
                Log.i(TAG, "announcing #${BuildConfig.HOOKECHO_BUILD} ${BuildConfig.HOOKECHO_SHA.take(7)} wear ${BuildConfig.WEAR_APK_SHA256.take(12)} ($why)")
                put(app, PATH_UPDATE, a.toString())
                edit(app) {
                    it.put("last_announce", JSONObject().put("at", System.currentTimeMillis()).put("build", BuildConfig.HOOKECHO_BUILD).put("result", "Announced ($why)"))
                }
            }
        }
    }

    private fun put(context: Context, path: String, json: String, side: String? = null) {
        try {
            val req = PutDataMapRequest.create(path).apply {
                dataMap.putString("json", json)
                side?.let { dataMap.putString("side", it) }
                // The item stays the same build; "sent" makes a re-announcement a change the watch sees.
                dataMap.putLong("sent", System.currentTimeMillis())
            }.asPutDataRequest().setUrgent()
            Wearable.getDataClient(context).putDataItem(req)
                .addOnFailureListener { Log.w(TAG, "put $path failed: ${it.message}") }
        } catch (t: Throwable) {
            Log.w(TAG, "Data Layer unavailable: ${t.message}")
        }
    }

    // ---- from the watches ----

    /** A watch's update status ([node] is its Data Layer node id). */
    fun onStatus(context: Context, node: String, json: String) {
        val o = runCatching { JSONObject(json) }.getOrNull() ?: return
        Log.i(TAG, "watch $node: ${o.optString("phase")} ${o.optString("message")} installed #${o.optJSONObject("installed")?.optLong("build")}")
        edit(context.applicationContext) { root ->
            val watches = root.optJSONObject("watches") ?: JSONObject().also { root.put("watches", it) }
            val w = watches.optJSONObject(node) ?: JSONObject()
            w.put("status", o).put("received", System.currentTimeMillis())
            watches.put(node, w)
        }
    }

    /** Refresh which watches are connected and every watch's latest status (blocking; off the UI thread). */
    fun refresh(context: Context) {
        val app = context.applicationContext
        try {
            val nodes = Tasks.await(Wearable.getNodeClient(app).connectedNodes, 10, TimeUnit.SECONDS)
            val items = Tasks.await(Wearable.getDataClient(app).dataItems, 10, TimeUnit.SECONDS)
            val statuses = mutableMapOf<String, String>()
            for (item in items) {
                if (item.uri.path != PATH_STATUS) continue
                val host = item.uri.host ?: continue
                DataMapItem.fromDataItem(item).dataMap.getString("json")?.let { statuses[host] = it }
            }
            items.release()
            statuses.forEach { (node, json) -> onStatus(app, node, json) }
            edit(app) { root ->
                root.put("connected", JSONArray(nodes.map { it.id }))
                val watches = root.optJSONObject("watches") ?: JSONObject().also { root.put("watches", it) }
                for (n in nodes) {
                    val w = watches.optJSONObject(n.id) ?: JSONObject()
                    w.put("name", n.displayName)
                    watches.put(n.id, w)
                }
                root.put("refreshed", System.currentTimeMillis())
            }
        } catch (t: Throwable) {
            Log.w(TAG, "refresh failed: $t")
            edit(app) { it.put("refreshed", System.currentTimeMillis()).put("connected", JSONArray()) }
        }
    }

    /** [send] to every one of [nodes]: a watch that does not answer keeps nothing from the next. How many it reached. */
    internal fun <T> each(nodes: Collection<T>, send: (T) -> Unit): Int = nodes.count { n ->
        runCatching { send(n) }.onFailure { Log.w(TAG, "not sent: $it") }.isSuccess
    }

    /** Send [command] ("check", "retry") to every connected watch. */
    private fun command(context: Context, command: String) {
        val app = context.applicationContext
        try {
            val nodes = Tasks.await(Wearable.getNodeClient(app).connectedNodes, 10, TimeUnit.SECONDS)
            val client = Wearable.getMessageClient(app)
            val sent = each(nodes) { Tasks.await(client.sendMessage(it.id, PATH_COMMAND, command.toByteArray()), 10, TimeUnit.SECONDS) }
            Log.i(TAG, "sent '$command' to $sent of ${nodes.size} watch(es)")
        } catch (t: Throwable) {
            Log.w(TAG, "command '$command' failed: $t")
        }
    }

    /**
     * The settings' actions, from Rust (`platform::watch_update_action`): "auto:on", "auto:off",
     * "check" (announce this build now and ask the watches to check), "retry", "refresh". Runs
     * on a worker thread; the status file shows the result.
     */
    @JvmStatic
    fun action(context: Context, what: String) {
        if (what == "faces") {
            context.startActivity(Intent(context, FacePicker::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return
        }
        val app = context.applicationContext
        Thread {
            Log.i(TAG, "action $what")
            when (what) {
                "auto:on", "auto:off" -> {
                    edit(app) { it.put("auto", what == "auto:on") }
                    if (what == "auto:on") announce(app, "sync turned on")
                }
                "check" -> {
                    announce(app, "checked from settings", force = true)
                    command(app, "check")
                }
                "retry" -> command(app, "retry")
            }
            refresh(app)
        }.start()
    }
}

/** ACTION_MY_PACKAGE_REPLACED: this phone app was updated; announce the build in the background. */
class PhoneUpdatedReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        Log.i(WatchUpdateSync.TAG, "phone app replaced: now #${BuildConfig.HOOKECHO_BUILD}")
        WorkManager.getInstance(context).enqueueUniqueWork(
            "watch-update-announce",
            ExistingWorkPolicy.REPLACE,
            OneTimeWorkRequestBuilder<AnnounceWorker>().build(),
        )
    }
}

/** Puts the installed build on the Data Layer (no network needed: the Data Layer queues it). */
class AnnounceWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        WatchUpdateSync.announce(applicationContext, "phone updated")
        return Result.success()
    }
}
