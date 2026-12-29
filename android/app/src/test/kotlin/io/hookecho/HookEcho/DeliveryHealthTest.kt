package io.hookecho.HookEcho

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeliveryHealthTest {
    private fun place(name: String, lat: Double, radius: Double = 0.0) =
        Nws.Watch(name, lat, -97.0, listOf(doubleArrayOf(lat, -97.0)), radiusMi = radius)

    private val home = place("Home", 35.0)
    private val work = place("Work", 36.0)
    private val t0 = 1_700_000_000_000L
    private val min = 60_000L

    private fun ok(vararg w: Nws.Watch) =
        AlertPass.Outcome(w.toList(), w.map { it.key }.toSet(), emptyMap(), false, null)

    private fun lost(vararg w: Nws.Watch, why: Failure = Failure.NETWORK) =
        AlertPass.Outcome(w.toList(), emptySet(), w.associate { it.key to why }, false, why)

    @Test
    fun aFailureKeepsTheLastVerificationTime() {
        val h = DeliveryHealth().after(ok(home, work), Scheduler.SERVICE, t0)
            .after(lost(home, work), Scheduler.ALARM, t0 + 5 * min)
        assertEquals(t0, h.places[home.key]!!.verifiedAt)
        assertEquals(Failure.NETWORK, h.places[home.key]!!.failure)
        assertEquals(Scheduler.ALARM, h.failedBy)
        assertEquals(1, h.failuresInARow)
        val again = h.after(ok(home, work), Scheduler.WORKER, t0 + 10 * min)
        assertEquals(0, again.failuresInARow)
        assertNull(again.places[home.key]!!.failure)
        assertEquals("the last failure stays on record", t0 + 5 * min, again.failedAt)
    }

    @Test
    fun movingOrResizingAPlaceStartsItsRecordAgain() {
        val h = DeliveryHealth().after(ok(home), Scheduler.SERVICE, t0)
        val renamed = h.after(lost(home.copy(name = "House")), Scheduler.SERVICE, t0 + min)
        assertEquals(t0, renamed.places.values.single().verifiedAt)
        for (moved in listOf(place("Home", 35.1), place("Home", 35.0, 10.0))) {
            val next = h.after(lost(moved), Scheduler.SERVICE, t0 + min)
            assertEquals(0L, next.places.values.single().verifiedAt)
        }
    }

    @Test
    fun theRecordSurvivesARestart() {
        val h = DeliveryHealth().after(ok(home), Scheduler.SERVICE, t0).after(lost(home, work), Scheduler.WORKER, t0 + 1)
            .copy(timedOutAt = 7, serviceNextAt = 9)
        assertEquals(h, DeliveryHealth.parse(h.json()))
        assertEquals(DeliveryHealth(), DeliveryHealth.parse(null))
        assertEquals(DeliveryHealth(), DeliveryHealth.parse("not json"))
    }

    @Test
    fun anUnreadableSettingsFileKeepsThePlaces() {
        val h = DeliveryHealth().after(ok(home), Scheduler.SERVICE, t0).after(
            AlertPass.Outcome(emptyList(), emptySet(), emptyMap(), false, Failure.SETTINGS), Scheduler.SERVICE, t0 + 1,
        )
        assertEquals(1, h.places.size)
    }

    @Test
    fun aFailedCheckIsRetriedSoonerThanTheCalmCadence() {
        assertEquals(300_000L, DeliveryHealth.serviceWaitMs(false, false, 0))
        assertEquals(900_000L, DeliveryHealth.serviceWaitMs(false, true, 0))
        assertEquals(60_000L, DeliveryHealth.serviceWaitMs(true, true, 0))
        assertEquals(
            listOf(60_000L, 120_000L, 240_000L, 300_000L, 300_000L),
            (1..5).map { DeliveryHealth.serviceWaitMs(false, false, it) },
        )
        assertEquals(900_000L, DeliveryHealth.serviceWaitMs(false, true, 500))
    }

    @Test
    fun freshMeansEveryPlaceRecently() {
        val h = DeliveryHealth().after(ok(home), Scheduler.SERVICE, t0)
        assertTrue(h.fresh(listOf(home), t0 + min, 2 * min))
        assertFalse(h.fresh(listOf(home), t0 + 3 * min, 2 * min))
        assertFalse(h.fresh(listOf(home, work), t0 + min, 2 * min))
        assertFalse("clock set back", h.fresh(listOf(home), t0 - min, 2 * min))
    }

    private fun now(at: Long, alive: Boolean = false, alarm: Long = 0, access: DeliveryAccess = DeliveryAccess(), on: Boolean = true) =
        DeliveryText.Now(on, alive, access, alarm, at)

    private fun section(h: DeliveryHealth, n: DeliveryText.Now, name: String) =
        DeliveryText.sections(h, n).toMap()[name].orEmpty()

    @Test
    fun theReadoutNamesTheScheduleAndTheNextCheck() {
        val h = DeliveryHealth(serviceNextAt = t0 + 4 * min)
        assertTrue("Foreground service" in section(h, now(t0, alive = true, alarm = t0 + min), "Now"))
        assertTrue("within 4 min" in section(h, now(t0, alive = true, alarm = t0 + min), "Now"))
        assertTrue("within 1 min" in section(h, now(t0, alarm = t0 + min), "Now"))
        assertTrue("Android's schedule" in section(h, now(t0, alarm = t0 + min, access = DeliveryAccess(exactAlarms = false)), "Now"))
        assertTrue("overdue by 10 min" in section(h, now(t0, alarm = t0 - 10 * min), "Now"))
        assertTrue("worker" in section(h, now(t0), "Now"))
        assertTrue("Off" in section(h, now(t0, on = false), "Now"))
    }

    @Test
    fun theReadoutIsHonestAboutWhatIsMissing() {
        val h = DeliveryHealth().after(ok(home), Scheduler.SERVICE, t0).after(lost(home, work), Scheduler.ALARM, t0 + 5 * min)
            .copy(timedOutAt = t0 + min)
        val n = now(t0 + 10 * min, alarm = t0 + 11 * min, access = DeliveryAccess(notifications = false, blockedChannels = listOf("Warnings")))
        val places = section(h, n, "Locations")
        assertTrue(places, "Home: verified 10 min ago. Last try failed 5 min ago" in places)
        assertTrue(places, "Work: not verified yet" in places)
        val attention = section(h, n, "Needs attention")
        assertTrue("Notifications are off" in attention && "Warnings" in attention)
        assertTrue("backup alarm" in section(h, n, "Last failure"))
        assertTrue("9 min ago" in section(h, n, "Android's time limit"))
    }

    @Test
    fun theSummaryCountsUnverifiedPlaces() {
        val at = { t: Long -> "T${(t - t0) / min}" }
        assertEquals("No saved locations to check", DeliveryText.summary(DeliveryHealth(), at))
        val good = DeliveryHealth().after(ok(home, work), Scheduler.SERVICE, t0)
        assertEquals("2 locations checked at T0", DeliveryText.summary(good, at))
        assertEquals(
            "2 of 2 locations not checked: no answer from api.weather.gov",
            DeliveryText.summary(good.after(lost(home, work), Scheduler.SERVICE, t0 + min), at),
        )
    }

    @Test
    fun aLapseInCoverageIsSaidOnce_ThePlaceAndSinceWhen() {
        val at = { t: Long -> "T${(t - t0) / min}" }
        val good = DeliveryHealth().after(ok(home, work), Scheduler.SERVICE, t0)
        assertNull(DeliveryText.lost(good, t0 + min, at))
        val once = good.after(lost(home, work), Scheduler.ALARM, t0 + 50 * min)
        assertNull("one bad check is not a lapse", DeliveryText.lost(once, t0 + 50 * min, at))
        val twice = once.after(lost(home, work), Scheduler.ALARM, t0 + 55 * min)
        val (title, text) = DeliveryText.lost(twice, t0 + 55 * min, at)!!
        assertEquals("HookEcho cannot check 2 of 2 locations", title)
        assertEquals("Home, Work: last checked at T0, no answer from api.weather.gov. A warning there would not be shown.", text)
        assertTrue("Out of date: Home, Work" in section(twice, now(t0 + 55 * min), "Needs attention"))
        assertNull(DeliveryText.lost(twice.after(ok(home, work), Scheduler.ALARM, t0 + 60 * min), t0 + 60 * min, at))
        // A place abroad has its definite answer.
        val abroad = AlertPass.Outcome(listOf(home), emptySet(), mapOf(home.key to Failure.OUTSIDE), false, null)
        assertTrue(DeliveryHealth().after(abroad, Scheduler.ALARM, t0).stale(t0 + 90 * min).isEmpty())
    }

    @Test
    fun aClockSetBackIsNotAnAge() {
        assertEquals("at an unknown time", DeliveryText.ago(t0 + 10 * min, t0))
    }
}
