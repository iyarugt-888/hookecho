package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.PointLink
import java.io.ByteArrayOutputStream
import java.util.Base64
import java.util.zip.DeflaterOutputStream
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class WeatherTest {
    private val run = 1728000000L
    private val k =
        WeatherKey(View(47.75, -122.25, 8.5), "KATX", "hrrr", "refc", run = run, lead = 60)

    private fun body(q: WeatherKey = k) =
        q.request()
            .put("v", 1)
            .put("now", run + 90)
            .put("done", true)
            .put("requestedRun", q.run)
            .put("valid", run + 3600)
            .put("projection", "EPSG:3857")
            .put("min", -32)
            .put("max", 94.5)

    @Test
    fun contextChecks() {
        assertTrue(k.matches(body(), run + 90))
        for ((field, value) in
            mapOf(
                "v" to 2,
                "site" to "KTLX",
                "lat" to 48,
                "lead" to 0,
                "field" to "cape",
                "run" to run - 3600,
                "valid" to run,
                "now" to run + 9999,
                "span" to .05,
                "projection" to "other",
            )) assertFalse(field, k.matches(body().put(field, value), run + 90))
    }

    @Test
    fun pinnedTimeline() {
        assertEquals(2880, k.move(1000).lead)
        assertEquals(1080, k.copy(run = run + 3600).move(1000).lead)
        assertEquals(15, k.copy(source = "hrrr15").move(-12).lead)
        assertEquals(
            listOf(-4, -2, 0),
            k.copy(source = "mrms", lead = 0).loopKeys(3).map { it.lead },
        )
        assertEquals(5, k.copy(source = "l2", lead = 2).move(1, listOf(0, 2, 5)).lead)
        assertEquals(1, k.copy(lead = 2880).loopKeys(6).size)
        val auto = k.copy(run = 0, lead = 0)
        assertEquals(k, auto.pinned(body()))
        assertEquals(auto, auto.move(10))
    }

    @Test
    fun limitsAndProducts() {
        assertTrue(PointLink.valid(k.request(), k.service))
        for (q in
            listOf(
                k.copy(size = 512),
                k.copy(lead = 5),
                k.copy(field = "snow", source = "rap"),
                k.copy(source = "l2", field = "srv", east = 100),
                k.copy(source = "mrms"),
                k.copy(field = "unknown"),
            )) assertFalse(PointLink.valid(q.request(), q.service))
        val q = k.copy(service = "spc", source = "spc", field = "hail")
        assertTrue(PointLink.valid(q.request(), q.service))
        assertFalse(PointLink.valid(q.copy(day = 3).request(), q.service))
    }

    @Test
    fun checkedPaletteAndBoundedInflation() {
        fun packed(n: Int): JSONObject {
            val bytes = ByteArray(n)
            bytes[8] = 0x34
            bytes[11] = 0xff.toByte()
            bytes[1024] = 2
            val buffer = ByteArrayOutputStream()
            DeflaterOutputStream(buffer).use { it.write(bytes) }
            val compressed = buffer.toByteArray()
            return body()
                .put("pixels", Base64.getEncoder().encodeToString(compressed))
                .put("sha", digest(compressed))
        }
        val n = 1024 + 256 * 256
        val frame = packed(n)
        val (lut, pixels) = unpack(frame)
        assertEquals(0xff340000.toInt(), pixels[0])
        assertEquals(lut[0], pixels[1])
        for (bad in listOf(packed(n + 1), packed(n - 1), frame.put("sha", "x"))) assertTrue(
            runCatching { unpack(bad) }.isFailure
        )
    }

    @Test
    fun sourceAndStage() {
        val token = java.util.UUID.randomUUID().toString()
        val r = PointLink.envelope(token, k.service, 123).put("stage", "done")
        val a = PointAttempt("phone", token, k.service)
        assertNotNull(PointLink.decode(r.toString().toByteArray(), 123))
        assertFalse(a.advance("other", r))
        assertTrue(a.advance("phone", r))
        assertFalse(a.advance("phone", r))
        assertFalse(a.advance("phone", r.put("stage", "processing")))
    }
}
