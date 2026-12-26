package io.hookecho.HookEcho

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.work.BackoffPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import com.google.android.gms.tasks.Tasks
import com.google.android.gms.wearable.Wearable
import java.io.File
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

/** One file per watch, written whole. Not backed up: a node id means nothing on another phone. */
internal class RuleFiles(private val dir: File) {
    private val open = HashMap<String, RuleDesk>()
    private fun file(node: String) = File(dir, node.filter { it.isLetterOrDigit() || it == '-' }.take(80) + ".json")

    @Synchronized
    fun find(node: String): RuleDesk? = open[node]
        ?: runCatching { RuleDesk.of(file(node).readText()) }.getOrNull()?.takeIf { it.node == node }?.also { open[node] = it }

    @Synchronized
    fun all(): List<RuleDesk> = dir.listFiles { f -> f.extension == "json" }.orEmpty()
        .mapNotNull { f -> runCatching { RuleDesk.of(f.readText())?.node }.getOrNull() }.mapNotNull(::find)

    /** False when it could not be written. The change then lasts only as long as the app does. */
    @Synchronized
    fun edit(node: String, name: String? = null, change: (RuleDesk) -> Unit): Boolean {
        val desk = find(node) ?: RuleDesk(node, name ?: "Watch").also { open[node] = it }
        if (name != null) desk.name = name
        change(desk)
        return runCatching {
            dir.mkdirs()
            val tmp = File(dir, "${file(node).name}.tmp")
            tmp.outputStream().use { it.write(desk.json().toByteArray()); it.fd.sync() }
            check(tmp.renameTo(file(node)))
        }.isSuccess
    }
}

/** The drafts, the confirmed rules and the one way to talk to a watch about them. */
internal object RuleSync {
    private var kept: RuleFiles? = null
    private val sequence = AtomicLong()
    private val main by lazy { Handler(Looper.getMainLooper()) }
    private val watching = CopyOnWriteArraySet<(String) -> Unit>()

    @Synchronized
    fun files(c: Context) = kept ?: RuleFiles(File(c.applicationContext.noBackupFilesDir, "rules")).also { kept = it }

    private fun prefs(c: Context) = c.getSharedPreferences("rule-studio", Context.MODE_PRIVATE)
    fun selected(c: Context): String? = prefs(c).getString("watch", null)
    fun select(c: Context, node: String) = prefs(c).edit().putString("watch", node).apply()

    fun watch(f: (String) -> Unit) { watching += f }
    fun unwatch(f: (String) -> Unit) { watching -= f }
    fun changed(node: String) = main.post { watching.forEach { it(node) } }

    private fun take(c: Context, node: String, ask: RuleAsk, reply: RuleReply?, seq: Long): RuleReply? {
        if (reply == null || ask.act == RuleAct.preview) return reply
        var accepted = false
        files(c).edit(node) { accepted = it.take(ask, reply, seq, System.currentTimeMillis() / 1000) }
        if (accepted) changed(node)
        return reply.takeIf { accepted }
    }

    /**
     * To [node] and no other. An answer that comes after the caller has stopped waiting is still
     * taken in, because it may be the confirmation of a save. [done] gets null when there was none.
     */
    fun send(c: Context, node: String, ask: RuleAsk, done: (RuleReply?) -> Unit) {
        val app = c.applicationContext
        val seq = sequence.incrementAndGet()
        runCatching {
            Wearable.getMessageClient(app).sendRequest(node, RuleLink.REQUEST, ask.bytes()).addOnCompleteListener { t ->
                val reply = if (t.isSuccessful) RuleReply.read(t.result, ask.id) else null
                done(take(app, node, ask, reply, seq))
            }
        }.onFailure { done(null) }
    }

    /** The same, on a worker's thread. */
    fun sendNow(c: Context, node: String, ask: RuleAsk) {
        val seq = sequence.incrementAndGet()
        val bytes = runCatching {
            Tasks.await(Wearable.getMessageClient(c).sendRequest(node, RuleLink.REQUEST, ask.bytes()), 20, TimeUnit.SECONDS)
        }.getOrNull()
        take(c, node, ask, RuleReply.read(bytes, ask.id), seq)
    }

    /** The watch published new revisions. The rules themselves are asked for when they are looked at. */
    fun note(c: Context, node: String, text: String?) {
        val (store, revs) = RuleLink.revisions(text) ?: return
        if (files(c).find(node) == null) return
        var news = false
        files(c).edit(node) { news = it.note(store, revs) }
        if (news) changed(node)
    }

    /** [node] has just been heard from: send what is waiting for it. */
    fun heard(c: Context, node: String) {
        if (files(c).find(node)?.waiting()?.isNotEmpty() == true) RuleSyncWorker.start(c, node, 0)
    }
}

/** Keeps trying the saves a watch has not confirmed, across restarts, for up to a week. */
class RuleSyncWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        val node = inputData.getString("watch") ?: return Result.failure()
        val files = RuleSync.files(applicationContext)
        if (files.find(node) == null) return Result.success()
        var asks = emptyList<RuleAsk>()
        files.edit(node) { asks = it.asks(System.currentTimeMillis() / 1000) }
        for (ask in asks) if (!isStopped) RuleSync.sendNow(applicationContext, node, ask)
        RuleSync.changed(node)
        return if (files.find(node)?.waiting().isNullOrEmpty()) Result.success() else Result.retry()
    }

    companion object {
        private fun name(node: String) = "rule-sync-$node"

        fun start(c: Context, node: String, seconds: Long) {
            WorkManager.getInstance(c).enqueueUniqueWork(name(node), ExistingWorkPolicy.REPLACE,
                OneTimeWorkRequestBuilder<RuleSyncWorker>()
                    .setInitialDelay(seconds, TimeUnit.SECONDS)
                    .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                    .setInputData(workDataOf("watch" to node)).build())
        }

        fun stop(c: Context, node: String) = WorkManager.getInstance(c).cancelUniqueWork(name(node))
    }
}
