package io.hookecho.HookEcho.wear

import android.content.Context
import android.os.PowerManager
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.io.IOException
import java.time.ZoneId
import kotlinx.coroutines.*
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** One reader for everything: no hour is asked for twice, whoever wants it. Over the recorded NOMADS runs. */
class PinReadingTest {
    @get:Rule val tmp = TemporaryFolder()
    private val celsius = WatchSettings(fahrenheit = false)
    private val zone = ZoneId.of("America/Chicago")
    private fun pin(lead: Int, id: Int = lead) = ModelPin(id, ModelView(35.33, -97.60, "Home", lead = lead, pinRun = Recorded.OLD), before = false)
    private fun hours(s: Recorded.Server) = s.asked.filter { "wrfsfcf" in it }

    @Test fun theHourComesFirstThenItsComparisonThenTheRest() = runBlocking {
        val s = Recorded.Server()
        val r = PinReader(pin(3), s.runs(tmp.root), s.now)
        val first = r.read(PinStage.Hour)
        assertEquals("one listing and one hour", 1, hours(s).size)
        val g = pin(3).glance(first, celsius, Recorded.NEW + 7200, zone)
        assertEquals("a value is not a change", ReadingState.Missing, g.state)
        assertEquals("—", g.short)
        assertTrue(g.value, g.value.endsWith("°C · not compared yet"))
        val second = r.read(PinStage.Comparison)
        assertEquals(2, hours(s).size)
        assertTrue(second.compared(pin(3)))
        val change = pin(3).glance(second, celsius, Recorded.NEW + 7200, zone)
        assertEquals(ReadingState.Reading, change.state)
        val all = r.read(PinStage.Rest)
        assertEquals("the same change with the curve", change.value, pin(3).glance(all, celsius, Recorded.NEW + 7200, zone).value)
        assertEquals((2..14).toList(), all.line.published)
        assertEquals(s.asked.size, s.asked.toSet().size)
    }

    @Test fun twoReadersAtOnceNeverAskForTheSameHour() = runBlocking {
        val s = Recorded.Server()
        val runs = PointRuns(tmp.root, { s.now }, 0) { Thread.sleep(3); s.get(it) }
        // Two pins on one run, the same pin again from another worker, and an open chart.
        val key = pin(3).view.key(Recorded.NEW)
        val got = listOf(pin(3), pin(6), pin(3)).map { p -> async(Dispatchers.Default) { readPin(p, runs, s.now) } }
        val chart = async(Dispatchers.Default) { runs.load(key, (0..18).toList(), 3) }
        assertTrue(got.awaitAll().all { it.ref != null && it.why == null })
        assertTrue(chart.await().complete)
        assertEquals("asked twice: ${s.asked.groupBy { it }.filter { it.value.size > 1 }.keys}", s.asked.size, s.asked.toSet().size)
        assertEquals("the whole line is kept, whoever wrote last", (0..18).toSet(), s.runs(tmp.root).saved(key)!!.samples.keys)
        assertEquals(s.asked.size, runs.requests)
    }

    @Test fun anOldResultNeverReplacesANewer() {
        fun line(run: Long, vararg h: Int) = RunLine(pin(3).view.key(run), h.toList(), h.associateWith { PointSample(run + it * 3600L, run + it * 3600L, 280.0 + it) })
        val whole = ModelReading(line(Recorded.NEW, 3), line(Recorded.OLD, 9), 1000)
        assertTrue(whole.compared(pin(3)))
        assertEquals("an older run", whole, whole.or(ModelReading(line(Recorded.OLD, 3), line(Recorded.OLD - 21600, 9), 2000), pin(3)))
        assertEquals("a reading begun earlier", whole, whole.or(whole.copy(checked = 900, why = "x"), pin(3)))
        val half = ModelReading(line(Recorded.NEW + 3600, 3), null, 2000, "No connection")
        assertEquals("a value alone does not take a comparison's place", whole.copy(checked = 2000, why = "No connection"), whole.or(half, pin(3)))
        assertEquals("the first of anything is shown", half, half.copy(ref = null, checked = 1).or(half, pin(3)))
    }

