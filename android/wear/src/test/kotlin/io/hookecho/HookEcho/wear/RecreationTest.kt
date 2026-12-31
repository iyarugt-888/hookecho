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
        WatchSettings.save(c, change(WatchSettings(basemap = Basemap.None, notifyWarnings = false, locationMode = LocationMode.Off, storms = false)))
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
            assertTrue(onNow())
            go("Alerts")
            assertFalse(onNow())
            assertTrue(see("State unavailable"))
            it.rebuild()
            assertTrue("still on the alerts", see("State unavailable"))
            assertFalse(onNow())
            it.back()
            assertTrue("back leads to the dashboard it was opened from", onNow())
            it.back()
            assertFalse(onNow())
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
                assertTrue("a turn over a row does not open it", onNow())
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

    /** What a hand does to a screen with something to select: each turn, and whether it selected. */
    private fun turned(tuning: CrownTuning, vararg turns: Pair<Long, Float>): Pair<List<Float>, Int> {
        val got = mutableListOf<Float>()
        var selected = 0
        CrownTune.now = tuning
        settings { it.copy(crown = tuning) }
        open(null).use { scenario ->
            scenario.onActivity { it.setContent { CrownInput(onSelect = { selected++ }) { px -> got += px } } }
            settle()
            for ((wait, px) in turns) { Thread.sleep(wait); CrownBus.dispatch(px) }
        }
        return got to selected
    }

    @Test fun anOrdinaryTurnMovesAtOnceWhateverItLooksLike() {
        for (wait in listOf(20L, 120L, 420L)) {
            val rock = arrayOf(600L to 40f, wait to -40f, wait to 30f)
            assertEquals("$wait ms", listOf(40f, -40f, 30f) to 0, turned(CrownTuning(), *rock))
        }
        val jitter = arrayOf(600L to 4f, 5L to -1f, 5L to 6f, 600L to 3f)
        assertEquals(listOf(4f, -1f, 6f, 3f) to 0, turned(CrownTuning(), *jitter))
        val (moved, selected) = turned(CrownTuning(gesture = true), 600L to 40f, 60L to -40f, 60L to 30f)
        assertEquals("asked for, it still selects", 1, selected)
        assertTrue(moved.isEmpty())
    }

    @Test fun aCrownFittedToAHandKeepsItsGestureAndNobodyElseGetsIt() {
        val c = ApplicationProvider.getApplicationContext<android.content.Context>()
        fun load(write: android.content.SharedPreferences.Editor.() -> Unit) = c.getSharedPreferences("watch_settings", 0).run {
            edit().clear().apply { write() }.commit()
            WatchSettings.load(c).crown
        }
        assertFalse(load { }.gesture)
        assertFalse("written by an older version that never asked", load { putInt("crownSensitivity", 1).putInt("crownReversal", 1).putBoolean("crownRim", true) }.gesture)
        assertEquals(CrownTuning(reversal = 2, gesture = true), load { putInt("crownReversal", 2) })
        assertEquals(CrownTuning(sensitivity = 0, gesture = true), load { putInt("crownSensitivity", 0) })
        assertEquals("turned off here stays off", CrownTuning(reversal = 2), load { putInt("crownReversal", 2).putBoolean("crownGesture", false) })
    }

    @Test fun everythingTheCrownSelectsATouchReaches() {
        settings { it.copy(site = "KTLX", basemap = Basemap.None) }
        open(null).use { scenario ->
            settle()
            // (No basemap: this harness runs a failed download's state write off the main thread.)
            val map = compose.onNodeWithContentDescription("Radar map", substring = true)
            map.performSemanticsAction(SemanticsActions.OnLongClick)
            settle()
            assertTrue("a touch says so", see("tap to select"))
            tap("Products")
            assertTrue(see("Velocity"))
            assertFalse("no menu under it", see("tap to select"))
            // The way out that needs no swipe, crown or button.
            tap("Previous screen")
            assertFalse(see("Velocity"))
            repeat(3) {
                compose.onNodeWithContentDescription("Settings and layers").performSemanticsAction(SemanticsActions.OnClick)
                settle()
                assertTrue(see("Go to"))
                scenario.back()
                assertFalse("exit $it", see("Go to"))
            }
        }
    }

    @Test fun aRebuiltMapStaysWhereItWasPanned() {
        settings { it.copy(site = "", basemap = Basemap.None) }
        open(null).use { scenario ->
            settle()
            fun where(): String {
                compose.onNodeWithContentDescription("Radar map", substring = true).performSemanticsAction(SemanticsActions.OnLongClick)
                settle()
                val text = compose.onAllNodes(hasText("-", substring = true)).fetchSemanticsNodes()
                    .flatMap { it.config.getOrElse(androidx.compose.ui.semantics.SemanticsProperties.Text) { emptyList() } }
                    .first { Regex("-?[0-9.]+, -?[0-9.]+").matches(it.text) }.text
                scenario.back()
                return text
            }
            val start = where()
            compose.onNodeWithContentDescription("Radar map", substring = true).performTouchInput {
                down(center); moveBy(androidx.compose.ui.geometry.Offset(60f, 40f)); moveBy(androidx.compose.ui.geometry.Offset(60f, 40f)); up()
            }
            settle()
            val panned = where()
            assertNotEquals(start, panned)
            scenario.rebuild()
            assertEquals(panned, where())
        }
    }

    /** The bar's own button: they are the screen's only tabs. */
    private fun place(name: String) = hasClickAction() and SemanticsMatcher.expectValue(androidx.compose.ui.semantics.SemanticsProperties.Role, androidx.compose.ui.semantics.Role.Tab) and
        hasContentDescription(name, substring = true)
    private fun go(name: String) { compose.onNode(place(name)).performSemanticsAction(SemanticsActions.OnClick); settle() }
    private fun at(name: String) = compose.onNode(place(name)).assertIsSelected()
    private fun onNow() = compose.onAllNodes(place("Now") and isSelected()).fetchSemanticsNodes().isNotEmpty()

    @Test fun theFourPlacesAreOneTapFromEachOtherAndTwoFromTheRadar() {
        settings { it.copy(site = "KTLX", basemap = Basemap.None) }
        open(null).use { scenario ->
            settle()
            for (to in listOf("Now", "Alerts", "Tools")) {
                compose.onNodeWithContentDescription("Settings and layers").performSemanticsAction(SemanticsActions.OnClick)
                settle()
                go(to)
                at(to)
                for (next in listOf("Now", "Alerts", "Tools")) { go(next); at(next) }
                go("Radar")
                compose.onNodeWithContentDescription("Radar map", substring = true).assertExists()
                assertTrue("back at the root, whatever was walked", compose.onAllNodes(place("Now")).fetchSemanticsNodes().isEmpty())
            }
            // What the dashboard used to list is under Tools. A row that led nowhere would leave Back with Tools to close.
            compose.onNodeWithContentDescription("Settings and layers").performSemanticsAction(SemanticsActions.OnClick)
            settle()
            go("Tools")
            for (row in listOf("Today", "Cell trends", "Forecasts", "Models on watch", "Environment", "Phone analysis",
                "Observations", "Flood gauges", "Saved places", "Archive")) {
                tap(row)
                scenario.back()
                assertTrue("back from $row", compose.onAllNodes(hasScrollToIndexAction()).fetchSemanticsNodes().isNotEmpty())
                compose.onAllNodes(hasScrollToIndexAction())[0].performScrollToIndex(0)
                settle()
                at("Tools")
            }
            tap("Map layers")
            assertTrue(compose.onAllNodes(place("Tools")).fetchSemanticsNodes().isEmpty())
            scenario.back()
            compose.onNodeWithContentDescription("Radar map", substring = true).assertExists()
        }
    }

    @Test fun theSavedStartScreenAndTheLinksOpenWhatTheyAlwaysDid() {
        settings { it.copy(site = "KTLX", basemap = Basemap.None) }
        open(null).use { settle(); compose.onNodeWithContentDescription("Radar map", substring = true).assertExists() }
        open("dashboard").use { settle(); at("Now") }
        open("alerts").use { settle(); at("Alerts") }
        settings { it.copy(site = "KTLX", dashboard = true, basemap = Basemap.None) }
        open(null).use { settle(); at("Now"); it.back(); compose.onNodeWithContentDescription("Radar map", substring = true).assertExists() }
        open("radar").use { settle(); compose.onNodeWithContentDescription("Radar map", substring = true).assertExists() }
        settings { it.copy(site = "KTLX", todayLaunch = true, basemap = Basemap.None) }
        open(null).use { settle(); assertTrue(see("Today")); compose.onNode(place("Now")).assertExists().assertIsNotSelected() }
    }

    private val warning = Alert(event = "Tornado Warning", headline = "", severity = "Extreme", urgency = "Immediate", area = "Oklahoma, OK",
        expires = java.time.Instant.parse("2026-12-24T21:00:00Z"), description = "", instruction = "", id = "a")

    @Test fun aWarningHereComesBeforeEverythingAndTheSavedOrderStays() {
        val now = java.time.Instant.parse("2026-12-24T20:00:00Z")
        val site = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        // The card for alerts is hidden, and still it shows.
        val kept = WatchSettings(cards = listOf(DashCard.Phone, DashCard.Now), storms = false)
        var alerts by mutableStateOf(WatchAlerts(here = listOf(warning), area = listOf(warning), hereAt = now, areaAt = now))
        var here by mutableStateOf<DoubleArray?>(doubleArrayOf(35.4, -97.5))
        settings { it }
        open(null).use { scenario ->
            scenario.onActivity { it.setContent { Dashboard(site, alerts, null, now, {}, {}, settings = kept, here = here, phone = "KTLX · now") } }
            settle()
            fun top(text: String) = compose.onAllNodesWithText(text, substring = true)[0].getUnclippedBoundsInRoot().top
            assertTrue(see("at your location"))
            assertTrue(top("Tornado Warning") < top("Phone link"))
            compose.onNode(place("Alerts, 1 at your location")).assertExists()
            alerts = WatchAlerts(hereAt = now, areaAt = now)
            settle()
            assertFalse(see("Tornado Warning"))
            assertEquals(listOf(DashCard.Phone, DashCard.Now), kept.cards)
        }
    }

    @Test fun withNoLocationNothingSaysItIsClearHere() {
        val now = java.time.Instant.parse("2026-12-24T20:00:00Z")
        settings { it }
        open(null).use { scenario ->
            scenario.onActivity { it.setContent {
                Dashboard(Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278), WatchAlerts(area = listOf(warning), areaAt = now), null, now, {}, {},
                    settings = WatchSettings(cards = listOf(DashCard.Alerts), storms = false), here = null)
            } }
            settle()
            assertTrue(see("1 in OK, your location is not known"))
            compose.onNode(place("your location not checked")).assertExists()
            assertFalse(see("none at your location"))
        }
    }

    @Test fun theArchiveIsSetByTouchAlone() {
        settings { it }
        var loaded: java.time.Instant? = null
        val now = java.time.Instant.parse("2026-12-24T20:00:00Z")
        open(null).use { scenario ->
            scenario.onActivity { it.setContent { ArchiveScreen(null, { t -> loaded = t }, {}, {}, java.time.ZoneOffset.UTC, now) } }
            settle()
            fun press(name: String) { compose.onNodeWithContentDescription(name).performSemanticsAction(SemanticsActions.OnClick); settle() }
            press("Earlier day")
            press("hour 7")
            press("Earlier hour")
            tap("Load")
            assertEquals(java.time.Instant.parse("2026-12-23T18:00:00Z"), loaded)
        }
    }

    @Test fun calibrationIsTriedFirstAndLeavingPutsItBack() {
        settings { it }
        open(null).use { scenario ->
            var kept = WatchSettings()
            var shown by mutableStateOf(true)
            scenario.onActivity { it.setContent { if (shown) CrownLab(kept, { s -> kept = s }) {} } }
            settle()
            tap("Rock to select")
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
