package io.hookecho.HookEcho.wear

import java.io.File
import java.io.IOException
import java.util.zip.ZipInputStream
import kotlinx.coroutines.*
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** NOMADS answers recorded 2026-12-27: HRRR 18Z and 00Z, 2 m temperature at Oklahoma City and rain at Seattle. */
internal object Recorded {
    const val OLD = 1798308000L // 2026-12-26 18Z
    const val NEW = OLD + 21600 // 2026-12-27 00Z
    val okc = RunKey(PointModel.Hrrr, PointField.Temp, OLD, 35.33, -97.60)
    val seattle = RunKey(PointModel.Hrrr, PointField.Rain, OLD, 47.60, -122.30)
    val files: Map<String, ByteArray> by lazy {
        ZipInputStream(checkNotNull(javaClass.getResourceAsStream("/nomads_hrrr_20261227.zip"))).use { z ->
            generateSequence { z.nextEntry }.associate { it.name to z.readBytes() }
        }
    }

    /** The server as it was at [now]: what is asked for and not here is a 404, or [down]. */
    class Server(var now: Long = NEW + 7200) {
        val asked = ArrayList<String>()
        var down = false
        var hidden = setOf<String>()
        fun get(url: String): ByteArray {
            synchronized(asked) { asked += url }
            if (down) throw java.net.UnknownHostException("nomads.ncep.noaa.gov")
            val day = Regex("""%2F(hrrr|rap|gfs)\.(\d{8})(?:%2F(\d\d))?""").find(url)!!.groupValues
            val file = Regex("""t(\d\d)z\.wrfsfcf(\d\d)\.grib2&""").find(url)?.groupValues
            val name = if (file == null) "${day[1]}-${day[2]}${day[3]}" else
                (if ("var_TMP" in url) "t2m" else if ("var_APCP" in url) "rain" else "none") + "-${day[2]}${file[1]}-${file[2]}"
            if (name in hidden) error("HTTP 404")
            val got = files[name] ?: error(if (file == null) "HTTP 500" else "HTTP 404")
            if (file != null) return got
            // The listing was recorded once; an earlier hour had fewer runs.
            val cut = java.time.Instant.ofEpochSecond(now - 5400).toString().replace("-", "")
            return String(got, Charsets.ISO_8859_1).lines().filter { l ->
                val t = Regex("""\.t(\d\d)z""").find(l)?.groupValues?.get(1) ?: return@filter true
                day[2] + "T" + t <= cut.take(11)
            }.joinToString("\n").toByteArray(Charsets.ISO_8859_1)
        }
        fun runs(dir: File) = PointRuns(dir, { now }, 0, ::get)
    }
}

class PointRunsTest {
    @get:Rule val tmp = TemporaryFolder()
    private val c = WatchSettings(fahrenheit = false)

    @Test fun listingsNameTheRunsAndTheirHours() = runBlocking {
        val s = Recorded.Server()
        val all = s.runs(tmp.root).cycles(PointModel.Hrrr)
        assertEquals((0..48).toList(), all.first { it.run == Recorded.OLD }.leads)
        assertTrue(all.zipWithNext().all { (a, b) -> a.run > b.run })
        assertEquals(2, s.asked.size)
        val rap = PointModel.Rap.parse(Recorded.OLD, String(Recorded.files.getValue("rap-20261226"), Charsets.ISO_8859_1))
        assertEquals(24, rap.size)
        assertTrue(rap.all { it.leads.last() >= 21 })
        val gfs = PointModel.Gfs.parse(Recorded.OLD, String(Recorded.files.getValue("gfs-2026122618"), Charsets.ISO_8859_1))
        assertEquals(listOf(Cycle(Recorded.OLD, (0..48).toList())), gfs)
        assertEquals("cycles with no directory yet are passed over", gfs, s.runs(tmp.root).cycles(PointModel.Gfs))
        assertFalse("half published", Cycle(1, (0..12).toList()).ready(6))
        assertFalse("too short", Cycle(1, (0..18).toList()).ready(24))
    }

    @Test fun latestSkipsACycleWithAMissingPreferredHour() {
        val newer = Cycle(2, (0..18).filterNot { it == 6 })
        val older = Cycle(1, (0..18).toList())
        assertEquals(older, listOf(newer, older).first { it.ready(6) })
        assertTrue(newer.ready(9))
    }

    @Test fun analysisAloneCannotMakeAnAccumulationChart() {
        val runs = Recorded.Server().runs(tmp.root)
        assertThrows(IOException::class.java) {
            runBlocking { runs.load(Recorded.seattle, listOf(0), 6) }
        }
    }

