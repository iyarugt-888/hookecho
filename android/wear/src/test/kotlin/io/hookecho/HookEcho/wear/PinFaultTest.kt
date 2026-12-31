package io.hookecho.HookEcho.wear

import android.content.Context
import android.os.PowerManager
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.time.ZoneId
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The recorded NOMADS runs when something goes wrong: the server, the battery, the place or the run itself. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PinFaultTest {
    private val c get() = ApplicationProvider.getApplicationContext<Context>()
    private val home = ModelView(35.33, -97.60, "Home", lead = 3, pinRun = Recorded.OLD)
    private val celsius = WatchSettings(fahrenheit = false)

    @org.junit.Before fun start() {
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(c,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        PinQueue.forget()
        PinStore.coming.value = emptyMap()
    }
    private fun add(v: ModelView, before: Boolean = false) = PinStore.add(c) { ModelPin(it, v, before) } as ModelPin
    private fun state(p: Pin) = PinQueue.load(c)[p.id]
    private fun read(s: Recorded.Server, gapMs: Long = 0, get: (String) -> ByteArray = s::get) = runBlocking {
        PinWorker.readAll(c, PinQueue.take(c, false), PointRuns(File(c.filesDir, "models"), { s.now }, gapMs, get))
    }

    @Test fun aServerThatIsAwayIsAskedOnceForAllPins() {
        val pins = listOf(add(home), add(home.copy(lead = 6)), add(home.copy(field = PointField.Dew)))
        val s = Recorded.Server().apply { down = true }
        PinQueue.ask(c, pins, true)
        read(s)
        assertEquals("one try, not one a pin", 1, s.asked.size)
        assertEquals(List(3) { "No connection" }, pins.map { state(it)?.why })
    }

    @Test fun aBusyServerIsNotCalledALostConnection() {
        val pins = listOf(add(home), add(home.copy(lead = 6)))
        PinQueue.ask(c, pins, true)
        val asked = ArrayList<String>()
        read(Recorded.Server()) { asked += it; error("HTTP 503") }
        assertEquals("not pressed for each pin", 1, asked.size)
        assertEquals(List(2) { "NOAA server busy" }, pins.map { state(it)?.why })
        // Part of the way: what came stays, with the reason.
        PinQueue.ask(c, listOf(pins[0]), true, now = System.currentTimeMillis() / 1000 + 100)
        val s = Recorded.Server()
        read(s) { url -> if (s.asked.size >= 8) error("HTTP 429") else s.get(url) }
        val r = PinStore.model(c, pins[0])!!
        assertTrue(r.compared(pins[0]))
        assertEquals("NOAA server busy", r.why)
        assertEquals(TaskState.Failed, state(pins[0])!!.state)
    }

    @Test fun whatTheSaverHeldBackIsTakenUpWhenItIsOff() {
        val p = add(home)
        val saver = shadowOf(c.getSystemService(PowerManager::class.java))
        assertTrue("asked for by itself", PinWorker.stale(c, radar = false))
        assertEquals(TaskState.Queued, state(p)!!.state)
        // The saver came on before its turn: the worker left it in the queue and ended.
        saver.setIsPowerSaveMode(true)
        c.getSharedPreferences("pins_asked", Context.MODE_PRIVATE).edit().clear().commit()
        assertFalse(PinWorker.stale(c, radar = false))
        saver.setIsPowerSaveMode(false)
        assertTrue("still wanted, so there is work for it again", PinWorker.stale(c, radar = false))
        assertFalse("and not again within five minutes", PinWorker.stale(c, radar = false))
    }

    @Test fun aRemovedPinIsNotReadToItsEnd() {
        val old = add(home)
        PinQueue.ask(c, listOf(old), true)
        val s = Recorded.Server()
        var next: ModelPin? = null
        read(s) { url ->
            s.get(url).also {
                if (s.asked.size == 3) {
                    PinStore.save(c, emptyList())
                    next = add(home.copy(lat = 35.32, lon = -97.62, place = "Moved"))
                }
            }
        }
        assertTrue("${s.asked.size} asked for", s.asked.size <= 4)
        assertNull("the old place's value is not the new one's", PinStore.model(c, next!!))
        assertTrue(PinStore.coming.value.isEmpty())
        // The new place is read as its own, with nothing of the other in it.
        val moved = Recorded.Server()
        PinQueue.ask(c, listOf(next!!), true)
        read(moved)
        val r = PinStore.model(c, next!!)!!
        assertEquals(listOf(35.32, -97.62), listOf(r.line.key.lat, r.line.key.lon))
        assertEquals(r.line.key.lat, r.ref!!.key.lat, 0.0)
        assertTrue(moved.asked.filter { "wrfsfcf" in it }.all { "toplat=35.36" in it })
    }

    @Test fun aNewerRunThatIsPartlyOutIsNamed() {
        val s = Recorded.Server()
        // 00Z has only begun: its first six hours are listed.
        val late = Regex("""hrrr\.t00z\.wrfsfcf(\d\d)""")
        val p = add(home.copy(pinRun = 0), before = true)
        PinQueue.ask(c, listOf(p), true)
        read(s) { url ->
            val got = s.get(url)
            if ("wrfsfcf" in url) got else String(got, Charsets.ISO_8859_1).lines()
                .filter { l -> late.find(l)?.let { it.groupValues[1].toInt() <= 5 } ?: true }.joinToString("\n").toByteArray(Charsets.ISO_8859_1)
        }
        val r = PinStore.model(c, p)!!
        assertTrue("an older run was read", r.line.key.run < Recorded.NEW)
        assertEquals(Recorded.NEW to 5, r.newer)
        assertEquals("kept", r.newer, ModelReading.parse(r.json())!!.newer)
        val g = p.glance(r, celsius, Recorded.NEW + 3600, ZoneId.of("America/Chicago"))
        assertTrue(g.source, g.source.endsWith("Newer 00Z only to f05"))
    }

    /** NOMADS' own spacing and 0.3 s an answer, through the queue as the app runs it. */
    @Test fun replayTiming() {
        val pins = listOf(add(home), add(home.copy(lead = 6)))
        val s = Recorded.Server()
        val t0 = System.nanoTime()
        val seen = LinkedHashMap<String, Long>()
        var bytes = 0L
        fun note() {
            for (p in pins) {
                val r = PinStore.model(c, p) ?: continue
                val ms = (System.nanoTime() - t0) / 1_000_000
                seen.putIfAbsent("f0${p.view.lead} value", ms)
                if (r.compared(p)) seen.putIfAbsent("f0${p.view.lead} comparison", ms)
            }
        }
        PinQueue.ask(c, pins, true)
        read(s, 550) { url -> note(); Thread.sleep(300); s.get(url).also { bytes += it.size } }
        note()
        println("REPLAY $seen, curves ${(System.nanoTime() - t0) / 1_000_000} ms, ${s.asked.size} requests, ${s.asked.size - s.asked.toSet().size} twice, $bytes bytes")
        assertEquals("asked twice", s.asked.size, s.asked.toSet().size)
        assertEquals(listOf(TaskState.Done, TaskState.Done), pins.map { state(it)!!.state })
        assertTrue("$seen", seen.getValue("f06 value") < seen.getValue("f03 comparison"))
    }
}
