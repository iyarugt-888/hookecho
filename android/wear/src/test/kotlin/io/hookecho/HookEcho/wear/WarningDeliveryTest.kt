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
}
