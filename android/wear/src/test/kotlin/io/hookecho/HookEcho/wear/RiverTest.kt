package io.hookecho.HookEcho.wear

import java.util.zip.GZIPInputStream
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

internal fun waterFixture(name: String) =
    JSONObject(
        GZIPInputStream(
                requireNotNull(RiverTest::class.java.getResourceAsStream("/river/$name.json.gz"))
            )
            .bufferedReader()
            .use { it.readText() }
    )

internal fun austinGauge() = gaugeInfo(waterFixture("detail"), "ACRT2")

internal fun austinLevel() =
    floodLevels(waterFixture("library"), "ACRT2").single { it.height == 30.0 }

class RiverTest {
    @Test
    fun nwpsHistory() {
        val d = austinGauge()
        assertEquals("Colorado River (TX) at Austin", d.gauge.name)
        assertEquals(12.29, d.gauge.stage!!, 0.001)
        assertEquals(33.0, d.levels.single { it.second == "minor" }.first, .001)
        assertEquals(51.0, d.crests.first().first, .001)
        assertTrue(d.crests.first().second.startsWith("1869-07-07"))
        assertTrue(d.impacts.isNotEmpty())
        assertTrue(runCatching { gaugeInfo(waterFixture("detail"), "BAD") }.isFailure)
        val h = hydro(waterFixture("history"))
        assertEquals(712, h.obs.size)
        assertEquals(120, h.fc.size)
        assertEquals(138.0, h.obs.last().flow!!, .001)
        assertEquals(2, h.lines(false, 24).size)
        assertTrue(h.lines(false, 24).first().times.size < h.lines(false, 720).first().times.size)
        assertEquals(h.obs.last().at, d.gauge.time)
    }

    @Test
    fun unitsAndAge() {
        val b = waterFixture("detail")
        val t = b.getJSONObject("status").getJSONObject("observed")
        t.put("primary", -999)
        assertNull(gaugeInfo(b, "ACRT2").gauge.stage)
        t.put("primary", -2)
        val g = gaugeInfo(b, "ACRT2").gauge
        assertEquals(-2.0, g.stage!!, 0.0)
        assertEquals("Old / unverified", g.label(g.time!! + 8000))
        t.put("primaryUnit", "kcfs")
        assertNull(gaugeInfo(b, "ACRT2").gauge.stage)
        val h = waterFixture("history")
        h.getJSONObject("observed").put("secondaryUnits", "cms")
        assertNull(hydro(h).obs.first().flow)
        val p = g.point
        assertEquals(5, gauges(waterFixture("nearby"), p).size)
        assertTrue(gauges(waterFixture("nearby"), p.copy(lat = 49.0)).isEmpty())
    }

    @Test
    fun stageIdentity() {
        val g = austinGauge().gauge
        val level = austinLevel()
        val geometry = waterFixture("extent")
        val shape = floodShape(geometry, g, level)
        assertTrue(shape.rings.isNotEmpty() && shape.extent > 0)
        assertEquals("interval_stage", level.field)
        assertTrue(runCatching { floodShape(geometry, g, level.copy(height = 32.0)) }.isFailure)
        assertTrue(runCatching { floodShape(geometry, g.copy(lid = "OTHER"), level) }.isFailure)
        assertTrue(
            runCatching { floodShape(geometry.put("exceededTransferLimit", true), g, level) }
                .isFailure
        )
        assertTrue(runCatching { libraryUrl("bad'") }.isFailure)
        assertTrue(floodLevels(JSONObject("""{"layers":[]}"""), "ACRT2").isEmpty())
        assertTrue(runCatching { floodLevels(JSONObject("""{"error":{}}"""), "ACRT2") }.isFailure)
    }

    @Test
    fun cacheIsScopedAndFallsBackWithoutRestamping() =
        kotlinx.coroutines.runBlocking {
            val dir = java.nio.file.Files.createTempDirectory("nwps").toFile()
            val b = waterFixture("detail")
            val parse = { json: JSONObject -> gaugeInfo(json, "ACRT2") }
            try {
                val live =
                    riverFetch(dir, "detail", 300, false, parse) { b.toString().toByteArray() }
                val cached = riverFetch(dir, "detail", 300, false, parse) { error("offline") }
                assertFalse(cached.offline)
                val fallback = riverFetch(dir, "detail", 300, true, parse) { error("offline") }
                assertTrue(fallback.offline)
                assertEquals(live.fetched, fallback.fetched)
                assertTrue(
                    runCatching { riverFetch(dir, "other", 300, false, parse) { error("offline") } }
                        .isFailure
                )
                b.getJSONObject("status")
                    .getJSONObject("observed")
                    .put("validTime", "2020-01-01T00:00:00Z")
                val late =
                    riverFetch(dir, "detail", 300, true, parse) { b.toString().toByteArray() }
                assertTrue(late.offline)
                assertEquals(live.value.gauge.time, late.value.gauge.time)
            } finally {
                dir.deleteRecursively()
            }
        }

    @Test
    fun motionSensitivityAndSampleGap() {
        fun detects(sensitivity: Int, skip: Boolean): Boolean {
            val d = PinchDetector(sensitivity)
            return (0..1200 step 10)
                .filterNot { skip && it in 620..790 }
                .any { d.sample(it.toLong(), if (it == 600 || it == 850) .6f else .05f, 0f) }
        }
        assertTrue(detects(2, false))
        assertFalse(detects(1, false))
        assertFalse(detects(2, true))
    }

    @Test
    fun pairedImpulsesRequireStillness() {
        fun hits(pulses: Set<Int>, rotate: Int = 0): Int {
            val detector = PinchDetector()
            return (0..2800 step 10).count {
                detector.sample(
                    it.toLong(),
                    if (it in pulses) 1.4f else .1f,
                    if (it == rotate) 1.1f else .1f,
                )
            }
        }
        assertEquals(1, hits(setOf(600, 860, 1200, 1450)))
        assertEquals(0, hits(setOf(600)))
        assertEquals(0, hits(setOf(600, 1350)))
        assertEquals(0, hits(setOf(600, 860), 700))
        assertEquals(0, hits(setOf(600, 860, 980)))
        assertEquals(0, hits((600..2000 step 10).toSet()))
    }
}
