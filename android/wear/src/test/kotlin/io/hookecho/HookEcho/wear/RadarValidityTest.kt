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

    @Test fun cachedScanRequiresTheResolvedSiteProductAndTilt() {
        val settings = WatchSettings(product = Product.Reflectivity, tilt = 2)
        val sample = Snapshot.Meta("KTLX", Product.Reflectivity, now, 42f, 35.0, -97.0,
            level3Code = "N2B")
        val cached = requireNotNull(Snapshot.Meta.parse(sample.toJson()))
        val selected = Snapshot.selection(settings)
        assertTrue(cached.matches("KTLX", selected))
        assertFalse(cached.matches("KINX", selected))
        assertFalse(cached.matches("KTLX", Snapshot.selection(settings.copy(tilt = 0))))
        assertFalse(cached.matches("KTLX", Snapshot.selection(settings.copy(product = Product.Velocity))))
        assertFalse(cached.copy(product = Product.Velocity).matches("KTLX", selected))
        val old = org.json.JSONObject(sample.toJson()).apply { remove("level3Code") }
        assertFalse(requireNotNull(Snapshot.Meta.parse(old.toString())).matches("KTLX", selected))
    }

    @Test fun tileUsesTheActualBucketCodeForFallbackAndClampedTilts() {
        fun code(product: Product) = Snapshot.selection(WatchSettings(product = product, tilt = 3)).code
        assertEquals("N0B", code(Product.Correlation))
        assertEquals("N0B", code(Product.Hydrometeor))
        assertEquals("N1G", code(Product.Velocity))
        assertEquals("N3B", code(Product.Reflectivity))
        assertEquals("EET", code(Product.EchoTops))
    }

    @Test fun refreshOnlyWhenTheSourceChanges() {
        val s = WatchSettings(site = "KTLX")
        assertTrue(Snapshot.sourceChanged(s, s.copy(site = PHONE_SITE)))
        assertTrue(Snapshot.sourceChanged(s, s.copy(tilt = 1)))
        assertTrue(Snapshot.sourceChanged(s, s.copy(product = Product.Velocity)))
        assertFalse(Snapshot.sourceChanged(s, s.copy(product = Product.Correlation)))
        assertFalse(Snapshot.sourceChanged(s, s.copy(zoom = 8.5, speedUnit = SpeedUnit.MilesPerHour)))
        val pin = s.copy(locationMode = LocationMode.Manual, homeLat = 35.0, homeLon = -97.0)
        assertTrue(Snapshot.sourceChanged(s, pin))
        assertFalse(Snapshot.sourceChanged(pin, pin.copy()))
        assertTrue(Snapshot.sourceChanged(pin, pin.copy(homeLat = 36.0)))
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