    @Test fun aRecordedHourIsTheValueAtTheNearestPoint() {
        val v = pointSample(Recorded.okc, 6, Recorded.files.getValue("t2m-2026122618-06"))
        assertEquals(Recorded.OLD + 21600, v.at)
        assertTrue("${v.value}", PointField.Temp.show(v.value, c) in -10.0..25.0)
        // The nearest of six, by the Lambert grid, against the same points worked out by hand.
        val bytes = Recorded.files.getValue("t2m-2026122618-06")
        val near = PointGrib.read(bytes, 35.3153, -97.6378).single().value
        val first = 280.26837158203125 + (0x75 shr 4) / 16.0
        assertEquals("the grid's own first point", first, near, 1e-6)
        for ((what, broken) in mapOf("cut" to bytes.copyOf(120), "not GRIB" to ByteArray(200), "empty" to ByteArray(0)))
            assertThrows(what, IllegalArgumentException::class.java) { PointGrib.read(broken, 35.33, -97.6) }
        assertThrows(IllegalArgumentException::class.java) { PointGrib.read(bytes, 36.5, -97.6) }
        assertThrows("another hour", IllegalArgumentException::class.java) { pointSample(Recorded.okc, 7, bytes) }
    }

    @Test fun rainUsesTheAmountPreferenceIndependentlyOfTemperature() {
        for (field in listOf(PointField.Rain, PointField.Total)) {
            for (fahrenheit in listOf(false, true)) {
                val mm = c.copy(fahrenheit = fahrenheit, rainMm = true)
                val inches = mm.copy(rainMm = false)
                assertEquals("mm", field.unit(mm))
                assertEquals(1, field.decimals(mm))
                assertEquals(25.4, field.show(25.4, mm), 1e-8)
                assertEquals("in", field.unit(inches))
                assertEquals(2, field.decimals(inches))
                assertEquals(1.0, field.show(25.4, inches), 1e-8)
            }
        }
    }

    @Test fun oneHourRainIsNotTheRunTotal() {
        val bytes = Recorded.files.getValue("rain-2026122618-12")
        val hour = pointSample(Recorded.seattle, 12, bytes)
        val total = pointSample(Recorded.seattle.copy(field = PointField.Total), 12, bytes)
        assertEquals(3600, hour.at - hour.from)
        assertEquals(12 * 3600, total.at - total.from)
        assertTrue(total.value > hour.value)
        val hours = (1..12).sumOf { pointSample(Recorded.seattle, it, Recorded.files.getValue("rain-2026122618-%02d".format(it))).value }
        assertEquals("the hours add up to the total", total.value, hours, .5)
    }

    @Test fun latestMovesAndAPinnedRunDoesNot() = runBlocking {
        val s = Recorded.Server(Recorded.NEW)
        val runs = s.runs(tmp.root)
        suspend fun latest() = runs.cycles(PointModel.Hrrr) { it.ready(24) }.first { it.ready(24) }
        assertEquals(Recorded.OLD, latest().run)
        val pinned = runs.load(Recorded.okc, latest().leads, 6)
        assertTrue(pinned.complete && pinned.samples.size == 49)
        s.now += 7200
        assertEquals(Recorded.NEW, latest().run)
        val line = runs.load(Recorded.okc.copy(run = Recorded.NEW), latest().leads.filter { it <= 32 }, 6, setOf(pinned.key))
        assertEquals("fixed", pinned, runs.saved(pinned.key))
        val change = RunChange.of(line, pinned) as RunChange.Yes
        // 00Z was still being published when it was recorded: 33 hours had come.
        assertEquals(33, change.hours.count { it.change != null })
        val top = change.biggest!!
        assertTrue(change.hours.all { kotlin.math.abs(it.change ?: 0.0) <= kotlin.math.abs(top.change!!) })
        assertEquals(top.now!! - top.then!!, top.change!!, 0.0)
        // Read again: nothing is.
        val before = s.asked.size
        assertEquals(line, runs.load(line.key, line.published, 6))
        assertEquals(before, s.asked.size)
    }

    @Test fun aGapStaysAGapAndIsAskedForAgain() = runBlocking {
        val s = Recorded.Server().apply { hidden = setOf("t2m-2026122700-05") }
        val runs = s.runs(tmp.root)
        val pinned = runs.load(Recorded.okc, (0..48).toList(), 6)
        val key = Recorded.okc.copy(run = Recorded.NEW)
        val line = runs.load(key, (0..18).toList(), 6)
        assertEquals(mapOf(5 to "not published"), line.missing)
        assertNull((RunChange.of(line, pinned) as RunChange.Yes).hours[5].change)
        assertNull(line.series("", 0) { it }.values[5])
        assertEquals("two lines, not one across the gap", 2, ChartMath.runs(line.series("", 0) { it }).size)
        s.hidden = emptySet()
        s.asked.clear()
        assertTrue(runs.load(key, (0..18).toList(), 6).missing.isEmpty())
        assertEquals(1, s.asked.size)
    }

