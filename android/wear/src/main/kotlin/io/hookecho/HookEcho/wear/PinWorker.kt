package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.Bitmap
import androidx.work.*
import java.io.IOException
import java.time.Instant
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.supervisorScope

/** The hours a pin needs: from now (or the run's start) over the next [AHEAD], and the one chosen. */
internal fun pinHours(run: Long, leads: List<Int>, lead: Int, now: Long): List<Int> {
    val first = ((now - run) / 3600).toInt().coerceIn(0, lead)
    return leads.filter { it in first..first + AHEAD || it == lead }
}
private const val AHEAD = 12

/**
 * Reads one pin a stage at a time, so that several can take turns: the hour it is about, that hour
 * in the run it is compared with, then about a dozen hours of each. 200 bytes an hour, and only
 * those not on the watch already. An hour or a run that is not there is not replaced by another.
 */
internal class PinReader(private val pin: ModelPin, private val runs: PointRuns, private val now: Long, private val keep: Set<RunKey> = emptySet(),
    private val since: Long = runs.mark()) {
    private val v = pin.view
    private var why: String? = null
    private var newer: Pair<Long, Int>? = null
    private var cycle: Cycle? = null
    private var other: Cycle? = null
    private lateinit var line: RunLine
    private var ref: RunLine? = null
    private val valid get() = line.key.run + v.lead * 3600L

    /** Read [hours] of [key], first the one the pin is about; with it, a broken-off line still says something. */
    private suspend fun read(key: RunKey, hours: List<Int>, main: Int): RunLine? {
        var got: RunLine? = null
        return try { runs.load(key, hours, main, keep + key, part = true, since = since) { got = it } } catch (e: IOException) {
            if (got?.let { main in it.missing } != true) why = e.words()
            // Nothing from this server now: the next pin would only wait for the same.
            if (e.lost) lost = e
            got?.takeIf { main in it.samples || main in it.missing }
        }
    }

    /** Why the server cannot be reached, once it could not. */
    var lost: IOException? = null
        private set

    suspend fun read(stage: PinStage): ModelReading {
        when (stage) {
            PinStage.Hour -> {
                fun wanted(c: Cycle) = if (v.run == 0L) c.ready(v.lead) else c.run == v.run
                val all = runs.cycles(v.model, enough = ::wanted)
                val c = all.firstOrNull(::wanted)
                cycle = c
                // The one before it is shown, and why.
                if (v.run == 0L) newer = all.firstOrNull()?.takeIf { it.run > (c?.run ?: it.run) }?.let { it.run to it.leads.last() }
                line = when {
                    c != null -> read(v.key(c.run), listOf(v.lead), v.lead)
                    v.run != 0L -> runs.saved(v.key(v.run)).also { why = "Run no longer published" }
                    else -> null
                } ?: throw lost ?: IOException(why ?: "No run reaches ${v.lead} h yet")
            }
            PinStage.Comparison -> {
                val run = line.key.run
                val model = if (pin.before) v.model else v.pinModel
                fun reaches(c: Cycle) = (valid - c.run) % 3600 == 0L && ((valid - c.run) / 3600).toInt() in c.leads
                fun against(c: Cycle) = if (pin.before) c.run < run && reaches(c) else c.run == v.pinRun
                val o = runs.cycles(model, enough = ::against).firstOrNull(::against)
                other = o
                val hour = if (o == null) 0 else ((valid - o.run) / 3600).toInt()
                ref = when {
                    o != null -> if (hour in o.leads) read(v.key(o.run).copy(model = model), listOf(hour), hour) else null
                    pin.before -> null.also { why = "No earlier run reaches this hour" }
                    else -> v.pin?.let(runs::saved).also { if (it == null) why = "Pinned run no longer published" }
                }
            }
            PinStage.Rest -> {
                cycle?.let { c -> read(line.key, pinHours(c.run, c.leads, v.lead, now), v.lead)?.let { line = it } }
                other?.let { o ->
                    val key = v.key(o.run).copy(model = if (pin.before) v.model else v.pinModel)
                    val shared = line.published.map { ((line.key.run - o.run) / 3600).toInt() + it }.filter { it in o.leads }
                    if (shared.isEmpty()) why = "No hour in common" else read(key, shared, ((valid - o.run) / 3600).toInt())?.let { ref = it }
                }
            }
        }
        return ModelReading(line, ref, now, why, newer)
    }
}

/** All of a pin at once. */
internal suspend fun readPin(pin: ModelPin, runs: PointRuns, now: Long, keep: Set<RunKey> = emptySet()): ModelReading =
    PinReader(pin, runs, now, keep).let { r -> PinStage.entries.map { r.read(it) }.last() }

