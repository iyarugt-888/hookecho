package io.hookecho.HookEcho.wear

import androidx.compose.ui.unit.IntSize
import org.junit.Assert.*
import org.junit.Test

class MapMotionTest {
    @Test
    fun cachedBackdropUsesNearestMatchingStyleWithoutNegativeZoom() {
        val id = BaseKey(Basemap.Topo, 12, 1001, 501)
        val available = setOf(id.parent(2), id.parent(1), id.copy(style = Basemap.Relief))
        assertEquals(id.parent(1), cachedBase(id, available::contains))
        assertEquals(id, cachedBase(id) { true })
        assertNull(cachedBase(id) { it == id.parent(4) })
        val visited = mutableListOf<Int>()
        cachedBase(id.copy(z = 1)) { visited.add(it.z); false }
        assertEquals(listOf(1, 0), visited)
    }

    @Test fun tileDigestMatchesExistingCacheKeys() {
        assertEquals("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            digest("abc".toByteArray()))
    }

    private val view = View(47.61, -122.33, 12.0)

    @Test
    fun freshReportsOnlyAndFloodPriority() {
        val g = austinGauge().gauge.copy(point = view, category = "minor")
        val at = java.time.Instant.ofEpochSecond(g.time!!)
        val s = testStation().copy(point = view, time = at)
        fun reports(seconds: Long) = mapReports(listOf(g), listOf(s), at.plusSeconds(seconds))
        assertTrue(reports(-1).isEmpty())
        assertEquals(2, reports(5400).size)
        assertEquals(1, reports(5401).size)
        assertTrue(reports(7201).isEmpty())
        assertTrue(
            mapReports(listOf(g.copy(category = "obs_not_current")), emptyList(), at).isEmpty()
        )
        val pin = projectReports(reports(0), view, IntSize(456, 456), 2f).single()
        assertTrue(pin.report.detail.contains("ACRT2"))
        assertTrue(pin.report.detail.contains("12.29 ft"))
    }

    @Test
    fun zoomAndVisibleCoverage() {
        assertEquals(12.5, view.adjust(ZOOM, mapPinchStep(ZOOM)).zoom, 0.0)
        assertEquals(17.0, watchZoom(view, 8.0).zoom, 0.0)
        assertEquals(MapMath.MIN_ZOOM, watchZoom(view, -10.0).zoom, 0.0)
        for (n in listOf(384, 456)) for (step in 0..48) {
            val at = view.copy(zoom = 5.0 + step / 4.0)
            val tiles = visibleTiles(at, IntSize(n, n))
            assertTrue(tiles.size in 1..9)
            assertTrue(tiles.all { it.z <= 16 })
            for (x in listOf(0, n / 2, n - 1)) for (y in listOf(0, n / 2, n - 1)) assertTrue(
                tiles.any {
                    x >= it.left && x < it.left + it.size && y >= it.top && y < it.top + it.size
                }
            )
            val where = MapMath.fromScreen(at, 73.0, 139.0, n, n)
            assertArrayEquals(
                doubleArrayOf(73.0, 139.0),
                MapMath.toScreen(at, where[0], where[1], n, n),
                1e-6,
            )
        }
        val close = view.copy(zoom = 17.0)
        assertTrue(mapSpan(close, 456).endsWith(" m"))
        assertTrue(WeatherKey(close, "KATX", "hrrr", "temp").span in .00001..0.2)
        assertTrue(visibleTiles(close, IntSize(456, 456)).all { it.z == 16 && it.size == 512.0 })
    }

    @Test
    fun zoomOutUsesCachedQuadrantsAtCorrectOffsets() {
        val parent = BaseKey(Basemap.Topo, 7, 20, 44)
        val kids =
            mapOf(
                parent.copy(z = 8, x = 40, y = 88) to "NW",
                parent.copy(z = 8, x = 41, y = 88) to "NE",
                parent.copy(z = 8, x = 40, y = 89) to "SW",
                parent.copy(z = 9, x = 83, y = 179) to "corner",
            )
        val got = mutableMapOf<String, List<Int>>()
        childTiles(parent, 2, kids::get) { value, n, x, y -> got[value] = listOf(n, x, y) }
        assertEquals(listOf(2, 0, 0), got["NW"])
        assertEquals(listOf(2, 1, 0), got["NE"])
        assertEquals(listOf(2, 0, 1), got["SW"])
        assertEquals(listOf(4, 3, 3), got["corner"])
        assertEquals(parent, kids.keys.last().parent(2))
        childTiles(parent.copy(style = Basemap.Relief), 2, kids::get) { _, _, _, _ ->
            fail("mixed styles")
        }
    }

    @Test
    fun pinchCountsPreserveHighAndSuppressEarlyDouble() {
        fun series(vararg impulses: Int, triple: Boolean = true): List<Int> {
            val d = PinchDetector(2, triple)
            return (0..4500 step 10).mapNotNull {
                if (d.sample(it.toLong(), if (it in impulses) .52f else .02f, .1f)) d.detected
                else null
            }
        }
        assertEquals(listOf(2), series(600, 850, triple = false))
        assertEquals(listOf(3), series(600, 850, 1100))
        assertEquals(listOf(3), series(600, 850, 1370))
        assertEquals(listOf(2, 3), series(600, 850, 2600, 2850, 3100))
        assertEquals(emptyList<Int>(), series(600, 720))
        assertEquals(emptyList<Int>(), series(600, 850, 1100, 1230))
        assertEquals(PinchAction.Back, PinchAction.saved("invalid", PinchAction.Back))
        assertEquals(PinchAction.Off, WatchSettings().pinchTriple)
    }

    @Test
    fun confirmationRequiresSameFocusWithoutInterveningInput() {
        val c = PinchConfirmation()
        val a = Any()
        val b = Any()
        assertFalse(c.confirm(a, 0, 0))
        assertFalse(c.confirm(b, 0, 1500))
        assertFalse(c.confirm(b, 1, 3000))
        assertFalse(c.confirm(b, 1, 9000))
        assertTrue(c.confirm(b, 1, 11000))
        assertFalse(c.confirm(b, 1, 12500))
        c.clear()
        assertFalse(c.confirm(b, 1, 14000))
    }

    @Test
    fun pinchOnlyReachesTopmostHandler() {
        val hits = mutableListOf<String>()
        val parent: (Float) -> Unit = {}
        val child: (Float) -> Unit = {}
        CrownBus.push(parent) { hits += "root" }
        try {
            CrownBus.push(child) { hits += it.label }
            assertTrue(CrownBus.pinch(PinchAction.Next))
            assertFalse(CrownBus.pinch(PinchAction.Off))
            CrownBus.remove(child)
            assertTrue(CrownBus.pinch(PinchAction.Select))
            assertEquals(listOf("Next", "root"), hits)
        } finally {
            CrownBus.remove(child)
            CrownBus.remove(parent)
        }
    }
}
