package io.hookecho.HookEcho.wear

import java.io.File
import java.time.Instant
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

// KRQO from wxdata::metar::tests::parses_vrb_wind_and_missing_temp.
internal val stationTime = Instant.parse("2026-12-14T18:00:00Z")
internal val stationOrigin = View(35.47, -98.0, 8.0)

internal fun stationBody(t: Long = stationTime.epochSecond) =
    JSONObject(
        """{"v":1,"done":true,"now":$t,"lat":35.47,"lon":-98,"stations":[{"icao":"KRQO","lat":35.47,"lon":-98,"temp_c":34,"dew_c":19,"time":$t,"direction":170,"wind_kt":11,"category":"VFR"}]}"""
    )

internal fun testStation() = reports(stationBody(), 35.47, -98.0, SpeedUnit.Knots)!!.single()

class StationTest {
    private val t = stationTime.epochSecond
    private val archive = StationArchive(File("."), stationOrigin, SpeedUnit.Knots)

    @Test
    fun magnusAndAge() {
        val r = testStation()
        assertEquals(41.230095, r.humidity!!, .0001)
        assertEquals(100.0, r.copy(temp = 18.0).humidity!!, 0.0)
        assertNull(r.copy(dew = null).humidity)
        assertEquals("90m", r.age(stationTime.plusSeconds(5400)))
        assertEquals("stale", r.age(stationTime.plusSeconds(5401)))
        assertEquals("future", r.age(stationTime.minusSeconds(1)))
    }

    @Test
    fun barbsMatchRustAndPointTowardSource() {
        for ((speed, count) in listOf(1 to 0, 5 to 2, 20 to 3, 65 to 5)) assertEquals(
            count,
            windBarb(speed.toDouble(), 0.0).size,
        )
        assertTrue(windBarb(null, 270.0).isEmpty())
        assertTrue(windBarb(12.0, null).isEmpty())
        assertEquals(-1f, windBarb(5.0, 0.0).first().second.y, .001f)
        assertEquals(1f, windBarb(5.0, 90.0).first().second.x, .001f)
        val north = testStation().copy(point = stationOrigin.copy(lat = 35.57), km = 11.1)
        assertEquals(-.555f, stationOffset(stationOrigin, north, 20.0).y, .001f)
    }

    @Test
    fun variableWindAndMissingData() {
        val body = stationBody()
        val obs = body.getJSONArray("stations").getJSONObject(0)
        obs.put("direction", "VRB").put("wind_kt", 3).put("category", JSONObject.NULL)
        obs.remove("temp_c")
        val r = archive.decode(body, t)!!.rows.single()
        assertNull(r.direction)
        assertNull(r.humidity)
        assertNull(r.category)
        assertTrue(r.summary.contains("3 kt"))
        obs.put("wind_kt", -1).put("dew_c", JSONObject.NULL)
        assertEquals("", archive.decode(body, t)!!.rows.single().summary)
        obs.put("lon", -105)
        assertNull(archive.decode(body, t))
    }

    @Test
    fun legacyAndCorruptFiles() {
        val root = java.nio.file.Files.createTempDirectory("legacy").toFile()
        try {
            val file = File(root, "stations.json")
            file.writeText(stationBody().toString())
            val store = StationArchive(root, stationOrigin, SpeedUnit.Knots)
            assertEquals("KRQO", store.load(t).single().rows.single().station)
            file.writeText("{")
            assertTrue(store.load(t).isEmpty())
            file.writeText("x".repeat(384 * 1024 + 1))
            assertTrue(store.load(t).isEmpty())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun correctionsAndStaleReplies() {
        val first = archive.merge(emptyList(), stationBody(), t)!!
        val b = stationBody(t).put("now", t + 60)
        b.getJSONArray("stations").getJSONObject(0).put("temp_c", 33)
        val corrected = archive.merge(first, b, t + 60)!!
        assertEquals(33.0, corrected.single().rows.single().temp!!, 0.0)
        assertNull(archive.merge(corrected, stationBody(t), t + 120))
        assertNull(archive.merge(corrected, stationBody(t - 10).put("now", t + 120), t + 120))
        assertNull(archive.merge(first, stationBody(t + 61), t))
        assertNull(archive.merge(first, stationBody().put("lat", 34), t))
        assertNull(archive.merge(first, stationBody().put("done", false), t))
    }

    @Test
    fun boundedCacheAndHistory() {
        val root = java.nio.file.Files.createTempDirectory("stations").toFile()
        try {
            val store = StationArchive(root, stationOrigin, SpeedUnit.Knots)
            var data = emptyList<StationBatch>()
            for (i in 0..60) data = store.merge(data, stationBody(t + i * 600), t + i * 600)!!
            store.save(data)
            val saved = store.load(t + 36000)
            assertEquals(48, saved.size)
            assertTrue(
                StationArchive(root, stationOrigin.copy(lat = 35.48), SpeedUnit.Knots)
                    .load(t + 36000)
                    .isEmpty()
            )
            assertTrue(stationHistory(saved, testStation(), t + 36000 + 86401).isEmpty())
            val history = stationHistory(saved, testStation(), t + 36000)
            assertEquals(48, history.size)
            val line = StationField.Wind.lines(history, SpeedUnit.MetresPerSecond).single()
            assertEquals(5.659, line.values.last()!!, .002)
            assertEquals(5400L, line.maxGapSeconds)
            assertTrue(
                stationHistory(
                        saved,
                        testStation().copy(point = stationOrigin.copy(lon = -97.0)),
                        t + 36000,
                    )
                    .isEmpty()
            )
        } finally {
            root.deleteRecursively()
        }
    }
}