/** Reads the [PinQueue]: never while the tile or a face is being drawn. */
class PinWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    @Volatile private var job: Job? = null
    override fun onStopped() { job?.cancel() }

    override fun doWork(): Result = try {
        runBlocking {
            job = coroutineContext[Job]
            if (isStopped) throw CancellationException()
            val c = applicationContext
            val asked = inputData.getBoolean("asked", false)
            val periodic = inputData.getBoolean("periodic", false)
            // Radar is out of date within the half hour, so nothing reads it behind a dark screen.
            if (periodic) PinQueue.ask(c, PinStore.all(c).filterIsInstance<ModelPin>(), false)
            // The saver came on since: they stay in the queue, and it says why.
            if (!asked && PinPower.of(c).saver) return@runBlocking
            while (true) {
                val batch = PinQueue.take(c, askedOnly = asked)
                if (batch.isEmpty()) break
                try { readAll(c, batch) } finally { PinQueue.release(c, batch) }
            }
        }
        Result.success()
    } catch (e: CancellationException) { Result.success() } finally { PinTile.refresh(applicationContext) }

    companion object {
        private const val PERIODIC = "pins-refresh"
        private const val NOW = "pins-refresh-now"
        private const val ASKED = "pins-refresh-asked"
        private const val GAP_MS = 5 * 60_000L

        /** The pin being read, for [cancel]. */
        private val running = java.util.concurrent.ConcurrentHashMap<Int, Job>()

        /**
         * First what each pin is about, for all of them, then what each is compared with, then the
         * curves. What was read before stays up until a comparison can take its place.
         */
        suspend fun readAll(c: Context, pins: List<Pin>, runs: PointRuns = PointRuns.shared(c)) = supervisorScope {
            val now = System.currentTimeMillis() / 1000
            val keep = PinStore.all(c).filterIsInstance<ModelPin>().mapNotNull { PinStore.model(c, it) }
                .flatMap { listOfNotNull(it.line.key, it.ref?.key) }.toSet()
            /** Part of a pin's reading that can be cancelled by itself. */
            suspend fun <T> step(p: Pin, work: suspend () -> T): T? {
                if (PinQueue.tasks.value[p.id]?.state == TaskState.Cancelled) return null
                val job = async { work() }
                running[p.id] = job
                return try { job.await() } catch (e: CancellationException) {
                    coroutineContext.ensureActive()
                    null
                } finally { running.remove(p.id, job) }
            }
            val since = runs.mark()
            val readers = LinkedHashMap<ModelPin, PinReader>()
            pins.filterIsInstance<ModelPin>().forEach { readers[it] = PinReader(it, runs, now, keep, since) }
            var lost: IOException? = null
            try {
                for (stage in PinStage.entries) {
                    var shown = false
                    for ((p, reader) in readers.entries.map { it.toPair() }) {
                        PinQueue.stage(c, p.id, stage)
                        val got = try {
                            lost?.let { throw it }
                            step(p) { reader.read(stage) }
                        } catch (e: IOException) {
                            if (e.lost) lost = lost ?: e
                            val why = e.words()
                            // What was read before stays under its own runs, with what went wrong now.
                            PinStore.model(c, p)?.let { PinStore.publish(c, p, it.copy(checked = now, why = why)) }
                            readers.remove(p)
                            PinQueue.done(c, p.id, why)
                            PinStore.coming(p.id, null)
                            continue
                        }
                        lost = lost ?: reader.lost
                        if (got == null) { readers.remove(p); PinStore.coming(p.id, null); continue }
                        val held = PinStore.model(c, p)
                        if (stage == PinStage.Hour && held?.compared(p) == true && held.line.key != got.line.key) PinStore.coming(p.id, got)
                        else {
                            shown = PinStore.publish(c, p, got) || shown
                            PinStore.coming(p.id, null)
                        }
                        if (stage == PinStage.Rest) PinQueue.done(c, p.id, got.why?.takeIf { reader.lost != null })
                    }
                    if (shown && stage == PinStage.Comparison) PinTile.refresh(c)
                }
                for (p in pins.filterIsInstance<RadarPin>()) {
                    val why = try { step(p) { runInterruptible(Dispatchers.IO) { radar(c, p) } } } catch (e: CancellationException) { throw e } catch (e: Exception) { "No connection" }
                    PinQueue.done(c, p.id, why?.takeIf { it.isNotEmpty() })
                }
            } finally { pins.forEach { PinStore.coming(it.id, null) } }
        }

        /** Leave [id] as it was last read. What came of it so far is kept for the next time. */
        fun cancel(c: Context, id: Int) {
            PinQueue.cancel(c, id)
            running[id]?.cancel()
        }

        /** Read and keep the scan. Empty, or why there is none. */
        private fun radar(c: Context, p: RadarPin): String {
            val site = loadSites(c).firstOrNull { it.id == p.site } ?: return "Radar not known"
            Radar().use { r ->
                r.load(site, p.product, 1, p.tilt)
                val loop = r.render(View(p.lat, p.lon, 7.5), SIZE, SIZE) ?: return "No scan"
                val scan = loop.times.lastOrNull() ?: return "No scan"
                val strongest = if (p.product.hasStrength) r.strongestNear(p.lat, p.lon, Snapshot.NEAR_KM) else null
                val image = Bitmap.createBitmap(SIZE, SIZE, Bitmap.Config.ARGB_8888)
                android.graphics.Canvas(image).drawBitmap(loop.frames.last(), 0f, 0f, null)
                PinStore.publish(c, p, Snapshot.Meta(p.site, p.product, scan, strongest, p.lat, p.lon,
                    generation = p.id.toString(), origin = "Pin", level3Code = p.product.codeAt(p.tilt)).toJson(), image, scan.epochSecond)
            }
            return ""
        }
        private const val SIZE = 128

        /** On the person's schedule, on a network, and not on a low battery. */
        fun schedule(c: Context) = runCatching {
            val every = PinStore.every(c)
            val work = WorkManager.getInstance(c)
            if (every == 0 || PinStore.all(c).none { it is ModelPin }) { work.cancelUniqueWork(PERIODIC); return@runCatching }
            work.enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.UPDATE,
                PeriodicWorkRequestBuilder<PinWorker>(every.toLong(), TimeUnit.MINUTES).setInputData(workDataOf("periodic" to true)).setConstraints(
                    Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).setRequiresBatteryNotLow(true).build()).build())
        }

        /** What an open dashboard or a drawn tile finds old is asked for, at most every five minutes, and not on a low battery or with the saver on. True when there is work for it. */
        @Synchronized
        fun stale(c: Context, radar: Boolean): Boolean {
            val now = System.currentTimeMillis()
            val old = PinStore.all(c).filter { p -> when (p) {
                is ModelPin -> (PinStore.model(c, p)?.checked ?: 0) * 1000 !in now - 30 * 60_000L..now
                is RadarPin -> radar && PinStore.radar(c, p)?.scan?.let { radarAge(it, Instant.ofEpochMilli(now)) } != RadarAge.Current
            } }
            if (old.isEmpty()) return false
            val power = PinPower.of(c)
            if (power.saver || power.low) return false
            val p = c.getSharedPreferences("pins_asked", Context.MODE_PRIVATE)
            if (now - p.getLong("last", 0) in 0 until GAP_MS) return false
            p.edit().putLong("last", now).apply()
            // One asked for before and still waiting may have no work left: the saver ends it early.
            val fresh = PinQueue.ask(c, old, false).isNotEmpty()
            val wait = old.any { p -> PinQueue.tasks.value[p.id].let { it?.state == TaskState.Queued && !it.asked } }
            if (fresh || wait) enqueue(c, false, if (fresh) ExistingWorkPolicy.APPEND_OR_REPLACE else ExistingWorkPolicy.KEEP)
            return fresh || wait
        }

        /** Asked for by hand: [pin], or 0 for all. False when all of it was read within the minute. */
        fun now(c: Context, pin: Int = 0): Boolean {
            val pins = PinStore.all(c).filter { pin == 0 || it.id == pin }
            if (PinQueue.ask(c, pins, true).isEmpty()) return false
            enqueue(c, true)
            return true
        }

        /** After a start: what was asked for and not read yet. */
        fun resume(c: Context) {
            val open = PinQueue.load(c).values.filter { it.state == TaskState.Queued }
            if (open.any { it.asked }) enqueue(c, true)
            if (open.any { !it.asked }) enqueue(c, false)
        }

        /** The asked and the unasked have work of their own: one may run on a low battery and the other not. */
        private fun enqueue(c: Context, asked: Boolean, policy: ExistingWorkPolicy = ExistingWorkPolicy.APPEND_OR_REPLACE) = runCatching {
            WorkManager.getInstance(c).enqueueUniqueWork(if (asked) ASKED else NOW, policy, OneTimeWorkRequestBuilder<PinWorker>()
                .setInputData(workDataOf("asked" to asked))
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).setRequiresBatteryNotLow(!asked).build()).build())
        }
    }
}