    @Test fun aThresholdIsInTheUnitsShownAndNamesTheNextHour() {
        val r = runBlocking { readPin(pin(3), Recorded.Server().runs(tmp.root), Recorded.NEW + 7200) }
        val f = WatchSettings(fahrenheit = true)
        assertEquals("3.0°F", pin(3).leastText(f))
        val five = pin(3).nextWorth(f)
        assertEquals("5.0°F", five.leastText(f))
        assertEquals("kept as degrees, whatever is shown", "2.8°C", five.leastText(celsius))
        assertEquals("round to the least", "1.0°F", five.nextWorth(f).nextWorth(f).leastText(f))
        assertEquals(five, parsePin(org.json.JSONObject(five.json().toString())))
        assertNull("an old pin has the usual one", (parsePin(org.json.JSONObject(pin(3).json().toString())) as ModelPin).worth)
        val now = Recorded.NEW + 7200
        val loose = pin(3).copy(worth = .01).glance(r, celsius, now, zone)
        val strict = pin(3).copy(worth = 40.0).glance(r, celsius, now, zone)
        assertTrue(loose.next!!, loose.next!!.startsWith("Next "))
        assertFalse(loose.minor)
        assertTrue(strict.next!!, strict.next!!.startsWith("Under 40.0°C to "))
        assertTrue("the same number, quietly", strict.minor && strict.value == loose.value)
        val face = modelSlots(pin(3).copy(worth = 40.0), r, celsius, now, zone).first().reading
        assertTrue(face.toString(), face.toString().contains("under your 40.0°C"))
        // Every field's list is round numbers in its unit, and survives the trip there and back.
        for (s in listOf(f, celsius, WatchSettings(rainMm = true, speedUnit = SpeedUnit.MetresPerSecond))) for (field in PointField.entries) for (t in field.thresholds(s))
            assertEquals(t, field.change(field.fromShown(t, s), s), 1e-9)
    }

    @Test fun whatAPinWaitsFor() {
        val now = Recorded.NEW
        val p = pin(3)
        assertEquals(PinNext(now + 9000, null), pinNext(p, now - 1800, 180, PinPower(), now))
        assertEquals(PinNext(now, null), pinNext(p, now - 90000, 180, PinPower(), now))
        assertEquals("Battery saver is on", pinNext(p, now, 180, PinPower(saver = true), now).why)
        assertEquals("Battery is low", pinNext(p, now, 180, PinPower(low = true), now).why)
        assertEquals("No connection", pinNext(p, now, 180, PinPower(online = false), now).why)
        assertEquals("Only when open or asked", pinNext(p, now, 0, PinPower(), now).why)
        val next = pinNext(p, now - 1800, 180, PinPower(), now)
        assertEquals("Next about 8:30 pm", taskText(null, next, true, now, zone).replace('\u202f', ' '))
        assertEquals("No connection · tap to retry", taskText(PinTask(3, TaskState.Failed, true, now, why = "No connection"), next, true, now, zone))
        assertEquals("Waiting for a connection · tap to cancel", taskText(PinTask(3, TaskState.Queued, true, now), next, false, now, zone))
    }

    /** With NOMADS' spacing and 0.3 s an answer, as `PinTimingTest` was run on the base. */
    @Test fun timing() = runBlocking {
        val s = Recorded.Server()
        val runs = PointRuns(tmp.root, { s.now }) { Thread.sleep(300); s.get(it) }
        val pins = listOf(pin(3), pin(6))
        val t0 = System.nanoTime()
        fun ms() = (System.nanoTime() - t0) / 1_000_000
        val at = HashMap<PinStage, Long>()
        val readers = pins.map { it to PinReader(it, runs, s.now) }
        for (stage in PinStage.entries) for ((p, r) in readers) {
            r.read(stage)
            if (p == pins[0]) at[stage] = ms()
            println("TIMING pin f0${p.view.lead} $stage at ${ms()} ms, ${runs.requests} requests, ${runs.bytes} bytes")
        }
        assertEquals(s.asked.size, s.asked.toSet().size)
        assertTrue("$at", at.getValue(PinStage.Hour) < at.getValue(PinStage.Rest) / 5)
        val warm = System.nanoTime()
        PinReader(pins[0], runs, s.now).let { r -> PinStage.entries.forEach { r.read(it) } }
        println("TIMING again, all kept: ${(System.nanoTime() - warm) / 1000} us, no request")
        assertEquals(s.asked.size, runs.requests)
    }
}

