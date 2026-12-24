package io.hookecho.HookEcho.wear

import android.content.Intent
import android.os.Looper
import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import kotlin.math.cos
import kotlin.math.sin

/** The raster is a library built for the watch's processor; these screens never draw a scan. */
@Implements(LiteRaster::class, callThroughByDefault = false)
class NoRaster {
    @Implementation fun __constructor__() {}

    companion object {
        @JvmStatic @Implementation fun __staticInitializer__() {}
    }
}

/** The real activity, built, rebuilt from its saved state and used again. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w228dp-h228dp-round-watch-xhdpi", shadows = [NoRaster::class])
class RecreationTest {
    @get:Rule val compose = createEmptyComposeRule()

    @org.junit.Before fun offline() {
        // Nothing scheduled here is run, and nothing answers the network.
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(
            ApplicationProvider.getApplicationContext(),
            androidx.work.Configuration.Builder().setExecutor {}.build(),
        )
        for (scheme in listOf("http", "https")) {
            System.setProperty("$scheme.proxyHost", "127.0.0.1")
            System.setProperty("$scheme.proxyPort", "9")
        }
    }

    private fun open(screen: String?) = ActivityScenario.launch<MapActivity>(
        Intent(ApplicationProvider.getApplicationContext(), MapActivity::class.java).apply {
            screen?.let { putExtra(MapActivity.EXTRA_SCREEN, it) }
        },
    )

    private fun settings(change: (WatchSettings) -> WatchSettings) {
        val c = ApplicationProvider.getApplicationContext<android.content.Context>()
        WatchSettings.save(c, change(WatchSettings(notifyWarnings = false, locationMode = LocationMode.Off, storms = false)))
    }

    private fun settle() {
        compose.mainClock.advanceTimeBy(600)
        // Bounded: a screen that keeps asking for frames would keep idle() busy for good.
        val main = shadowOf(Looper.getMainLooper())
        repeat(300) { if (!main.isIdle) main.runOneTask() }
        compose.mainClock.advanceTimeBy(600)
    }
    private fun see(text: String) = compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    private fun tap(text: String) {
        // By index: with the clock held, scrolling "until it is seen" would never end.
        val row = hasText(text, substring = true) and hasClickAction()
        for (i in 0 until 20) {
            if (compose.onAllNodes(row).fetchSemanticsNodes().isNotEmpty()) break
            compose.onAllNodes(hasScrollToIndexAction())[0].performScrollToIndex(i)
            settle()
        }
        compose.onAllNodes(row)[0].performSemanticsAction(SemanticsActions.OnClick)
        settle()
    }
    private fun ActivityScenario<MapActivity>.back() {
        onActivity { it.onBackPressedDispatcher.onBackPressed() }
        settle()
    }
    private fun ActivityScenario<MapActivity>.rebuild() { recreate(); settle() }

    @org.junit.Before fun manual() { compose.mainClock.autoAdvance = false }
    @org.junit.After fun reset() { CrownTune.now = CrownTuning() }

    @Test fun aRebuiltActivityKeepsTheNestedRouteAndTheWayBack() {
        settings { it.copy(dashboard = true) }
        open(null).use {
            settle()
            assertTrue(see("Phone link"))
            tap("NWS alerts")
            assertFalse(see("Phone link"))
            assertTrue(see("State unavailable"))
            it.rebuild()
            assertTrue("still on the alerts", see("State unavailable"))
            assertFalse(see("Phone link"))
            it.back()
            assertTrue("back leads to the dashboard it was opened from", see("Phone link"))
            it.back()
            assertFalse(see("Phone link"))
        }
    }

    @Test fun aRebuiltActivityDoesNotFollowItsFirstLaunchAgain() {
        settings { it }
        open("tiles").use {
            settle()
            assertTrue(see("Watch tiles"))
            it.back()
            assertFalse(see("Watch tiles"))
            it.rebuild()
            assertFalse("the map stays up", see("Watch tiles"))
        }
    }

    @Test fun theCrownAndTheRimReachTheSameHandler() {
        settings { it.copy(dashboard = true, crown = CrownTuning(rim = true)) }
        open(null).use { scenario ->
            settle()
            val got = mutableListOf<Float>()
            val h: (Float) -> Unit = { got += it }
            CrownBus.push(h)
            try {
                scenario.onActivity { a ->
                    a.dispatchGenericMotionEvent(rotary(-1f))
                    val crown = got.sum()
                    assertTrue("clockwise is positive: $crown", crown > 0)
                    got.clear()
                    val size = a.window.decorView.width
                    // A quarter turn along the right-hand rim, over the dashboard's rows.
                    fun at(i: Int) = Pair((size / 2 + cos(-0.8 + i * 0.08) * size * 0.46).toFloat(), (size / 2 + sin(-0.8 + i * 0.08) * size * 0.46).toFloat())
                    val t = SystemClock.uptimeMillis()
                    fun touch(action: Int, i: Int) = MotionEvent.obtain(t, t + i * 16L, action, at(i).first, at(i).second, 0).also(a::dispatchTouchEvent)
                    touch(MotionEvent.ACTION_DOWN, 0)
                    for (i in 1..20) touch(MotionEvent.ACTION_MOVE, i)
                    touch(MotionEvent.ACTION_UP, 20)
                    assertEquals(1.6 * RimCrown.PX_PER_RADIAN, got.sum().toDouble(), 3.0)
                }
                settle()
                assertTrue("a turn over a row does not open it", see("Phone link"))
                // Off, the same touch is the screen's.
                CrownTune.now = CrownTuning()
                got.clear()
                scenario.onActivity { a ->
                    val t = SystemClock.uptimeMillis()
                    val size = a.window.decorView.width
                    for (i in 0..20) {
                        val angle = -0.8 + i * 0.08
                        a.dispatchTouchEvent(MotionEvent.obtain(t, t + i * 16L, if (i == 0) MotionEvent.ACTION_DOWN else MotionEvent.ACTION_MOVE,
                            (size / 2 + cos(angle) * size * 0.46).toFloat(), (size / 2 + sin(angle) * size * 0.46).toFloat(), 0))
                    }
                }
                assertEquals(0f, got.sum(), 0f)
            } finally {
                CrownBus.remove(h)
            }
        }
    }

    private fun rotary(detents: Float): MotionEvent {
        val coords = arrayOf(MotionEvent.PointerCoords().apply { setAxisValue(MotionEvent.AXIS_SCROLL, detents) })
        val props = arrayOf(MotionEvent.PointerProperties().apply { id = 0 })
        val t = SystemClock.uptimeMillis()
        return MotionEvent.obtain(t, t, MotionEvent.ACTION_SCROLL, 1, props, coords, 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_ROTARY_ENCODER, 0)
    }

    @Test fun calibrationIsTriedFirstAndLeavingPutsItBack() {
        settings { it }
        open(null).use { scenario ->
            var kept = WatchSettings()
            var shown by mutableStateOf(true)
            scenario.onActivity { it.setContent { if (shown) CrownLab(kept, { s -> kept = s }) {} } }
            settle()
            tap("Reversal time")
            assertEquals("tried at once", 2, CrownTune.now.reversal)
            assertEquals("and not kept", CrownTuning(), kept.crown)
            tap("Undo")
            assertEquals(CrownTuning(), CrownTune.now)
            tap("Sensitivity")
            assertEquals(2, CrownTune.now.sensitivity)
            shown = false
            settle()
            assertEquals("left without keeping", CrownTuning(), CrownTune.now)
            shown = true
            settle()
            tap("Vibration")
            tap("Keep")
            assertEquals(CrownHaptics.Strong, kept.crown.haptics)
            WatchSettings.save(ApplicationProvider.getApplicationContext(), kept)
            assertEquals(kept.crown, WatchSettings.load(ApplicationProvider.getApplicationContext()).crown)
        }
    }
}
