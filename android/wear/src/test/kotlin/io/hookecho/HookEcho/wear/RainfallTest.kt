package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.PointLink
import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.*
import org.junit.Test

class RainfallTest {
    @Test
    fun paddedRangeRespectsPhysicalBounds() {
        val dry = listOf(ChartSeries("1 h", 0, longArrayOf(1), listOf(0.0)))
        assertEquals(0.0, ChartMath.range(dry, "mm")!!.first, 0.0)
        assertTrue(ChartMath.range(dry, "°C")!!.first < 0)
        val wet = listOf(ChartSeries("PoP", 0, longArrayOf(1), listOf(100.0)))
        assertEquals(100.0, ChartMath.range(wet, "%")!!.second, 0.0)
    }

    private val at = Instant.parse("2026-08-01T16:00:00Z").epochSecond
    private val rate = WeatherKey(View(35.0, -97.0, 8.0), "KTLX", "mrms", "preciprate", run = at)
    private val total = rate.copy(field = "qpe24h")

    private fun valid(k: WeatherKey) = PointLink.valid(k.request(), k.service)

    private fun body(k: WeatherKey) =
        k.request()
            .put("now", at)
            .put("valid", at + k.lead * 60L)
            .put("v", 1)
            .put("done", true)
            .put("run", 0)
            .put("requestedRun", k.run)
            .put("scale", "log")
            .put("min", 0.25)
            .put("max", 250)
            .put("unit", "mm")
            .put("projection", "EPSG:3857")

    @Test
    fun timelineAnchors() {
        assertEquals(6, rainFields.size)
        assertTrue(valid(rate.move(-90)))
        assertFalse(valid(rate.copy(lead = -1)))
        assertEquals(-180, rate.move(-91).lead)
        for (product in PointLink.accumulation) {
            val k = total.copy(field = product)
            assertTrue(valid(k))
            assertTrue(valid(k.move(-24)))
            assertEquals(-1440, k.move(-25).lead)
            assertEquals(25, k.timeline().size)
            assertEquals(listOf(-120, -60, 0), k.loopKeys(3).map { it.lead })
            assertFalse(valid(k.copy(lead = -2)))
            assertFalse(valid(k.copy(lead = -60, run = 0)))
            assertTrue(k.matches(body(k), at))
        }
        assertEquals(0L, total.move(-5).switchField("preciprate", null).run)
        assertEquals(0, rate.move(-1).switchField("qpe3h", null).lead)
        assertEquals(-120, total.move(-2).switchField("qpe3h", null).lead)
        assertTrue(total.move(-2).matches(body(total.move(-2)), at))
        assertFalse(total.matches(body(total).put("unit", "mm/hr"), at))
        assertFalse(total.matches(body(total).put("scale", "linear"), at))
        assertFalse(total.matches(body(total).put("valid", at - 3600), at))
        assertEquals("Old ", total.freshness(body(total), at + 14401, false))
        assertEquals("Saved ", total.freshness(body(total), at + 7200, true))
        assertEquals("Old ", rate.freshness(body(rate), at + 901, true))
    }

    @Test
    fun logarithmicSamples() {
        fun sample(code: Int) =
            total.sampleLabel(
                ByteArray(total.size * total.size) { code.toByte() },
                total.view,
                body(total),
            )
        assertEquals("No sample", sample(0))
        assertEquals("<0.25 mm", sample(1))
        assertEquals("≈0.25 mm", sample(2))
        assertEquals("≈2.48 mm", sample(86))
        assertEquals("≥250 mm", sample(255))
    }

    @Test
    fun wpcChecksAndLocalTime() {
        val k = rate.copy(service = "wpc", source = "wpc", field = "ero", run = 0)
        assertTrue(valid(k.copy(day = 5)))
        assertFalse(valid(k.copy(day = 6)))
        assertFalse(valid(k.copy(field = "cat")))
        assertFalse(valid(k.copy(source = "spc")))
        val sample = "Risk: Marginal (At Least 5%)\nValid: 16Z 08/01/26 - 12Z 08/02/26"
        val zone = ZoneId.of("America/Chicago")
        val now = Instant.ofEpochSecond(at)
        assertEquals(
            "Marginal (At Least 5%)\nValid\nAug 1 11:00 am – Aug 2 7:00 am",
            localOutlook(sample, zone, now),
        )
        assertTrue(localOutlook(sample, zone, now.minusSeconds(1)).contains("Upcoming"))
        assertTrue(localOutlook(sample, zone, now.plusSeconds(72000)).contains("Expired"))
        assertTrue(
            localOutlook(sample.replace("08/01", "02/30"), zone, now).endsWith("unavailable")
        )
    }

    @Test
    fun windUnits() {
        assertEquals(10.0, SpeedUnit.MetresPerSecond.fromKmh(36.0)!!, 0.001)
        assertEquals(10.0, SpeedUnit.Knots.fromKmh(18.52)!!, 0.001)
        assertEquals(10.0, SpeedUnit.MilesPerHour.fromKmh(16.09344)!!, 0.001)
        assertNull(SpeedUnit.Knots.fromKmh(null))
    }
}
