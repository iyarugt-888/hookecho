package io.hookecho.HookEcho

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.io.File

class ForecastWorkerTest {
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
}
