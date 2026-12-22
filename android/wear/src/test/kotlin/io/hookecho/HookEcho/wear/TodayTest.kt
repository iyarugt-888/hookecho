package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.DailyPoint
import java.time.*
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

internal val testPoint = DailyPoint.of(35.47, -97.52)
internal val testHour = Instant.parse("2026-12-14T18:00:00Z").epochSecond

internal fun testSnapshot(): JSONObject {
    val hours = JSONArray()
    listOf(10, 20, 40, 65, 80, 70, 40, 30, 15, 5, 0, 0).forEachIndexed { i, pop ->
        hours.put(
            JSONObject()
                .put("at", testHour + 3600 * i)
                .put("pop", pop)
                .put("f", 48 + i)
                .put("text", "Cloudy")
                .put("mph", 10)
        )
    }
    return testPoint
        .request()
        .put("v", 1)
        .put("now", testHour)
        .put("forecast", JSONObject().put("source", "NWS OUN").put("hourly", hours))
        .put(
            "station",
            JSONObject()
                .put("id", "KOKC")
                .put(
                    "rows",
                    JSONArray()
                        .put(JSONObject().put("at", testHour - 600).put("c", 9).put("pa", 99300))
                        .put(JSONObject().put("at", testHour - 11400).put("pa", 99200)),
                ),
        )
}

internal fun exampleToday() = TodayData.parse(testPoint, testSnapshot(), testHour)!!

class TodayTest {
    @Test fun oversizedSnapshotDoesNotReplaceCache() {
        val oversized = testSnapshot().put("junk", "x".repeat(io.hookecho.HookEcho.PointLink.LIMIT))
        assertNull(TodayStore.merge(testPoint, oversized, testSnapshot(), testHour))
    }

    @Test
    fun partialRepliesRespectSectionClocks() {
        val previous = testSnapshot()
        val newer = testSnapshot().put("now", testHour + 600).apply { remove("forecast") }
        val merged = JSONObject(TodayStore.merge(testPoint, newer, previous, testHour + 600)!!)
        val d = TodayData.parse(testPoint, merged, testHour + 600)!!
        assertEquals(testHour, d.hourlyIssued)
        assertEquals(testHour + 600, d.fetched)
        assertEquals(12, d.hours.size)
        assertNull(TodayStore.merge(testPoint, previous, merged, testHour + 600))
        assertEquals(1, d.copy(hours = d.hours.drop(10)).window(testHour, 11).size)
    }

    @Test
    fun contextVersionAndClock() {
        assertNull(TodayData.parse(DailyPoint.of(35.0, -97.52), testSnapshot(), testHour))
        assertNull(TodayData.parse(testPoint, testSnapshot().put("v", 2), testHour))
        assertNull(TodayData.parse(testPoint, testSnapshot(), testHour - 61))
        assertNull(
            TodayData.parse(
                testPoint,
                testSnapshot().apply {
                    remove("station")
                    remove("forecast")
                },
                testHour,
            )
        )
    }

    @Test
    fun missingIsNotDry() {
        val o = testSnapshot()
        o.getJSONObject("forecast").getJSONArray("hourly").getJSONObject(0).put("pop", 101)
        val d = TodayData.parse(testPoint, o, testHour)!!
        assertNull(d.hours.first().pop)
        assertTrue(d.hours.rainSummary(30).endsWith("40%"))
        assertEquals("Chances unavailable", d.hours.take(1).rainSummary(10))
    }

    @Test
    fun pressureAndAge() {
        val d = exampleToday()
        assertEquals(1.0, d.pressureTrend()!!, 0.001)
        assertNull(d.current(testHour + 5000))
        assertEquals("48°F", d.sample(testHour, TodayField.TEMP, WatchSettings(fahrenheit = true))!!.text)
        assertEquals("9°C", d.sample(testHour, TodayField.TEMP, WatchSettings(fahrenheit = false))!!.text)
        assertEquals("10%", d.sample(testHour, TodayField.CHANCE, WatchSettings())!!.text)
        assertNull(d.sample(testHour + 10801, TodayField.CHANCE, WatchSettings()))
        assertEquals("0°C", WatchSettings(fahrenheit = false).degrees(32.0))
    }

    @Test
    fun localDay() {
        val h = exampleToday().hours.last()
        assertNotEquals(h.date(ZoneOffset.UTC), h.date(ZoneId.of("America/Chicago")))
    }

