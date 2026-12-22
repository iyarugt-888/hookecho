package io.hookecho.HookEcho.wear

import org.junit.Assert.*
import org.junit.Test

class TileControlsTest {
    @Test fun graphTargetsFollowRenderedOrderAndFillTheTile() {
        assertEquals("tiles", forecastZones(emptyList()).single().target)
        for (count in 1..4) {
            val slugs = ForecastTile.DEFAULT.reversed().take(count)
            val zones = forecastZones(slugs)
            assertEquals(384f, zones.sumOf { it.height.toDouble() }.toFloat(), .001f)
            assertEquals("forecast", zones.first().target)
            assertEquals(slugs.map { "plot/$it" }, zones.drop(1).map { it.target })
        }
    }

    @Test fun plotsKeepMissingHoursAndRespectUnits() {
        val d = exampleToday()
        val h = d.hours.first().copy(at = testHour, f = 32.0, mph = 10.0, pop = 0)
        val sparse = d.copy(hours = listOf(h, h.copy(at = testHour + 7200)))
        val s = WatchSettings(fahrenheit = false, speedUnit = SpeedUnit.MetresPerSecond)
        val wind = TileMetric.Wind.series(sparse, testHour + 1, s, 6)
        assertEquals("m/s", wind.unit)
        assertEquals(4.4704, wind.series.values.first()!!, .001)
        assertNull(wind.series.values[1])
        assertEquals(testHour + 7200, wind.series.times[2])
        assertEquals(0.0, TileMetric.Temperature.series(sparse, testHour, s, 12).series.values.first()!!, .001)
        assertEquals(0.0, TileMetric.Rain.series(sparse, testHour, s, 24).series.values.first()!!, .001)
    }
}
