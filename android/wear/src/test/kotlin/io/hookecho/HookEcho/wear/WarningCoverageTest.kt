package io.hookecho.HookEcho.wear

import java.time.Instant
import org.junit.Assert.*
import org.junit.Test

/** One check read by a clock that moves on while no worker runs. */
class WarningCoverageTest {
    private val now = Instant.parse("2026-12-29T18:00:00Z")
    private val home = doubleArrayOf(35.47, -97.52)
    private fun min(m: Long) = now.plusSeconds(m * 60)
    private fun warning(event: String, ends: Instant?, id: String = event, severity: String = "Severe") =
        Alert(id, event, "", severity, "Immediate", "Test", ends, "", "")
    private fun view(vararg a: Alert, place: Instant? = null) = WarningView(PointCheck.of(a.toList(), now, home, now), home, place)
    private fun WarningView.states(vararg minutes: Long) = minutes.map { at(min(it)).state }

    @Test fun aClearAnswerLastsAQuarterHourAndNoLonger() {
        val v = view()
        assertEquals(listOf(WarningState.Clear, WarningState.Clear, WarningState.Clear, WarningState.Overdue, WarningState.Overdue, WarningState.Overdue),
            v.states(0, 5, 10, 15, 30, 60))
        assertEquals(WarningState.Clear, v.at(min(15).minusMillis(1)).state)
        assertEquals(now, v.at(min(60)).checked)
        // Nothing past the quarter hour reads as clear, whatever slot shows it.
        for (m in 15L..180L step 5) v.at(min(m)).let {
            assertEquals(ReadingState.Stale, it.reading(home).state)
            assertFalse(it.line, it.line.startsWith("No warnings"))
            assertTrue(it.line, it.line.contains("not checked since"))
        }
        assertEquals(listOf(min(15), null), v.from(now).map { it.until })
    }

    @Test fun aWarningIsShownUntilItEndsAndThenIsNotTakenForClear() {
        val v = view(warning("Tornado Warning", min(10)))
        assertEquals(listOf(WarningState.Warned, WarningState.Warned, WarningState.Overdue, WarningState.Overdue, WarningState.Overdue),
            v.states(0, 5, 10, 15, 30))
        // One that outlasts the check is named as the last known, with the time.
        val long = view(warning("Flood Warning", min(45)))
        assertEquals(listOf(WarningState.Warned, WarningState.Overdue, WarningState.Overdue), long.states(10, 15, 60))
        assertEquals("Flood Warning", long.at(min(30)).warning?.event)
        assertTrue(long.at(min(30)).reading(home).description.contains("Then in force: Flood Warning"))
        assertNull(long.at(min(45)).warning)
        assertEquals(listOf(min(15), min(45), null), long.from(now).map { it.until })
        // The worst one first, then what is left.
        val two = view(warning("Flood Warning", min(12)), warning("Tornado Warning", min(6), severity = "Extreme"))
        assertEquals(listOf("Tornado Warning", "Flood Warning", null), two.from(now).map { it.warning?.event })
    }

    @Test fun aPlaceThatIsUnknownMovedOrTooOldIsNotClear() {
        val check = PointCheck.of(emptyList(), now, home, now)
        assertEquals(WarningState.NoPlace, WarningView(check, null).at(now).state)
        assertEquals(WarningState.Unchecked, WarningView(null, home).at(now).state)
        assertEquals(WarningState.Moved, WarningView(check, doubleArrayOf(35.5, -97.52)).at(now).state)
        assertEquals(WarningState.Unchecked, WarningView(check, home).at(now.minusSeconds(1)).state)
        assertEquals(listOf(WarningState.Clear, WarningState.NoPlace), view(place = min(4)).states(3, 4))
        for (s in listOf(WarningState.NoPlace, WarningState.Unchecked, WarningState.Moved))
            assertEquals(ReadingState.Missing, WarningCoverage(s).reading(home).state)
    }

    @Test fun messagesThatEndAWarningAreNotWarnings() {
        val a = warning("Tornado Warning", min(10))
        fun vtec(vararg action: String) = a.copy(vtec = action.map { "/O.$it.KOUN.TO.W.0071.261229T1800Z-261229T1845Z/" })
        for (gone in listOf(a.copy(cancelled = true), vtec("CAN"), vtec("UPG"))) assertTrue(view(gone).check!!.warnings.isEmpty())
        // "Will expire at 6:45" is sent while the warning still has minutes to run.
        val expiring = view(vtec("EXP"))
        assertEquals(listOf(WarningState.Warned, WarningState.Overdue), expiring.states(9, 15))
        assertNull(expiring.at(min(10)).warning)
        assertEquals("KOUN.TO.W.0071", vtec("EXP").key)
        assertTrue(PointCheck.of(listOf(vtec("EXP")), min(10), home, min(10)).warnings.isEmpty())
        // Called off for some counties and continued for the rest.
        assertEquals(1, view(vtec("CAN", "CON")).check!!.warnings.size)
        assertEquals("KOUN.TO.W.0071", vtec("CAN", "CON").key)
        assertEquals("Tornado Warning", a.key)
    }

    @Test fun theFeedsVtecThreatAndCancellationAreRead() {
        fun feature(type: String, parameters: String) = """{"features":[{"properties":{"id":"x","event":"Tornado Warning","messageType":"$type",
            "status":"Actual","parameters":$parameters}}]}"""
        val a = NwsAlerts.parse(feature("Update", """{"VTEC":["/O.CON.KOUN.TO.W.0071.000000T0000Z-261229T1845Z/"],"tornadoDamageThreat":["CATASTROPHIC"]}""")).single()
        assertEquals("KOUN.TO.W.0071", a.key)
        assertEquals(2, a.threat)
        assertFalse(a.ended)
        assertTrue(NwsAlerts.parse(feature("Cancel", "{}")).single().ended)
    }

    @Test fun aSavedCheckReadsBackWholeOrNotAtAll() {
        val c = PointCheck.of(listOf(warning("Tornado Warning", min(10))), now, home, now)
        assertEquals(c, PointCheck.parse(c.json()))
        assertNull(PointCheck.parse(c.json().replace("\"until\"", "\"x\"")))
        assertNull(PointCheck.parse("{}"))
    }

    @Test fun theListSaysNoneOnlyForAPlaceCheckedLately() {
        assertEquals("Your location not checked", WatchAlerts().none(now))
        val clear = WatchAlerts().refreshed(emptyList(), emptyList(), now)
        assertTrue(clear.none(min(1)).startsWith("None in force · "))
        assertEquals("Your location checked 5 min ago", clear.checkedText(min(5)))
        for (m in listOf(10L, 15, 30, 60)) assertEquals("Update overdue", clear.active(min(m)).none(min(m)))
        // The state's answer says nothing about here.
        val state = clear.refreshed(null, listOf(warning("Flood Warning", min(90))), min(14))
        assertTrue(state.active(min(14)).hereKnown(min(14)))
        assertFalse(state.active(min(16)).hereKnown(min(16)))
        assertFalse(WatchAlerts(areaAt = now).hereKnown(now))
        assertEquals("State checked just now · your location not checked", WatchAlerts(areaAt = now).checkedText(now))
    }

    @Test fun aRadarThatStaysDownDoesNotHoldBackTheNextCheck() {
        assertTrue(RefreshWorker.retries(false, 0))
        assertTrue(RefreshWorker.retries(false, 1))
        assertFalse(RefreshWorker.retries(false, 2))
        assertFalse(RefreshWorker.retries(true, 0))
    }
}
