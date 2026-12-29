package io.hookecho.HookEcho.wear

import android.Manifest
import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import java.time.Instant
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The phone's own detections buzz only for someone who asked, and never pass for an NWS warning. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RelayConsentTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val nm get() = app.getSystemService(NotificationManager::class.java)
    private val prefs get() = app.getSharedPreferences("watch_settings", Context.MODE_PRIVATE)
    private val now = Instant.now()
    private val pin = WatchSettings(locationMode = LocationMode.Manual, homeLat = 35.0, homeLon = -97.0)
    private val mark = RelayMark(RelayKind.Tornado, 35.05, -97.05, "Likely tornado signature", "score 0.82", 1)
    private fun relay(ageMin: Long = 2, live: Boolean? = true, m: RelayMark = mark) =
        Relayed("KTLX", now.minusSeconds(ageMin * 60), 0.5, now, listOf(m), phoneLive = live)
    private fun allow() = shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
    private fun buzzes() = nm.activeNotifications.filter { it.id == RelayAlarm.ID }.map { it.notification }

    @Test fun aFreshInstallDoesNotBuzz() {
        allow()
        assertFalse(WatchSettings.load(app).notifyRelay)
        WatchSettings.save(app, pin.copy(notifyRelay = WatchSettings.load(app).notifyRelay))
        RelayAlarm.check(app, relay(), now)
        assertTrue(buzzes().isEmpty())
    }

    @Test fun anUpgradeDropsTheOldDefaultAndKeepsARealChoice() {
        // What every older version wrote whenever any setting was saved.
        prefs.edit().putBoolean("notifyRelay", true).commit()
        assertFalse(WatchSettings.load(app).notifyRelay)
        // Saving something else does not turn it into a choice.
        WatchSettings.save(app, WatchSettings.load(app).copy(loop = false))
        assertFalse(WatchSettings.load(app).notifyRelay)
        // An older version put back afterwards stays quiet too.
        assertFalse(prefs.getBoolean("notifyRelay", true))

        prefs.edit().clear().putBoolean("notifyRelay", false).commit()
        assertFalse(WatchSettings.load(app).notifyRelay)

        WatchSettings.save(app, WatchSettings.load(app).copy(notifyRelay = true))
        assertTrue(WatchSettings.load(app).notifyRelay)
        WatchSettings.save(app, WatchSettings.load(app).copy(loop = true))
        assertTrue(WatchSettings.load(app).notifyRelay)
        // Switched off on an older version, which knows only its own key.
        prefs.edit().putBoolean("notifyRelay", false).commit()
        assertFalse(WatchSettings.load(app).notifyRelay)
    }

    @Test fun anOptedInBuzzNamesItsScanAndItsDoubtAndRanksBelowNws() {
        allow()
        WatchSettings.save(app, pin.copy(notifyRelay = true))
        RelayAlarm.check(app, relay(), now)
        val n = buzzes().single()
        assertTrue(n.extras.getString(Notification.EXTRA_TITLE)!!.startsWith("Experimental · Likely tornado signature"))
        val text = n.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString()
        assertTrue(text, text.contains("KTLX scan ${WatchTime.time(now.minusSeconds(120))}, 2 min old when sent"))
        assertTrue(text, text.contains("Not an NWS warning"))
        assertNotEquals(Notification.CATEGORY_ALARM, n.category)
        assertTrue(n.timeoutAfter in 1L..1_800_000L)
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, nm.getNotificationChannel(n.channelId).importance)
        // The same detection again, and the next volume, are the same episode.
        nm.cancel(RelayAlarm.ID)
        RelayAlarm.check(app, relay(), now.plusSeconds(1))
        RelayAlarm.check(app, relay(ageMin = 0), now.plusSeconds(300))
        assertTrue(buzzes().isEmpty())
    }

    @Test fun oldArchivedAndUnaskedDetectionsStayQuiet() {
        allow()
        for ((settings, r) in listOf(
            pin.copy(notifyRelay = true) to relay(ageMin = 16),
            pin.copy(notifyRelay = true) to relay(live = false),
            pin.copy(notifyRelay = true) to relay().copy(volumeTime = null),
            pin.copy(notifyRelay = true, relay = false) to relay(),
            pin to relay(),
        )) {
            WatchSettings.save(app, settings)
            RelayAlarm.check(app, r, now)
            assertTrue("$r", buzzes().isEmpty())
        }
    }

    @Test fun aRefusedPermissionIsNotCountedAsTold() {
        shadowOf(app).denyPermissions(Manifest.permission.POST_NOTIFICATIONS)
        WatchSettings.save(app, pin.copy(notifyRelay = true))
        RelayAlarm.check(app, relay(), now)
        assertTrue(buzzes().isEmpty())
        allow()
        shadowOf(nm).setNotificationsEnabled(false)
        RelayAlarm.check(app, relay(), now)
        shadowOf(nm).setNotificationsEnabled(true)
        nm.cancelAll()
        RelayAlarm.check(app, relay(), now)
        assertEquals(1, buzzes().size)
    }

    @Test fun anOfficialWarningIsToldWhateverTheExperimentalSwitchSays() {
        allow()
        val warning = Alert("w", "Tornado Warning", "", "Extreme", "Immediate", "Test", now.plusSeconds(1200), "", "")
        fun official() = nm.activeNotifications.filter { it.id != RelayAlarm.ID }
        for ((i, on) in listOf(false, true).withIndex()) {
            WatchSettings.save(app, pin.copy(notifyRelay = on))
            RelayAlarm.check(app, relay(), now)
            WarningComplication.publish(app, NwsAlerts.pointUrl(35.0, -97.0), listOf(warning.copy(id = "w$i")), now.minusSeconds(9L - i))
            assertEquals(1, official().size)
            assertEquals(NotificationManager.IMPORTANCE_HIGH, nm.getNotificationChannel(official().single().notification.channelId).importance)
            assertEquals(if (on) 1 else 0, buzzes().size)
        }
        // A worse detection while the warning stands: both are there, and the text defers to the NWS.
        RelayAlarm.check(app, relay(m = mark.copy(tier = 3)), now)
        assertEquals(1, official().size)
        assertTrue(buzzes().single().extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString()
            .startsWith("NWS Tornado Warning in force here."))
    }

    @Test fun theTileLineCarriesItsRadarAndScanTime() {
        val r = relay()
        assertEquals("Experimental · KTLX ${WatchTime.time(r.volumeTime!!)}\nLikely tornado signature 7 km NW", relayTile(r, mark, 35.0, -97.0))
        assertNull(relayTile(r.copy(volumeTime = null), mark, 35.0, -97.0))
    }
}
