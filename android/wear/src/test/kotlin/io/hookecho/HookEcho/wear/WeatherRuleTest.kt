package io.hookecho.HookEcho.wear

import java.io.File
import java.time.Instant
import java.time.ZoneId
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class WeatherRuleTest {
    private val now = testHour
    private val d = exampleToday()
    private val data = RuleData(today = d)

    @Test fun presetsRoundTripAndRejectInvalidRules() {
        for (r in rulePresets.values) assertEquals(r, WeatherRule.parse(r.json()))
        for ((k, v) in mapOf("v" to 2, "field" to "nonsense", "title" to "eight888", "tap" to "url",
            "test" to "bad", "no" to "@field:gustmph", "limit" to 1000000)) {
            assertNull(k, WeatherRule.parse(JSONObject(WeatherRule().json()).put(k, v).toString()))
        }
        assertFalse(WeatherRule("model/t2m", test = RuleTest.Below).valid())
        assertFalse(WeatherRule("gustkt", window = RuleWindow.Next).valid())
        assertNull(WeatherRule.parse("{"))
    }

    @Test fun conditionalAlternateUsesSameValidHourAndLocation() {
        val r = rulePresets.getValue("Rain or temp")
        val slots = data.evaluate(r, now + 240)
        assertEquals(listOf("48°F", "49°F", "40%", "Stale"), slots.map { it.reading.short })
        assertEquals(now + 3600, slots.first().until!!.epochSecond)
        assertTrue(slots.first().reading.description.contains("35.47"))
        assertEquals("52°F", data.evaluate(r.copy(window = RuleWindow.Peak, limit = 90.0), now).first().reading.short)
        assertEquals(ReadingState.Missing, RuleData(today = d.copy(hours = listOf(d.hours.first().copy(f = null))))
            .evaluate(r, now).first().reading.state)
    }

    @Test fun missingValuesAreNeverAnOtherwiseResult() {
        val r = WeatherRule(window = RuleWindow.Peak, test = RuleTest.Above, limit = 90.0, no = "Dry")
        assertEquals("Dry", data.evaluate(r, now).first().reading.short)
        assertEquals(ReadingState.Missing, RuleData(today = d.copy(hours = d.hours.filterIndexed { i, _ -> i != 2 }))
            .evaluate(r, now).first().reading.state)
        assertEquals(ReadingState.Stale, data.evaluate(r, now + 10800).single().reading.state)
        assertEquals(ReadingState.Missing, RuleData().evaluate(r, now).single().reading.state)
    }

    @Test fun rawComparisonAndLocalTime() {
        val sample = RuleSample(39.99, "%", now, "NWS")
        val r = WeatherRule(test = RuleTest.AtLeast, limit = 40.0, yes = "Yes", no = "{t}")
        assertEquals("12 pm", r.display(sample, ZoneId.of("America/Chicago")).short)
        assertEquals("Yes", r.display(sample.copy(value = 40.0)).short)
        assertTrue(r.copy(no = "Long message {v}").display(sample).short.length <= 7)
        assertEquals("1.0hPa", data.evaluate(WeatherRule("trend", digits = 1), now).first().reading.short)
    }

    @Test fun hrrrUsesRealRunUnitAndExpiry() {
        val json = File("src/test/resources/phone_forecast_bg_okc.json").readText()
        val f = PhoneData.parseForecast(json, Instant.ofEpochSecond(now - 7200))!!
        val model = RuleData(model = f)
        val rule = WeatherRule("model/t2m", modelUnit = "°F", test = RuleTest.Below, limit = 50.0, yes = "Cold")
        assertEquals("Cold", model.evaluate(rule, now - 3600).first().reading.short)
        assertEquals(ReadingState.Stale, model.evaluate(rule, now).single().reading.state)
        assertEquals(ReadingState.Missing, model.evaluate(rule.copy(modelUnit = "°C"), now - 3600).single().reading.state)
    }

    @Test fun gaugeAndRadarNeverSubstituteAnotherProductOrPin() {
        val stage = WeatherRule("stage", "River", gauge = "ABCD", test = RuleTest.Above, limit = 10.0, yes = "High")
        val radar = Snapshot.Meta("KTLX", Product.Reflectivity, Instant.ofEpochSecond(now), 52f, 35.47, -97.52)
        val data = RuleData(river = RuleSample(12.0, "ft", now, "ABCD"), radar = radar)
        assertEquals("High", data.evaluate(stage, now).first().reading.short)
        assertEquals(ReadingState.Missing, data.evaluate(stage.copy(gauge = "BBBB"), now).single().reading.state)
        assertEquals(ReadingState.Stale, data.evaluate(stage, now + 7200).single().reading.state)
        assertEquals("52dBZ", data.evaluate(WeatherRule("peak/Reflectivity"), now).first().reading.short)
        assertEquals(ReadingState.Missing, data.evaluate(WeatherRule("peak/Velocity"), now).single().reading.state)
    }

    @Test fun emptyStormTablesNeverProduceFalseAllClear() {
        val table = StormTable("KTLX", 35.4, -97.4, Instant.ofEpochSecond(now), emptyList())
        val d = RuleData(home = doubleArrayOf(35.47, -97.52), storms = listOf(table))
        val rule = rulePresets.getValue("Storm nearby").copy(no = "Far")
        assertEquals(ReadingState.Missing, d.evaluate(rule, now).single().reading.state)
        assertEquals(ReadingState.Stale, d.evaluate(rule, now + 900).single().reading.state)
        assertEquals("By N", d.copy(storms = listOf(table.copy(cells = listOf(StormSpot("A", 35.52, -97.52)))))
            .evaluate(rule, now).first().reading.short)
    }

    @Test fun firstMatchRespectsGapsAndExpiry() {
        val r = rulePresets.getValue("Rain ≥50%").copy(yes = "@field:temp°F")
        fun first(vararg hours: Int) = RuleData(today = d.copy(hours = hours.map { d.hours[it] }))
            .evaluate(r, now).first().reading
        assertEquals("51°F", first(0, 1, 2, 3).short)
        assertEquals(ReadingState.Missing, first(0, 2, 3).state)
        assertEquals(ReadingState.Missing, first(0, 1, 2).state)
        val slots = data.evaluate(r.copy(limit = 95.0, no = "No hit"), now)
        assertEquals(listOf("No hit", "No data", "No data", "Stale"), slots.map { it.reading.short })
    }

    @Test fun combinedTestsUseTheSameHour() {
        val r = rulePresets.getValue("Cold rain").copy(yes = "{v}{u}")
        val second = r.second!!
        fun result(other: SecondCondition) = data.evaluate(r.copy(second = other), now).first().reading.short
        assertEquals("No hit", result(second))
        assertEquals("65%", result(second.copy(limit = 51.0)))
        assertEquals("10%", result(second.copy(limit = 51.0, join = RuleJoin.Or)))
        assertEquals("80%", data.evaluate(r.copy(window = RuleWindow.Peak,
            second = second.copy(limit = 52.0)), now).first().reading.short)
    }

    @Test fun missingSecondNeverTakesEitherBranch() {
        val r = WeatherRule("obs°F", test = RuleTest.Above, limit = 10.0, yes = "Yes", no = "No",
            second = SecondCondition("gustkt", RuleTest.Above, 25.0, RuleJoin.Or))
        assertEquals(ReadingState.Missing, data.evaluate(r, now).first().reading.state)
        assertEquals("Yes", data.evaluate(r.copy(second = r.second!!.copy(field = "pressure")), now).first().reading.short)
    }

    @Test fun compoundSchemaRejectsDowngradeAndMixedSources() {
        val r = rulePresets.getValue("Cold rain")
        assertEquals(2, JSONObject(r.json()).getInt("v"))
        assertEquals(1, JSONObject(WeatherRule().json()).getInt("v"))
        assertNull(WeatherRule.parse(JSONObject(r.json()).put("v", 1).toString()))
        val second = r.second!!
        for (bad in listOf(second.copy(field = "obs°F"), second.copy(field = "?"), second.copy(test = RuleTest.Always)))
            assertNull(WeatherRule.parse(r.copy(second = bad).json()))
        assertFalse(r.copy(test = RuleTest.Always).valid())
        assertFalse(r.copy(second = second.copy(limit = Double.NaN)).valid())
        assertEquals(ReadingState.Missing, data.evaluate(r.copy(field = "bad"), now).single().reading.state)
    }
}
