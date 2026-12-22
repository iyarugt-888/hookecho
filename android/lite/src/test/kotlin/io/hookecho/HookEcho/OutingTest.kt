package io.hookecho.HookEcho

import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.*
import org.junit.Test

class OutingTest {
    private val t = Instant.parse("2026-03-08T07:00:00Z").epochSecond
    private fun bins(vararg values: Int?) = values.mapIndexed { i, v -> t + i * 3600L to v }

    @Test fun missingInvalidAndDuplicateHoursSplitTheSearch() {
        val hours = bins(5, null, 5, 101, 0, -1)
        assertTrue(planOutings(hours, t, t, 2, 24).isEmpty())
        assertTrue(planOutings(bins(0, 30, 40).filterIndexed { i, _ -> i != 1 }, t, t, 2, 24).isEmpty())
        assertTrue(planOutings(bins(0, 1) + bins(2), t, t, 2, 24).isEmpty())
        assertTrue(planOutings(bins(0, 1), t, t, 2, 1).isEmpty())
    }

    @Test fun elapsedTimeAcrossSpringTransition() {
        val slot = planOutings(bins(30, 30, 30), t, t, 2, 24).single()
        val zone = ZoneId.of("America/Chicago")
        assertEquals(1, Instant.ofEpochSecond(slot.start).atZone(zone).hour)
        assertEquals(4, Instant.ofEpochSecond(slot.end).atZone(zone).hour)
    }

    @Test fun tiesBreakBySumThenStart() {
        val slots = planOutings(bins(20, 20, null, 20, 5, null, 5, 20), t, t, 2, 24)
        assertEquals(listOf(3L, 6L, 0L), slots.map { (it.start - t) / 3600 })
    }
}

class OutingLocalTest {
    @Test fun includeOnlyFullLocalHours() {
        val t = Instant.parse("2026-12-15T02:00:00Z").epochSecond
        val rows = (0..12).map { t + it * 3600L to it }
        val zone = ZoneId.of("America/Chicago")
        assertEquals(t, planOutings(rows, t, t, 1, 24, true, zone).first().start)
        assertEquals(t + 11 * 3600, planOutings(rows, t, t, 2, 24, true, zone).single().start)
        assertEquals(t, planOutings(rows, t, t, 2, 24, false, zone).first().start)
    }
}
