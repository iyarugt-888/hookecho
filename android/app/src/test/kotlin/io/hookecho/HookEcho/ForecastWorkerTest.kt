package io.hookecho.HookEcho

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.io.File

class ForecastWorkerTest {
    @Test fun dailySettingsRequireVersionPointAndAllowedInterval() {
        val p = DailyPoint.of(35.47, -97.52)
        val cfg = DailyConfig(p, 60, 20, "phone")
        assertEquals(cfg, DailyConfig.parse(cfg.json()))
        for (k in listOf("minutes", "v", "lon", "revision")) {
            assertNull(DailyConfig.parse(JSONObject(cfg.json()).put(k, -1).toString()))
        }
        assertEquals(true, PointLink.valid(p.request(), PointLink.DAILY))
        assertEquals(false, PointLink.valid(p.request().put("lat", 35), PointLink.DAILY))
    }
    @Test fun cacheSurvivesNewWorkerButNeverRelabelsAnOldResult() {
        val dir = java.nio.file.Files.createTempDirectory("analysis").toFile()
        try {
            val q = JSONObject().put("service","map-frame").put("source","hrrr").put("lat",47).put("token","a")
            val body = JSONObject().put("v",1).put("done",true).put("now",5000)
            AnalysisCache(dir,q).save(body)
            val retry = AnalysisCache(dir,q.put("token","b"))
            assertEquals(5000,retry.read(5040)!!.getInt("now"))
            assertNull(retry.read(5046))
            assertNull(AnalysisCache(dir,q.put("lat",46)).read(5020))
            q.put("run",3600)
            AnalysisCache(dir,q).save(body)
            assertEquals(5000,AnalysisCache(dir,q).read(7000)!!.getInt("now"))
            assertNull(AnalysisCache(dir,q.put("source","rap")).read(7000))
        } finally { dir.deleteRecursively() }
    }

    @Test fun weatherJobsSurviveSerializationAndRejectUnsupportedMotion() {
        val body = JSONObject("""{"id":"wabc","lat":47.6,"lon":-122.3,"site":"KATX","source":"l2","field":"srv","lead":2,"run":1700000000,"span":0.01,"size":256}""")
        assertEquals(false,PointLink.valid(body,"map-frame"))
        body.put("east",5).put("north",-4)
        val rpc = PointLink.envelope(java.util.UUID.randomUUID().toString(),"map-frame",1000).put("body",body)
        val bytes = rpc.toString().toByteArray()
        val decoded = PointLink.decode(bytes,2000,4096)!!
        assertEquals(true,PointLink.valid(decoded.getJSONObject("body"),decoded.getString("service")))
        assertNull(PointLink.decode(bytes,1001 + PointLink.TTL,4096))
        assertNull(PointLink.decode(bytes,2000,bytes.size-1))
    }

    @Test
    fun theSettingsFileRoundTripsAndFallsBackToDefaults() {
        val c = ForecastWorker.Config(hours = 4, fahrenheit = false, products = listOf("t2m", "gust"), watchLat = 35.3, watchLon = -97.3)
        assertEquals(c, ForecastWorker.Config.parse(c.json()))
        // An interval that is not a choice is off; no products means the tile's defaults.
        val odd = ForecastWorker.Config.parse("""{"hours":5,"products":[]}""")
        assertEquals(0, odd.hours)
        assertEquals(ForecastWorker.DEFAULT_PRODUCTS, odd.products)
        assertNull(odd.watchPosition())
        assertEquals(ForecastWorker.Config(), ForecastWorker.Config.parse("junk"))
        // The app (Rust) reads back the interval from the same file.
        assertEquals(4, JSONObject(c.json()).getInt("hours"))
    }

    /** The request is the one `watch_link.rs` parses (its contract test reads the same shape). */
    @Test
    fun theRequestAsksTheHrrrOverTheNextDay() {
        val r = JSONObject(ForecastWorker.request(35.4712, -97.5199, listOf("t2m", "cape")))
        assertEquals("bg", r.getString("id"))
        assertEquals(35.471, r.getDouble("lat"), 1e-9)
        assertEquals("hrrr", r.getJSONArray("models").getString(0))
        assertEquals(24, r.getInt("hours"))
        assertEquals(2, r.getJSONArray("products").length())
        // The same request the Rust side's live test sends (`the_background_forecast_reads_the_live_hrrr`).
        val fixture = File("../wear/src/test/resources/phone_forecast_bg_okc.json").readText()
        assertEquals("bg", JSONObject(fixture).getString("id"))
    }

    @Test
    fun workerInputSurvivesSerializationAndRejectsLegacyDefaults() {
        val now = 1800000000000L
        val token = java.util.UUID.randomUUID().toString()
        val q = JSONObject(ForecastWorker.request(35.3, -97.3, listOf("cape", "pwat"))).put("id", "w123")
        val o = PointLink.envelope(token, "environment", now).put("body", q)
        val bytes = o.toString().toByteArray()
        val restored = PointLink.decode(bytes, now, 4096)!!
        assertEquals(token, restored.getString("token"))
        assertEquals(true, PointLink.valid(restored.getJSONObject("body")))
        assertNull(PointLink.decode(bytes, now + PointLink.TTL + 1))
        assertNull(PointLink.decode(bytes, now, 10))
        assertNull(PointLink.decode(o.put("version", 3).toString().toByteArray(), now))
        assertEquals(false, PointLink.valid(q.put("lat", 100)))
        assertEquals(false, PointLink.valid(q.put("lat", 35).put("products", org.json.JSONArray("[\"unknown\"]"))))
        assertNull(ForecastWorker.Config(watchLat = -91.0, watchLon = 5.0).watchPosition())
    }
}