    @Test
    fun totalsRequireSamePointRunAndEnd() {
        val line =
            ForecastLine(
                "precip",
                "Rain",
                "mm",
                1,
                "hrrr",
                "HRRR",
                0,
                Instant.ofEpochSecond(testHour),
                "done",
                null,
                2,
                longArrayOf(testHour, testHour + 3600),
                listOf(0.0, 2.5),
            )
        val f =
            PhoneForecast(
                "w",
                testPoint.lat,
                testPoint.lon,
                24,
                true,
                Instant.ofEpochSecond(testHour),
                listOf(line),
            )
        val available = rainLine(testPoint, listOf(f), testHour)!!
        val chart = available.rainChart(testHour, 12, false)!!
        assertEquals(2.5 / 25.4, chart.values.single()!!, 0.0001)
        assertEquals(testHour + 3600, chart.times.single())
        assertNull(available.rainChart(testHour + 3600, 12, true))
        assertEquals(2.5, available.amount(exampleToday().hours.first())!!, 0.001)
        assertNull(available.amount(exampleToday().hours[1]))
        assertNull(rainLine(testPoint, listOf(f.copy(lat = 35.5)), testHour))
        assertNull(rainLine(testPoint, listOf(f), testHour + 21600))
    }
}

class PrecipWindowsTest {
    @Test fun contiguousBinsAndThresholdEquality() {
        val groups = exampleToday().hours.precipWindows(40)
        assertEquals(listOf(false, true, false), groups.map { it.elevated })
        assertEquals(listOf(2, 5, 5), groups.map { it.hours.size })
        assertEquals(80, groups[1].peak.pop)
        assertEquals(testHour + 7 * 3600, groups[1].end)
    }

    @Test fun noBridgingUnknownOrMissingHours() {
        val hours = exampleToday().hours
        assertEquals(2, listOf(hours[2], hours[4]).precipWindows(40).size)
        assertEquals(2, listOf(hours[2], hours[3].copy(pop = null), hours[4]).precipWindows(40).size)
        assertTrue(listOf(hours[1].copy(pop = null)).precipWindows(40).isEmpty())
    }

    @Test fun complicationRequiresAllSixHoursAndExpiresAtRollover() {
        val d = exampleToday()
        val peak = d.sample(testHour + 900, TodayField.PEAK, WatchSettings())!!
        assertEquals("80%", peak.text)
        assertEquals(testHour + 3600, peak.expires.epochSecond)
        assertNull(d.peakSix(testHour + 10800))
        assertNull(d.copy(hours = d.hours.drop(1)).peakSix(testHour))
        assertNull(d.copy(hours = d.hours.take(5)).peakSix(testHour))
        assertNull(d.copy(hours = d.hours.map { if (it.pop == 40) it.copy(pop = null) else it }).peakSix(testHour))
    }
}

class OutingTest {
    @Test fun ranksNonOverlappingWindowsAndSkipsStartedHours() {
        val d = exampleToday()
        val slots = d.outings(testHour, 2, 24)
        assertEquals(listOf(10, 8, 0), slots.map { ((it.start - testHour) / 3600).toInt() })
        assertTrue(d.outings(testHour + 1, 2, 24).all { it.start > testHour })
        assertTrue(d.outings(testHour + 10800, 2, 24).isEmpty())
        assertTrue(d.outings(testHour - 1, 2, 24).isEmpty())
    }

    @Test fun requireAllMatchingHourlyAmounts() {
        val slot = io.hookecho.HookEcho.Outing(testHour, listOf(0, 5))
        val line = ForecastLine(HOURLY_PRECIP, "Rain", "mm", 1, "hrrr", "HRRR", 0,
            Instant.ofEpochSecond(testHour), "done", null, 3,
            longArrayOf(testHour, testHour + 3600, testHour + 7200), listOf(20.0, 0.4, 1.1))
        assertEquals(1.5, line.outingTotal(slot)!!, 0.001)
        assertNull(line.copy(values = listOf(20.0, null, 1.1)).outingTotal(slot))
        assertNull(line.copy(unit = "in").outingTotal(slot))
        assertNull(line.copy(times = longArrayOf(testHour, testHour + 3600, testHour + 3600)).outingTotal(slot))
    }
}
