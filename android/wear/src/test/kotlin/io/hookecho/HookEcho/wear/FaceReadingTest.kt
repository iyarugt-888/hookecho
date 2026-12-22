package io.hookecho.HookEcho.wear

import java.io.File
import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.*
import org.junit.Test

class NextRainTest {
    private val zone = ZoneId.of("America/Chicago") // testHour is noon here
    private fun data(vararg pops: Int?, issued: Long = testHour) = exampleToday().copy(
        hourlyIssued = issued,
        hours = pops.mapIndexed { i, pop -> OutlookHour(testHour + i * 3600, 50.0, pop, "", null, null, true) },
    )
    private fun first(d: TodayData?, now: Long = testHour, threshold: Int = 30) = nextRain(d, now, threshold, zone).first().reading

    @Test fun namesTheFirstHourAtTheThreshold() {
        val r = first(data(10, 20, 30, 65, 0, 0))
        assertEquals(ReadingState.Reading, r.state)
        assertEquals("2 pm", r.short)
        assertEquals("2 pm · 30%", r.long)
        assertEquals("Next rain · 35.47, -97.52", r.longTitle)
        assertEquals("Precipitation chance first reaches 30% at Mon 2 pm at 35.47, -97.52: 30%. " +
            "NWS OUN issued Mon 12:00 pm.", r.description)
        assertEquals("3 pm", first(data(10, 20, 30, 65, 0, 0), threshold = 40).short)
    }

    @Test fun rainThisHourNamesAnEndOnlyWhenKnown() {
        assertEquals("Now until 2 pm · 60%", first(data(60, 40, 0, 0)).long)
        assertEquals("Now · 60%", first(data(60, 40, null, 0)).long)
        assertEquals("Now", first(data(60)).short)
    }

    @Test fun clearNeedsUnbrokenHours() {
        val r = first(data(0, 5, 10, 29, 0, 0, 0, null, 0))
        assertEquals(ReadingState.Clear, r.state)
        assertEquals("<30%", r.short)
        assertEquals("Under 30% until Mon 7 pm", r.long)
        assertEquals(ReadingState.Missing, first(data(0, 0, 0, 0, 0)).state)
        assertEquals(ReadingState.Missing, first(data(0, null, 0, 0, 0, 0, 0, 0)).state)
    }

    @Test fun missingHoursBeforeRainAreNotDry() {
        val r = first(data(0, null, 0, 70))
        assertEquals("≤3 pm", r.short)
        assertEquals("By 3 pm · 70% · gaps", r.long)
        assertTrue(r.description.contains("Earlier hours are missing"))
    }

    @Test fun missingAndStaleDiffer() {
        assertEquals(ReadingState.Missing, first(null).state)
        assertEquals(ReadingState.Missing, first(data(null, null)).state)
        val old = nextRain(data(0, 0, 0, 0, 80), testHour + 10800, 30, zone).single()
        assertEquals(ReadingState.Stale, old.reading.state)
        assertEquals("Stale · issued Mon 12:00 pm", old.reading.long)
        assertNull(old.until)
    }

    @Test fun stepsThroughTheHoursThenGoesStale() {
        val now = testHour + 1800
        val s = nextRain(data(0, 40, 0, 50, 0, issued = testHour + 600), now, 30, zone)
        assertEquals(listOf("1 pm", "Now", "3 pm", "Now", "Stale"), s.map { it.reading.short })
        assertEquals(listOf(3600L, 7200, 10800, 11400, null), s.map { x -> x.until?.let { it.epochSecond - testHour } })
    }

    @Test fun searchesOneDaySoClockTimesAreUnambiguous() {
        val pops = arrayOfNulls<Int>(25).also { it.fill(0) }
        pops[23] = 90
        assertEquals("11 am", first(data(*pops)).short)
        pops[23] = 0
        pops[24] = 90
        assertEquals(ReadingState.Clear, first(data(*pops)).state)
    }

    @Test fun shortTextFits() {
        assertEquals("12 am", hourText(testHour + 12 * 3600, zone))
        assertEquals("11:30pm", hourText(testHour, ZoneId.of("Asia/Kolkata")))
        // Every hour of the day, in whole and half-hour zones, with and without a gap.
        for (z in listOf(zone, ZoneId.of("Asia/Kolkata"))) for (hour in 1..23) for (gap in listOf(0, null)) {
            val pops = Array<Int?>(24) { if (it == 0) gap else 0 }.also { it[hour] = 100 }
            val r = nextRain(data(*pops), testHour, 30, z).first().reading
            assertTrue(r.short, r.short.length <= 7)
        }
    }
}