/** The queue as the app keeps it: cancelled, retried, held back and taken up again after a restart. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PinQueueTest {
    private val c get() = ApplicationProvider.getApplicationContext<Context>()
    private val home = ModelView(35.33, -97.60, "Home", lead = 3, pinRun = Recorded.OLD)
    private lateinit var a: ModelPin
    private lateinit var b: ModelPin

    @org.junit.Before fun pins() {
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(c,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        PinQueue.forget()
        a = PinStore.add(c) { ModelPin(it, home, before = false) } as ModelPin
        b = PinStore.add(c) { ModelPin(it, home.copy(lead = 6), before = false) } as ModelPin
    }
    private fun state(p: Pin) = PinQueue.load(c)[p.id]?.state
    private fun read(s: Recorded.Server, asked: Boolean = true, get: (String) -> ByteArray = s::get) = runBlocking {
        PinWorker.readAll(c, PinQueue.take(c, asked), PointRuns(File(c.filesDir, "models"), { s.now }, 0, get))
    }

    @Test fun bothFirstValuesComeBeforeEitherCurve() {
        val s = Recorded.Server()
        PinQueue.ask(c, listOf(a, b), true)
        val seen = ArrayList<String>()
        read(s) { url ->
            fun has(p: ModelPin) = PinStore.model(c, p)?.let { if (it.compared(p)) "change" else "value" } ?: "nothing"
            seen += "${has(a)}, ${has(b)}"
            s.get(url)
        }
        val steps = seen.distinct()
        assertEquals("nothing, nothing", steps[0])
        assertTrue("$steps", steps.indexOf("value, value") in 1 until steps.indexOf("change, value"))
        assertEquals("change, change", steps.last())
        assertEquals("two pins on one run share what is read", s.asked.size, s.asked.toSet().size)
        assertEquals(listOf(TaskState.Done, TaskState.Done), listOf(state(a), state(b)))
        assertTrue("asked again at once: nothing new", PinQueue.ask(c, listOf(a, b), true).isEmpty())
        // A newer run on its way does not blank what is up, nor pass for it.
        assertTrue(PinStore.coming.value.isEmpty())
    }

    @Test fun cancelledFromTheQueueAndRetriedAfterAFailure() {
        val s = Recorded.Server()
        PinQueue.ask(c, listOf(a, b), true)
        PinWorker.cancel(c, b.id)
        read(s)
        assertEquals(listOf(TaskState.Done, TaskState.Cancelled), listOf(state(a), state(b)))
        assertNull(PinStore.model(c, b))
        // In the middle of its own reading: what it was then is what is left.
        PinQueue.ask(c, listOf(b), true)
        val t = Recorded.Server()
        read(t) { url -> t.get(url).also { if (t.asked.size == 3) PinWorker.cancel(c, b.id) } }
        assertEquals(TaskState.Cancelled, state(b))
        assertTrue("${t.asked.size}", t.asked.size <= 4)
        // No network: said, and asked for again on request.
        val held = PinStore.model(c, a)!!
        s.down = true
        s.now += 700
        PinQueue.ask(c, listOf(a), false, now = System.currentTimeMillis() / 1000 + 100)
        PinWorker.now(c, a.id)
        read(s)
        assertEquals(TaskState.Failed, state(a))
        assertEquals("No connection", PinQueue.load(c)[a.id]!!.why)
        assertEquals("what was read stays, with its own time", held.line.read, PinStore.model(c, a)!!.line.read)
        s.down = false
        assertTrue(PinWorker.now(c, a.id))
        read(s)
        assertEquals(TaskState.Done, state(a))
        assertNull(PinStore.model(c, a)!!.why)
    }

    @Test fun askedForWithNoSignalItIsStillAskedForAfterARestart() {
        PinQueue.ask(c, listOf(a), true)
        PinQueue.take(c, true)
        PinQueue.ask(c, listOf(b), false)
        assertEquals(TaskState.Reading, state(a))
        PinQueue.forget()
        assertEquals("cut off, so still to be read", TaskState.Queued, state(a))
        assertTrue(PinQueue.load(c)[a.id]!!.asked)
        assertEquals("only what was asked for on a low battery", listOf<Pin>(a), PinQueue.take(c, true))
        assertEquals(listOf<Pin>(b), PinQueue.take(c, false))
    }

    @Test fun theBatterySaverHoldsBackWhatNobodyAskedFor() {
        shadowOf(c.getSystemService(PowerManager::class.java)).setIsPowerSaveMode(true)
        val power = PinPower.of(c)
        assertTrue(power.saver)
        PinWorker.stale(c, radar = true)
        assertTrue(PinQueue.load(c).isEmpty())
        val board = PinBoard(listOf(a, b), power = power)
        assertEquals("Waiting: battery saver", queueText(board, Recorded.NEW))
        assertTrue("asked for by hand it is read", PinWorker.now(c))
    }

    @Test fun aMissingComparisonIsSaidAndAThresholdKeepsTheReading() {
        val s = Recorded.Server().apply { hidden = setOf("t2m-2026122618-09") }
        PinQueue.ask(c, listOf(a), true)
        read(s)
        val r = PinStore.model(c, a)!!
        assertTrue(r.compared(a))
        assertEquals("Hour missing in 18Z", a.glance(r, WatchSettings(), Recorded.NEW + 7200).value)
        assertEquals(TaskState.Done, state(a))
        PinStore.change(c, a.copy(worth = 1.0))
        val changed = PinStore.find(c, a.id) as ModelPin
        assertEquals(1.0, changed.worth)
        assertEquals("read for the same pin", r, PinStore.model(c, changed))
        assertEquals("not a second pin", changed, PinStore.add(c) { ModelPin(it, home, before = false) })
    }
}
