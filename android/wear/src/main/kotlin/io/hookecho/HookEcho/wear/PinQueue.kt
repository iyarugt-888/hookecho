package io.hookecho.HookEcho.wear

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.os.BatteryManager
import android.os.PowerManager
import java.time.Instant
import java.time.ZoneId
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONArray
import org.json.JSONObject

/*
 * Which pins are to be read, how far each has come, and why one waits. The dashboard shows it, and
 * it is kept on the watch: what was asked for with no signal is still asked for after a restart.
 */

/** What of a model pin is read first: the hour it is about, that hour in the other run, then the rest of the lines. */
internal enum class PinStage(val words: String) { Hour("Reading hour"), Comparison("Reading comparison"), Rest("Reading curve") }

internal enum class TaskState { Queued, Reading, Done, Failed, Cancelled }

/** The last time pin [id] was asked for. [asked]: by a person. [at]: when it came to this state. */
internal data class PinTask(val id: Int, val state: TaskState, val asked: Boolean, val at: Long, val stage: PinStage? = null, val why: String? = null) {
    val open get() = state == TaskState.Queued || state == TaskState.Reading

    fun json(): JSONObject = JSONObject().put("id", id).put("state", state.name).put("asked", asked).put("at", at)
        .put("stage", stage?.name).put("why", why)

    companion object {
        fun parse(o: JSONObject?): PinTask? = runCatching {
            PinTask(requireNotNull(o).getInt("id"), TaskState.valueOf(o.getString("state")), o.getBoolean("asked"), o.getLong("at"),
                if (o.has("stage")) PinStage.valueOf(o.getString("stage")) else null, if (o.has("why")) o.getString("why") else null)
        }.getOrNull()
    }
}

/** What the watch allows at the moment. */
internal data class PinPower(val online: Boolean = true, val saver: Boolean = false, val low: Boolean = false) {
    companion object {
        fun of(c: Context): PinPower {
            val battery = c.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            fun extra(name: String, none: Int) = battery?.getIntExtra(name, none) ?: none
            val level = extra(BatteryManager.EXTRA_LEVEL, 100) * 100 / extra(BatteryManager.EXTRA_SCALE, 100).coerceAtLeast(1)
            return PinPower(c.getSystemService(ConnectivityManager::class.java)?.activeNetwork != null,
                c.getSystemService(PowerManager::class.java)?.isPowerSaveMode == true,
                level <= LOW && extra(BatteryManager.EXTRA_PLUGGED, 0) == 0)
        }
        /** Where Android itself calls a battery low. */
        private const val LOW = 15
    }
}

/** When a pin may be read again by itself, or [why] it is not; [at] is null when no clock decides it. */
internal data class PinNext(val at: Long?, val why: String?)

/** By itself: on the person's schedule, on a network, and never on a low battery or with the saver on. */
internal fun pinNext(p: Pin, checked: Long?, every: Int, power: PinPower, now: Long): PinNext {
    val due = if (p is RadarPin || every == 0) null else maxOf(now, (checked ?: 0) + every * 60L)
    return when {
        power.saver -> PinNext(null, "Battery saver is on")
        power.low -> PinNext(null, "Battery is low")
        !power.online -> PinNext(null, "No connection")
        p is RadarPin -> PinNext(null, "Read with the dashboard open")
        due == null -> PinNext(null, "Only when open or asked")
        else -> PinNext(due, null)
    }
}

/** One line for the queue: where the pin stands, or when it is next and what holds it. */
internal fun taskText(t: PinTask?, next: PinNext, online: Boolean, now: Long, zone: ZoneId = ZoneId.systemDefault()): String {
    fun time(at: Long) = if (at - now < 20 * 3600) WatchTime.time(Instant.ofEpochSecond(at), zone) else WatchTime.date(Instant.ofEpochSecond(at), zone)
    val later = next.why?.let { "$it · tap to read" } ?: "Next about ${time(next.at!!)}"
    return when (t?.state) {
        TaskState.Queued -> if (online) "Waiting its turn · tap to cancel" else "Waiting for a connection · tap to cancel"
        TaskState.Reading -> (t.stage?.words ?: "Reading") + " · tap to cancel"
        TaskState.Failed -> "${t.why ?: "Not read"} · tap to retry"
        TaskState.Cancelled -> "Cancelled · tap to read"
        else -> later
    }
}

internal object PinQueue {
    /** Asked again by hand sooner than this, a pin has nothing new. */
    const val SOON = 60L
    val tasks = MutableStateFlow<Map<Int, PinTask>>(emptyMap())
    private var loaded = false

    private fun prefs(c: Context) = c.getSharedPreferences("pin_queue", Context.MODE_PRIVATE)
    private fun seconds() = System.currentTimeMillis() / 1000

    @Synchronized
    fun load(c: Context): Map<Int, PinTask> {
        if (!loaded) {
            loaded = true
            val a = runCatching { JSONArray(prefs(c).getString("tasks", "[]")) }.getOrNull() ?: JSONArray()
            // What was being read when the app was stopped is yet to be read.
            tasks.value = (0 until a.length()).mapNotNull { PinTask.parse(a.optJSONObject(it)) }
                .associate { it.id to if (it.state == TaskState.Reading) it.copy(state = TaskState.Queued, stage = null) else it }
        }
        return tasks.value
    }

