package io.hookecho.HookEcho.wear

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.time.Instant

/** The watch's Android-free logic: map math, bucket keys, sites, settings and readings. */
class WearLogicTest {
    private val tlx = View(35.333, -97.278, 8.0)

    @Test
    fun projectAndUnprojectRoundTrip() {
        val p = MapMath.project(35.333, -97.278, 8.5)
        val ll = MapMath.unproject(p[0], p[1], 8.5)
        assertEquals(35.333, ll[0], 1e-9)
        assertEquals(-97.278, ll[1], 1e-9)
    }

    @Test
    fun aDragMovesTheMapWithTheFinger() {
        // Dragging right by 100 px moves the content right: the centre moves west.
        val moved = MapMath.pan(tlx, 100.0, 0.0)
        assertTrue(moved.lon < tlx.lon)
        assertEquals(tlx.lat, moved.lat, 1e-9)
        // The old centre is now 100 px right of the middle.
        val s = MapMath.toScreen(moved, tlx.lat, tlx.lon, 450, 450)
        assertEquals(325.0, s[0], 1e-6)
        assertEquals(225.0, s[1], 1e-6)
        // And fromScreen inverts toScreen.
        val back = MapMath.fromScreen(moved, s[0], s[1], 450, 450)
        assertEquals(tlx.lon, back[1], 1e-9)
    }

    @Test
    fun zoomIsClampedToWhatTheProductCanShow() {
        assertEquals(MapMath.MAX_ZOOM, MapMath.zoomBy(tlx, 99.0).zoom, 0.0)
        assertEquals(MapMath.MIN_ZOOM, MapMath.zoomBy(tlx, -99.0).zoom, 0.0)
    }

    @Test
    fun tilesCoverTheRoundScreenAtFractionalZoom() {
        val v = tlx.copy(zoom = 8.5)
        val tiles = MapMath.tiles(v, 450, 450)
        assertTrue(tiles.all { it.z == 8 && it.size == 256.0 * Math.pow(2.0, 0.5) })
        // Every screen corner falls inside some tile.
        for ((x, y) in listOf(0.0 to 0.0, 449.0 to 0.0, 0.0 to 449.0, 449.0 to 449.0, 225.0 to 225.0)) {
            assertTrue(tiles.any { x >= it.left && x < it.left + it.size && y >= it.top && y < it.top + it.size })
        }
    }

    @Test
    fun bucketKeysParseAndSitesMapToTheBucketsCodes() {
        assertEquals(Instant.parse("2026-08-27T18:30:40Z"), Level3.timeOf("TLX_N0B_2026_08_27_18_30_40"))
        assertNull(Level3.timeOf("TLX_N0B_garbage"))
        assertEquals("TLX", Level3.bucketSite("KTLX"))
        assertEquals("HMO", Level3.bucketSite("PHMO"))
        assertEquals("JUA", Level3.bucketSite("TJUA"))
        val urls = Level3.listUrls("KTLX", true, Instant.parse("2026-12-09T17:10:00Z"))
        assertEquals(
            "${Level3.BUCKET}/?list-type=2&prefix=TLX_N0G_2026_12_09&start-after=TLX_N0G_2026_12_09_15",
            urls[0],
        )
        assertTrue(urls[1].endsWith("prefix=TLX_N0G_2026_12_08"))
        val xml = "<ListBucketResult><Contents><Key>TLX_N0B_2026_12_09_17_01_02</Key></Contents>" +
            "<Contents><Key>TLX_N0B_2026_12_09_17_05_44</Key></Contents></ListBucketResult>"
        assertEquals(listOf("TLX_N0B_2026_12_09_17_01_02", "TLX_N0B_2026_12_09_17_05_44"), Level3.parseKeys(xml))
    }

    @Test
    fun theRegistryGivesNexradSitesOnlyAndNearestIsNearest() {
        val json = File("../../site/src/data/nexrad-sites.json").readText()
        val sites = Sites.parse(json)
        assertTrue(sites.size > 140)
        assertTrue(sites.none { it.id.startsWith("T") && it.id != "TJUA" })
        val near = Sites.nearest(sites, 35.2, -97.4, 3)
        assertEquals("KTLX", near.first().id)
    }

    @Test
    fun readingsSayWhatTheGateHolds() {
        assertEquals("42.5 dBZ", formatReading(42.5f, false, SpeedUnit.Knots))
        assertEquals("-39 kt inbound", formatReading(-20f, true, SpeedUnit.Knots))
        assertEquals("20 m/s outbound", formatReading(20f, true, SpeedUnit.MetresPerSecond))
        assertEquals("Range folded", formatReading(Float.POSITIVE_INFINITY, true, SpeedUnit.Knots))
        assertEquals("Below threshold", formatReading(Float.NEGATIVE_INFINITY, false, SpeedUnit.Knots))
        assertEquals("No data", formatReading(Float.NaN, false, SpeedUnit.Knots))
    }

    @Test
    fun settingsChipsCycleAndTheSnapshotRoundTrips() {
        assertEquals(10, cycle(WatchSettings.FRAME_CHOICES, 6))
        assertEquals(4, cycle(WatchSettings.FRAME_CHOICES, 10))
        assertEquals(Basemap.Relief, cycle(Basemap.entries, Basemap.Topo))
        val m = Snapshot.Meta("KTLX", false, Instant.parse("2026-12-09T17:05:44Z"), 38.5f, 35.2, -97.4)
        assertEquals(m, Snapshot.Meta.parse(m.toJson()))
        val none = m.copy(strongest = null)
        assertEquals(none, Snapshot.Meta.parse(none.toJson()))
        assertEquals("—", strongestText(none, SpeedUnit.Knots))
        assertEquals("KTLX · REF · 4 min ago", tileCaption(m, Instant.parse("2026-12-09T17:10:00Z")))
    }
}
