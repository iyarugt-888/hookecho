package io.hookecho.HookEcho.wear

import java.time.Instant
import org.junit.Assert.*
import org.junit.Test

class RadarValidityTest {
    private val now = Instant.parse("2026-01-01T00:00:00Z")

    @Test fun ageBoundariesAndFutureClock() {
        for ((seconds, expected) in listOf(
            -1L to RadarAge.Expired, 0L to RadarAge.Current, 299L to RadarAge.Current,
            300L to RadarAge.Delayed, 599L to RadarAge.Delayed, 600L to RadarAge.Stale,
            1799L to RadarAge.Stale, 1800L to RadarAge.Expired,
        )) {
            val scan = now.minusSeconds(seconds)
            assertEquals(expected, radarAge(scan, now))
            assertEquals(expected != RadarAge.Expired, validRadarScan(scan, now))
        }
    }

    @Test fun locationValidityIsIndependentOfRadarAge() {
        val t = now.toEpochMilli()
        val fix = WatchFix(35.3, -97.2, t, 25f, "gps")
        assertTrue(fix.valid(t))
        assertFalse(fix.valid(t - 1))
        assertFalse(fix.uncertain(t + 299999))
        assertTrue(fix.uncertain(t + 300000))
        assertFalse(fix.valid(t + 900000))
        assertFalse(fix.copy(measured = 0).valid(t))
        assertFalse(fix.copy(accuracy = Float.NaN).valid(t))
        assertFalse(fix.copy(accuracy = 2001f).valid(t))
        assertFalse(fix.copy(lat = 91.0).valid(t))
        assertFalse(fix.copy(provider = "").valid(t))
    }

    @Test fun arrivalUsesObservationTimeAndExpiresWithoutRefresh() {
        val sample = Snapshot.Meta("KTLX", Product.Reflectivity, now, 42f, 35.0, -97.0,
            storm = "old text", generation = "frame", origin = "Manual", requested = now.toEpochMilli(),
            stormUntil = now.epochSecond + 600, arrival = now.epochSecond + 300, stormId = "T3")
        assertEquals(sample, Snapshot.Meta.parse(sample.toJson()))
        assertEquals("Storm T3 · ~5 min", sample.stormAt(now))
        assertEquals("Storm T3 · ~1 min", sample.stormAt(now.plusSeconds(246)))
        assertNull(sample.stormAt(now.plusSeconds(300)))
        assertNull(sample.copy(arrival = now.epochSecond + 1800).stormAt(now.plusSeconds(600)))
        assertNull(sample.copy(stormUntil = 0).stormAt(now))
    }
}
