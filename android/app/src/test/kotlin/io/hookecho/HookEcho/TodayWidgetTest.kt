package io.hookecho.HookEcho

import java.time.Instant
import java.time.ZoneId
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class TodayWidgetTest {
    val point = DailyPoint.of(35.0,-97.0)
    val zone = ZoneId.of("America/Chicago")
    val t = Instant.parse("2026-12-14T18:00:00Z").epochSecond
    private fun body() = point.request().put("now", t).put("v",1)
        .put("forecast", JSONObject().put("source","NWS").put("hourlyIssued", t)
            .put("hourly", JSONArray()
                .put(JSONObject().put("at", t).put("f",32).put("pop",0).put("text","Cloudy"))
                .put(JSONObject().put("at", t+7200).put("pop",60))))
    @Test fun preservesLocalTimeAndGaps() {
        val b = dailyBrief(point,body(),t,zone)!!
        assertTrue(b.main.startsWith("32°F / 0°C"))
        assertTrue(b.detail.contains("12:00 pm"))
        assertTrue(b.detail.endsWith("0%  —  60%  —  —  —"))
        assertEquals("Hourly gap",dailyBrief(point,body(),t+3600,zone)!!.main)
    }
    @Test fun rejectsStaleOrWrongContext() {
        assertEquals("Forecast stale",dailyBrief(point,body(),t+10800,zone)!!.main)
        assertNull(dailyBrief(point,body().put("lat",34.0),t,zone))
        assertNull(dailyBrief(point,body(),t-1,zone))
        assertNull(dailyBrief(point,body().put("v",2),t,zone))
    }
    @Test fun futureOutingsRemainAvailableAcrossCurrentGap() {
        val b = dailyBrief(point,body(),t+3600,zone)!!
        assertTrue(planOutings(b.hourly,b.issued,t+3600,2,24).isEmpty())
        val next = planOutings(b.hourly,b.issued,t+3600,1,24).single()
        assertEquals(t+7200,next.start)
        assertEquals(60,next.peak)
        assertTrue(dailyBrief(point,body(),t+10800,zone)!!.hourly.isEmpty())
    }
}
