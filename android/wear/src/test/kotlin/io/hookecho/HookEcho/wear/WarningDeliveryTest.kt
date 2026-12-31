package io.hookecho.HookEcho.wear

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import androidx.test.core.app.ApplicationProvider
import java.time.Instant
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WarningDeliveryTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val notifications get() = app.getSystemService(NotificationManager::class.java).activeNotifications
    private val pin = WatchSettings(locationMode = LocationMode.Manual, homeLat = 35.0, homeLon = -97.0)
    private val point = NwsAlerts.pointUrl(pin.homeLat, pin.homeLon)
    private fun warning(now: Instant) = Alert("test", "Tornado Warning", "Test", "Extreme", "Immediate",
        "Test area", now.plusSeconds(600), "", "")

    @Test fun oldAnswersCannotNotifyOrOverwriteANewerClearResult() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        WatchSettings.save(app, pin)
        val now = Instant.now()
        val alerts = listOf(warning(now))
        fun answer(at: Instant, url: String = point, rows: List<Alert> = alerts) =
            WarningComplication.publish(app, url, rows, at)
        answer(now.minusSeconds(5), NwsAlerts.pointUrl(36.0, -97.0))
        answer(now.minusSeconds(901))
        answer(now.plusSeconds(120))
        answer(now.minusSeconds(20), rows = emptyList())
        answer(now.minusSeconds(30))
        assertNull(WarningComplication.current(app))
        assertTrue(notifications.isEmpty())
        answer(now.minusSeconds(10))
        assertEquals("test", WarningComplication.current(app)?.alertId)
        assertEquals(1, notifications.size)
        assertTrue(notifications.single().notification.timeoutAfter in 1L..600000L)
        answer(now.minusSeconds(6), rows = emptyList())
        answer(now.minusSeconds(8))
        assertTrue(notifications.isEmpty())
        assertNull(WarningComplication.current(app))
    }

    @Test fun changedPreferencesApplyBeforeDelivery() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val now = Instant.now()
        val alerts = listOf(warning(now))
        WatchSettings.save(app, pin.copy(locationMode = LocationMode.Off))
        WarningComplication.publish(app, point, alerts, now.minusSeconds(3))
        WatchSettings.save(app, pin.copy(notifyWarnings = false))
        WarningComplication.publish(app, point, alerts, now.minusSeconds(2))
        assertEquals("test", WarningComplication.current(app)?.alertId)
        assertTrue(notifications.isEmpty())
        WatchSettings.save(app, pin)
        WarningComplication.publish(app, point, alerts, now.minusSeconds(1))
        assertEquals(1, notifications.size)
    }

    private val view get() = WarningComplication.view(app).at(Instant.now())

    @Test fun aCheckThatFailsLeavesTheLastAnswerAndAsksAgain() {
        WatchSettings.save(app, pin)
        assertEquals(WarningState.Unchecked, view.state)
        assertFalse(WarningComplication.check(app) { null })
        // Not reaching the NWS is never an all-clear.
        assertEquals(WarningState.Unchecked, view.state)
        assertTrue(WarningComplication.check(app) { assertEquals(point, it); emptyList() })
        assertEquals(WarningState.Clear, view.state)
        val checked = view.checked
        assertFalse(WarningComplication.check(app) { null })
        assertEquals(checked, view.checked)
        // Nowhere to ask about is not a failure to retry, and not clear either.
        WatchSettings.save(app, pin.copy(locationMode = LocationMode.Off))
        assertTrue(WarningComplication.check(app) { error("asked") })
        assertEquals(WarningState.NoPlace, view.state)
    }

    @Test fun anotherPlaceIsNotCoveredByTheLastOne() {
        WatchSettings.save(app, pin)
        WarningComplication.check(app) { emptyList() }
        // A fix wanders by metres; that is the same place, for a clear answer and for a warning.
        WatchSettings.save(app, pin.copy(homeLat = 35.0002))
        assertEquals(WarningState.Clear, view.state)
        WatchSettings.save(app, pin.copy(homeLat = 35.1))
        assertEquals(WarningState.Moved, view.state)
        // An answer about the old place, asked for later, does not hold back the new place's.
        val now = Instant.now()
        val moved = NwsAlerts.pointUrl(35.1, -97.0)
        WarningComplication.publish(app, moved, listOf(warning(now)), now.minusSeconds(60))
        assertEquals(WarningState.Warned, view.state)
    }

    @Test fun whatAnOlderVersionStoredIsNotReadAsClear() {
        WatchSettings.save(app, pin)
        app.getSharedPreferences("nws_point_warning", 0).edit().putLong("requested", System.currentTimeMillis())
            .putString("point", point).putString("event", null).putLong("until", 0).commit()
        assertEquals(WarningState.Unchecked, view.state)
    }

    @Test fun updatesOfOneWarningChangeItWithoutASecondBuzz() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        WatchSettings.save(app, pin)
        val now = Instant.now()
        var t = 60L
        fun answer(vararg rows: Alert) = WarningComplication.publish(app, point, rows.toList(), now.minusSeconds(t--))
        fun message(id: String, action: String, threat: Int = 0, ends: Long = 600) = warning(now).copy(id = id, expires = now.plusSeconds(ends),
            vtec = listOf("/O.$action.KOUN.TO.W.0071.261229T2012Z-261229T2045Z/"), threat = threat)
        fun quiet() = notifications.single().notification.flags and android.app.Notification.FLAG_ONLY_ALERT_ONCE != 0
        answer(message("a", "NEW"))
        assertFalse(quiet())
        answer(message("b", "CON", ends = 1200))
        assertTrue(quiet())
        // It lasts as long as the update says, not as the first message did.
        assertTrue(notifications.single().notification.timeoutAfter > 900_000)
        // Both messages listed while one replaces the other is still one warning.
        answer(message("b", "CON"), message("c", "CON"))
        assertTrue(quiet())
        // A raised damage threat is news, once.
        answer(message("d", "CON", threat = 2))
        assertFalse(quiet())
        answer(message("e", "CON", threat = 1))
        assertTrue(quiet())
        answer(message("f", "CON", threat = 2))
        assertTrue(quiet())
        // Swiped away, an update does not bring it back.
        app.getSystemService(NotificationManager::class.java).cancelAll()
        answer(message("g", "CON", threat = 2))
        assertTrue(notifications.isEmpty())
        // The next warning is another event.
        answer(message("h", "CON", threat = 2), message("i", "NEW").let { it.copy(vtec = listOf(it.vtec[0].replace("0071", "0072"))) })
        assertFalse(quiet())
        // A message that calls it off, or none at all, ends it.
        answer(message("j", "CAN"))
        assertTrue(notifications.isEmpty())
        assertEquals(WarningState.Clear, view.state)
    }

    @Test fun aWarningToldUnderItsMessageIdIsNotToldAgainAfterAnUpdate() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        WatchSettings.save(app, pin)
        app.getSharedPreferences("warning_notifier", 0).edit().putStringSet("seen", setOf("a")).commit()
        val now = Instant.now()
        val a = warning(now).copy(id = "a", vtec = listOf("/O.NEW.KOUN.TO.W.0071.261229T2012Z-261229T2045Z/"))
        WarningComplication.publish(app, point, listOf(a), now.minusSeconds(9))
        WarningComplication.publish(app, point, listOf(a.copy(id = "b")), now.minusSeconds(8))
        assertTrue(notifications.isEmpty())
    }
}