    @Test fun whatCannotBeComparedSaysWhy() {
        fun line(k: RunKey, from: (Long) -> Long = { it }) = RunLine(k, listOf(1, 2, 3),
            (1..3).associateWith { val t = k.run + it * 3600; PointSample(t, from(t), it.toDouble()) })
        val a = line(Recorded.okc)
        fun why(b: RunLine, of: RunLine = a) = (RunChange.of(of, b) as RunChange.No).why
        assertEquals("This is the pinned run", why(a))
        assertEquals("Pinned at another place", why(line(Recorded.okc.copy(lat = 36.0))))
        assertEquals("Not the same quantity", why(line(Recorded.okc.copy(field = PointField.Dew))))
        val p = Recorded.okc.copy(field = PointField.Pressure)
        assertEquals("Not the same quantity", why(line(p.copy(model = PointModel.Gfs)), line(p)))
        assertTrue(RunChange.of(line(p.copy(model = PointModel.Rap)), line(p)) is RunChange.Yes)
        assertEquals("No hour in common yet", why(line(Recorded.okc.copy(run = Recorded.OLD + 86400))))
        val total = Recorded.okc.copy(field = PointField.Total)
        val later = total.copy(run = total.run + 3600)
        assertEquals("Totals start at different times", why(line(total) { total.run }, line(later) { later.run }))
        assertFalse("no 1 h totals", PointField.Rain in PointModel.Gfs.fields)
    }

    @Test fun aLostConnectionKeepsWhatCameAndGoesOnFromThere() = runBlocking {
        val s = Recorded.Server()
        val runs = s.runs(tmp.root)
        val e = runCatching {
            runs.load(Recorded.okc, (0..48).toList(), 6) { if (it.samples.size == 20) s.down = true }
        }.exceptionOrNull()
        assertEquals("No connection", (e as IOException).message)
        assertEquals("the hour asked for first", true, 6 in runs.saved(Recorded.okc)!!.samples)
        assertEquals(20, runs.saved(Recorded.okc)!!.samples.size)
        assertTrue("not offered as a whole chart", runs.savedRuns(Recorded.okc).isEmpty())
        s.down = false
        s.asked.clear()
        // Another process: only the file carries over.
        assertTrue(s.runs(tmp.root).load(Recorded.okc, (0..48).toList(), 6).complete)
        assertEquals(29, s.asked.size)
    }

    @Test fun cancellingKeepsWhatCame() = runBlocking {
        val s = Recorded.Server()
        val runs = s.runs(tmp.root)
        var job: Job? = null
        job = launch(start = CoroutineStart.LAZY) { runs.load(Recorded.okc, (0..48).toList(), 6) { if (it.samples.size == 10) job!!.cancel() } }
        job.join()
        assertTrue(job.isCancelled)
        assertTrue(runs.saved(Recorded.okc)!!.samples.size in 10..11)
    }

    @Test fun theStoreIsBoundedAndSparesWhatIsPinned() = runBlocking {
        val s = Recorded.Server()
        val runs = s.runs(tmp.root)
        val keep = runs.load(Recorded.okc, listOf(1), 1).key
        File(tmp.root, keep.file).setLastModified(1000)
        for (i in 0 until PointRuns.MAX_FILES + 6) File(tmp.root, "x$i.json").apply { writeText("not a run"); setLastModified(2000L + i) }
        runs.load(keep.copy(run = Recorded.NEW), listOf(1), 1, setOf(keep))
        assertEquals(PointRuns.MAX_FILES, tmp.root.listFiles()!!.size)
        assertNotNull(runs.saved(keep))
        assertNull(RunLine.parse("{\"v\":1}"))
    }

    @Test fun outsideTheModelNothingIsAsked() {
        val s = Recorded.Server()
        val e = runCatching { runBlocking { s.runs(tmp.root).load(Recorded.okc.copy(lat = 51.5, lon = -.1), listOf(1), 1) } }.exceptionOrNull()
        assertEquals("Outside the HRRR area", e!!.message)
        assertTrue(s.asked.isEmpty())
    }

    @Test fun aViewSurvivesBeingKept() {
        val v = ModelView(35.33, -97.6, "Home", PointModel.Rap, PointField.Wind, 12, 0, PointModel.Hrrr, Recorded.OLD, "Morning wind")
        assertEquals(v, ModelView.parse(v.json()))
        assertNull(ModelView.parse(v.json().put("lead", 49)))
        assertEquals("GFS has no 1 h rain", PointField.Temp, v.copy(field = PointField.Rain).with(PointModel.Gfs).field)
    }
}
