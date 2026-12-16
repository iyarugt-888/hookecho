package io.hookecho.HookEcho.wear

import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.*
import org.junit.Test

class WatchTimeTest {
    private val central = ZoneId.of("America/Chicago")

    private fun time(s: String) = WatchTime.time(Instant.parse(s), central)

    @Test
    fun localClockResolvesSeasonAndMidnight() {
        assertEquals("4:30 pm", time("2026-01-04T22:30:00Z"))
        assertEquals("4:30 pm", time("2026-07-04T21:30:00Z"))
        assertEquals("12:00 am", time("2026-07-04T05:00:00Z"))
        assertEquals("12:00 pm", time("2026-07-04T17:00:00Z"))
        assertEquals(
            "Jul 3 11:59 pm",
            WatchTime.date(Instant.parse("2026-07-04T04:59:00Z"), central),
        )
        assertEquals(
            "5:45 am",
            WatchTime.time(Instant.parse("2026-07-04T00:00:00Z"), ZoneId.of("Asia/Kathmandu")),
        )
    }

    @Test
    fun alertsAndSpc() {
        val now = Instant.parse("2026-07-04T21:00:00Z")
        assertEquals("Until 4:30 pm", WatchTime.expiry(now.plusSeconds(1800), now, central))
        assertEquals("Until Jul 5 4:00 pm", WatchTime.expiry(now.plusSeconds(86400), now, central))
        assertEquals("Expired", WatchTime.expiry(now, now, central))
        assertEquals("Jul 4 4:30 pm", WatchTime.outlook("202607042130", central))
        assertEquals("Jul 4 4:30 pm", WatchTime.outlook("2026-07-04T21:30:00Z", central))
        assertEquals("Unavailable", WatchTime.outlook("202602302130", central))
    }

    @Test
    fun archivePeriodAndDaylightSaving() {
        val now = Instant.parse("2026-09-04T21:00:00Z")
        val before = Instant.parse("2026-03-08T07:30:00Z")
        assertEquals(
            "3:30 am",
            ArchiveTime.timeText(ArchiveTime.step(before, TimeField.Hour, 1, now, central), central),
        )
        val pm = ArchiveTime.step(before, TimeField.Period, 1, now, central)
        assertEquals("1:30 pm", ArchiveTime.timeText(pm, central))
        assertEquals(before, ArchiveTime.step(pm, TimeField.Period, -1, now, central))
    }

    @Test
    fun jumpUsesActualTimesAndSkipsGaps() {
        val series =
            ChartSeries(
                "Stage",
                0,
                longArrayOf(30, 20, 10, 40, 50),
                listOf(9.0, 9.0, 2.0, null, Double.NaN),
            )
        val jumps = chartJumps(listOf(series), 23)
        assertEquals(listOf(20L, 20L, 10L, 10L, 30L), jumps.map { it.time })
        assertTrue(
            chartJumps(listOf(ChartSeries("Empty", 0, longArrayOf(1), listOf(null))), null)
                .isEmpty()
        )
    }

    @Test
    fun radarOverlayRequiresRecentMatchingReflectivity() {
        val view = View(35.0, -97.0, 9.0)
        val key = WeatherKey(view, "KTLX", "hrrr", "temp")
        val at = Instant.ofEpochSecond(12345)
        val site = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        val loop = Loop(site, Product.Reflectivity, view, 456, 456, emptyList(), listOf(at))
        assertNull(radarComparison(key, loop, 12346))
        assertTrue(MapAction.Layers in mapMenuOptions(false))
        assertTrue(MapAction.Layers in mapMenuOptions(true))
        for (id in modelNames.keys + "mrms") for (field in mapProducts(id)) {
            val k = MapShortcut(id, field).open(view, "KTLX")
            assertEquals(view, k.view)
            assertTrue(io.hookecho.HookEcho.PointLink.valid(k.request(), k.service))
        }
    }

    @Test
    fun validTimePickerStaysOnRun() {
        val key = WeatherKey(View(35.0, -97.0, 9.0), "KTLX", "hrrr15", "refc")
        assertTrue(key.timeline().isEmpty())
        val run = Instant.parse("2026-12-09T17:00:00Z").epochSecond
        val timeline = key.copy(run = run).timeline()
        assertEquals(72, timeline.size)
        assertEquals(15, timeline.first().lead)
        assertEquals(1080, timeline.last().lead)
        assertTrue(timeline.all { it.run == run && it.view == key.view && it.lead % 15 == 0 })
        assertTrue(key.copy(source = "mrms", run = run).timeline().isEmpty())
        assertEquals(19, key.copy(source = "hrrr", run = run).timeline().size)
    }
}