class NearestStormTest {
    private val zone = ZoneId.of("America/Chicago")
    private val home = doubleArrayOf(35.47, -97.52)
    private val now = Instant.ofEpochSecond(testHour)
    private fun table(vararg cells: StormSpot, site: String = "KTLX", age: Long = 300, lat: Double = 35.33, lon: Double = -97.28) =
        StormTable(site, lat, lon, now.minusSeconds(age), cells.toList())
    private fun first(vararg t: StormTable) = nearestStorm(home, t.toList(), now, zone).first().reading

    private val near = StormSpot("G9", 35.55, -97.62)
    private val far = StormSpot("A2", 34.4, -96.6)

    @Test fun nearestCellWithDirectionSourceAndScanTime() {
        val r = first(table(far, near))
        assertEquals(ReadingState.Reading, r.state)
        assertEquals("13km NW", r.short)
        assertEquals("13 km NW · 11:55 am", r.long)
        assertEquals("Nearest storm · KTLX", r.longTitle)
        assertEquals("Nearest tracked storm G9: 13 km NW of 35.47, -97.52. KTLX radar scan 11:55 am.", r.description)
        assertEquals("146kmSE", first(table(far)).short)
        assertEquals("<1 km", first(table(StormSpot("X", home[0], home[1]))).short)
    }

    @Test fun clearMissingAndStaleDiffer() {
        val clear = first(table())
        assertEquals(ReadingState.Clear, clear.state)
        assertEquals("No tracked cells · 11:55 am", clear.long)
        assertEquals("No storm scan saved", first().long)
        assertEquals("Location not set", nearestStorm(null, listOf(table(near)), now, zone).single().reading.long)
        val stale = first(table(near, age = 900))
        assertEquals(ReadingState.Stale, stale.state)
        assertEquals("Stale · Mon 11:45 am", stale.long)
        // Never the old distance, and never clear because an old scan was empty.
        assertFalse(stale.description.contains("km"))
        assertEquals(ReadingState.Stale, first(table(age = 901)).state)
    }

    @Test fun distantRadarCannotAnswer() {
        val r = first(table(site = "KAMX", lat = 25.61, lon = -80.41))
        assertEquals(ReadingState.Missing, r.state)
        assertEquals("KAMX is out of range", r.long)
    }

    @Test fun futureScanIsIgnored() {
        assertEquals(ReadingState.Missing, first(table(near, age = -61)).state)
        assertEquals(ReadingState.Reading, first(table(near, age = -30)).state)
    }

    @Test fun newestTableWinsPerRadarAndSourcesStepAsTheyExpire() {
        // The same radar's older scan is replaced, not merged.
        assertEquals("146kmSE", first(table(near, age = 600), table(far, age = 60)).short)
        val s = nearestStorm(home, listOf(table(near, age = 600), table(far, site = "KVNX", age = 60, lat = 36.74, lon = -98.13)), now, zone)
        assertEquals(listOf("13km NW", "146kmSE", "Stale"), s.map { it.reading.short })
        assertEquals(listOf(300L, 840L, null), s.map { x -> x.until?.let { it.epochSecond - testHour } })
        // One clear radar doesn't hide another's storm.
        assertEquals("13km NW", first(table(age = 0), table(near, site = "KVNX", lat = 36.74, lon = -98.13)).short)
    }

    @Test fun cacheKeepsTheScanAndRejectsDamage() {
        val site = Site("KTLX", "Oklahoma City", "OK", 35.33, -97.28)
        val sc = StormCells.parse(javaClass.getResource("/nst_tlx_storms.txt")!!.readText())
        val t = StormTable.of(site, sc)!!
        assertEquals(t, StormTable.parse(t.json()))
        assertEquals(1585612974L, t.scan.epochSecond)
        assertEquals(sc.cells.size, t.cells.size)
        assertNull(StormTable.of(site, sc.copy(time = null)))
        assertNull(StormTable.parse(t.json().replaceFirst("36.1163", "136.1163")))
        assertNull(StormTable.parse("{"))
    }

    @Test fun phoneListsThatCannotNameTheNearestAreNotUsed() {
        val sites = listOf(Site("KTLX", "Oklahoma City", "OK", 35.33, -97.28))
        val p = PhoneData.parseCells(File("src/test/resources/phone_cells.json").readText(), now)!!
        assertEquals(listOf(StormSpot("B2", 35.1, -97.2)), StormTable.of(p, sites)!!.cells)
        assertEquals(p.time, StormTable.of(p, sites)!!.scan)
        assertNull(StormTable.of(p.copy(cells = emptyList()), sites))
        assertNull(StormTable.of(p.copy(cells = List(PHONE_CELLS) { p.cells[0] }), sites))
        assertNull(StormTable.of(p.copy(site = "TOKC"), sites))
        // The cap is the phone's; the two must move together.
        assertTrue(File("../../crates/hookecho/src/app/local_api/watch_link.rs").readText()
            .contains("const MAX_CELLS: usize = $PHONE_CELLS;"))
    }
}