    @Synchronized
    private fun put(c: Context, t: PinTask) {
        load(c)
        val had = tasks.value[t.id]
        tasks.value = tasks.value + (t.id to t)
        // How far a reading has come need not outlive it.
        if (had?.state != t.state || had.asked != t.asked) prefs(c).edit()
            .putString("tasks", JSONArray(tasks.value.values.map { it.json() }).toString()).apply()
    }

    /** Ask for [pins]. One already asked for keeps its place; asked for by a person it goes before what is not. */
    @Synchronized
    fun ask(c: Context, pins: List<Pin>, asked: Boolean, now: Long = seconds()): List<Pin> {
        val have = load(c)
        val ids = PinStore.all(c).map { it.id }.toSet()
        tasks.value = have.filterKeys { it in ids }
        return pins.filter { p ->
            val t = have[p.id]
            when {
                t?.open == true -> { if (asked && !t.asked) put(c, t.copy(asked = true)); asked && !t.asked }
                asked && t?.state == TaskState.Done && now - t.at in 0 until SOON -> false
                else -> { put(c, PinTask(p.id, TaskState.Queued, asked, now)); true }
            }
        }
    }

    /** The pins to read now, those a person asked for first, marked as being read. */
    @Synchronized
    fun take(c: Context, askedOnly: Boolean, now: Long = seconds()): List<Pin> {
        load(c)
        val pins = PinStore.all(c).associateBy { it.id }
        return tasks.value.values.filter { it.state == TaskState.Queued && (it.asked || !askedOnly) }
            .sortedWith(compareBy({ !it.asked }, { it.at })).mapNotNull { t ->
                pins[t.id]?.also { put(c, t.copy(state = TaskState.Reading, stage = null, at = now)) }
            }
    }

    fun reading(id: Int) = tasks.value[id]?.state == TaskState.Reading

    @Synchronized
    fun stage(c: Context, id: Int, stage: PinStage) { tasks.value[id]?.takeIf { it.state == TaskState.Reading }?.let { put(c, it.copy(stage = stage)) } }

    /** It ended, unless it was cancelled meanwhile. */
    @Synchronized
    fun done(c: Context, id: Int, why: String?, now: Long = seconds()) {
        val t = tasks.value[id]?.takeIf { it.state == TaskState.Reading } ?: return
        put(c, t.copy(state = if (why == null) TaskState.Done else TaskState.Failed, stage = null, why = why, at = now))
    }

    @Synchronized
    fun cancel(c: Context, id: Int, now: Long = seconds()) {
        val t = load(c)[id]?.takeIf { it.open } ?: return
        put(c, t.copy(state = TaskState.Cancelled, stage = null, at = now))
    }

    /** The worker was stopped, not the reading cancelled: it is still wanted. */
    @Synchronized
    fun release(c: Context, pins: List<Pin>) = pins.mapNotNull { tasks.value[it.id] }.filter { it.state == TaskState.Reading }
        .forEach { put(c, it.copy(state = TaskState.Queued, stage = null)) }

    /** As after the app was stopped. */
    internal fun forget() { loaded = false; tasks.value = emptyMap() }
}

/** The refresh queue: each pin, where it stands and what a tap does. */
internal fun queueRows(board: PinBoard, now: Long) = buildList<Row> {
    add { ListHeader { androidx.wear.compose.material.Text("Refresh queue") } }
    val open = board.tasks.values.filter { t -> t.open && board.pins.any { it.id == t.id } }
    if (open.isEmpty()) pick("Read all now", if (board.power.online) "Models and radar" else "When there is a connection", board.refresh)
    else pick("Cancel all", "${open.size} to read") { open.forEach { board.cancel(it.id) } }
    for (p in board.pins) {
        val t = board.tasks[p.id]
        val checked = if (p is ModelPin) board.models[p.id]?.checked else null
        pick(p.title, taskText(t, pinNext(p, checked, board.every, board.power, now), board.power.online, now)) {
            if (t?.open == true) board.cancel(p.id) else board.read(p)
        }
    }
    if (board.power.saver || board.power.low) info("${if (board.power.saver) "Battery saver is on" else "Battery is low"}. Pins are read only when you ask.")
}

/** The queue in one line, for the dashboard. */
internal fun queueText(board: PinBoard, now: Long): String {
    val tasks = board.pins.mapNotNull { board.tasks[it.id] }
    val open = tasks.filter { it.open }
    val failed = tasks.count { it.state == TaskState.Failed }
    return when {
        open.isNotEmpty() && !board.power.online -> "${open.size} waiting for a connection"
        open.isNotEmpty() -> open.firstOrNull { it.state == TaskState.Reading }?.stage?.words?.let { "$it · ${open.size} left" } ?: "${open.size} to read"
        failed > 0 -> "$failed not read · tap to retry"
        board.power.saver -> "Waiting: battery saver"
        board.power.low -> "Waiting: battery low"
        else -> board.pins.mapNotNull { p -> pinNext(p, (p as? ModelPin)?.let { board.models[it.id]?.checked }, board.every, board.power, now).at }.minOrNull()
            ?.let { "Next about ${WatchTime.time(Instant.ofEpochSecond(it))}" } ?: "Only when open or asked"
    }
}
