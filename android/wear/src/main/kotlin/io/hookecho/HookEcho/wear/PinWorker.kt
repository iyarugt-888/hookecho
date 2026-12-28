package io.hookecho.HookEcho.wear

import android.content.Context
import android.graphics.Bitmap
import androidx.work.*
import java.io.File
import java.io.IOException
import java.time.Instant
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking

/** The hours a pin needs: from now (or the run's start) over the next [AHEAD], and the one chosen. */
internal fun pinHours(run: Long, leads: List<Int>, lead: Int, now: Long): List<Int> {
    val first = ((now - run) / 3600).toInt().coerceIn(0, lead)
    return leads.filter { it in first..first + AHEAD || it == lead }
}
private const val AHEAD = 12

/**
 * Read a pin's line and its reference: about a dozen hours of each, 200 bytes an hour, and only
 * those not on the watch already. An hour or a run that is not there is not replaced by another.
 */
internal suspend fun readPin(pin: ModelPin, runs: PointRuns, now: Long, keep: Set<RunKey> = emptySet()): ModelReading {
    val v = pin.view
    fun wanted(c: Cycle) = if (v.run == 0L) c.ready(v.lead) else c.run == v.run
    val cycle = runs.cycles(v.model, enough = ::wanted).firstOrNull(::wanted)
    var why: String? = null
    /** Read [hours] of [key], first the one the pin is about; with it, a broken-off line still says something. */
    suspend fun read(key: RunKey, hours: List<Int>, main: Int): RunLine? {
        var got: RunLine? = null
        return try { runs.load(key, hours, main, keep + key, part = true) { got = it } } catch (e: IOException) {
            why = e.message
            got?.takeIf { main in it.samples || main in it.missing }
        }
    }
    val line = when {
        cycle != null -> read(v.key(cycle.run), pinHours(cycle.run, cycle.leads, v.lead, now), v.lead)
        v.run != 0L -> runs.saved(v.key(v.run)).also { why = "Run no longer published" }
        else -> null
    } ?: throw IOException(why ?: "No run reaches ${v.lead} h yet")
    val run = line.key.run
    val valid = run + v.lead * 3600L
    val model = if (pin.before) v.model else v.pinModel
    fun reaches(c: Cycle) = (valid - c.run) % 3600 == 0L && ((valid - c.run) / 3600).toInt() in c.leads
    fun against(c: Cycle) = if (pin.before) c.run < run && reaches(c) else c.run == v.pinRun
    val other = runs.cycles(model, enough = ::against).firstOrNull(::against)
    val ref = when {
        other != null -> {
            val key = v.key(other.run).copy(model = model)
            val shared = line.published.map { ((run - other.run) / 3600).toInt() + it }.filter { it in other.leads }
            if (shared.isEmpty()) null.also { why = "No hour in common" } else read(key, shared, ((valid - other.run) / 3600).toInt())
        }
        pin.before -> null.also { why = "No earlier run reaches this hour" }
        else -> v.pin?.let(runs::saved).also { if (it == null) why = "Pinned run no longer published" }
    }
    return ModelReading(line, ref, now, why)
}

/** Reads the pins in the background: never while the tile or a face is being drawn. */
class PinWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    @Volatile private var job: Job? = null
    override fun onStopped() { job?.cancel() }

    override fun doWork(): Result = try {
        runBlocking {
            job = coroutineContext[Job]
            if (isStopped) throw CancellationException()
            val only = inputData.getInt("pin", 0)
            val pins = PinStore.all(applicationContext).filter { only == 0 || it.id == only }
            // A scan is out of date within the half hour, so nothing reads radar behind a dark screen.
            readAll(applicationContext, pins.filter { it is ModelPin || inputData.getBoolean("radar", false) })
        }
        Result.success()
    } catch (e: CancellationException) { Result.success() } finally { PinTile.refresh(applicationContext) }

    companion object {
        private const val PERIODIC = "pins-refresh"
        private const val NOW = "pins-refresh-now"
        private const val GAP_MS = 5 * 60_000L

        suspend fun readAll(c: Context, pins: List<Pin>, runs: PointRuns = PointRuns(File(c.filesDir, "models"))) {
            val now = System.currentTimeMillis() / 1000
            val models = pins.filterIsInstance<ModelPin>()
            val keep = PinStore.all(c).filterIsInstance<ModelPin>().mapNotNull { PinStore.model(c, it) }
                .flatMap { listOfNotNull(it.line.key, it.ref?.key) }.toSet()
            for (p in models) {
                val got = try { readPin(p, runs, now, keep) } catch (e: IOException) {
                    // What was read before stays under its own runs, with what went wrong now.
                    PinStore.model(c, p)?.copy(checked = now, why = e.message.takeIf { e.cause == null } ?: "No connection")
                }
                if (got != null) PinStore.publish(c, p, got.json())
            }
            for (p in pins.filterIsInstance<RadarPin>()) runCatching { radar(c, p) }
        }

        private fun radar(c: Context, p: RadarPin) {
            val site = loadSites(c).firstOrNull { it.id == p.site } ?: return
            Radar().use { r ->
                r.load(site, p.product, 1, p.tilt)
                val loop = r.render(View(p.lat, p.lon, 7.5), SIZE, SIZE) ?: return
                val scan = loop.times.lastOrNull() ?: return
                val strongest = if (p.product.hasStrength) r.strongestNear(p.lat, p.lon, Snapshot.NEAR_KM) else null
                val image = Bitmap.createBitmap(SIZE, SIZE, Bitmap.Config.ARGB_8888)
                android.graphics.Canvas(image).drawBitmap(loop.frames.last(), 0f, 0f, null)
                PinStore.publish(c, p, Snapshot.Meta(p.site, p.product, scan, strongest, p.lat, p.lon,
                    generation = p.id.toString(), origin = "Pin", level3Code = p.product.codeAt(p.tilt)).toJson(), image, scan.epochSecond)
            }
        }
        private const val SIZE = 128

        /** On the person's schedule, on a network, and not on a low battery. */
        fun schedule(c: Context) = runCatching {
            val every = PinStore.every(c)
            val work = WorkManager.getInstance(c)
            if (every == 0 || PinStore.all(c).none { it is ModelPin }) { work.cancelUniqueWork(PERIODIC); return@runCatching }
            work.enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.UPDATE,
                PeriodicWorkRequestBuilder<PinWorker>(every.toLong(), TimeUnit.MINUTES).setConstraints(
                    Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).setRequiresBatteryNotLow(true).build()).build())
        }

        /** What an open dashboard or a drawn tile finds old is asked for, at most every five minutes and not on a low battery. */
        @Synchronized
        fun stale(c: Context, radar: Boolean) {
            val now = System.currentTimeMillis()
            val pins = PinStore.all(c)
            val old = pins.any { p -> when (p) {
                is ModelPin -> (PinStore.model(c, p)?.checked ?: 0) * 1000 !in now - 30 * 60_000L..now
                is RadarPin -> radar && PinStore.radar(c, p)?.scan?.let { radarAge(it, Instant.ofEpochMilli(now)) } != RadarAge.Current
            } }
            if (!old) return
            val p = c.getSharedPreferences("pins_asked", Context.MODE_PRIVATE)
            if (now - p.getLong("last", 0) in 0 until GAP_MS) return
            p.edit().putLong("last", now).apply()
            enqueue(c, ExistingWorkPolicy.KEEP, 0, radar, false)
        }

        /** Asked for by hand: [pin], or 0 for all. */
        fun now(c: Context, pin: Int = 0) = enqueue(c, ExistingWorkPolicy.REPLACE, pin, true, true)

        private fun enqueue(c: Context, policy: ExistingWorkPolicy, pin: Int, radar: Boolean, asked: Boolean) = runCatching {
            WorkManager.getInstance(c).enqueueUniqueWork(NOW, policy, OneTimeWorkRequestBuilder<PinWorker>()
                .setInputData(workDataOf("pin" to pin, "radar" to radar))
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).setRequiresBatteryNotLow(!asked).build()).build())
        }
    }
}
