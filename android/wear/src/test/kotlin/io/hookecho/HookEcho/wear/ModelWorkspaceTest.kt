package io.hookecho.HookEcho.wear

import android.content.Context
import android.content.Intent
import android.os.Looper
import androidx.activity.compose.setContent
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The model workspace used on the smallest round screen over recorded NOMADS answers. No phone is there to ask. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w192dp-h192dp-round-watch-xhdpi", shadows = [NoRaster::class])
class ModelWorkspaceTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val tmp = TemporaryFolder()
    private val c get() = ApplicationProvider.getApplicationContext<Context>()
    private val settings = WatchSettings(basemap = Basemap.None, notifyWarnings = false, locationMode = LocationMode.Off, storms = false, fahrenheit = false)

    @org.junit.Before fun quiet() {
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(c,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        for (scheme in listOf("http", "https")) {
            System.setProperty("$scheme.proxyHost", "127.0.0.1")
            System.setProperty("$scheme.proxyPort", "9")
        }
        compose.mainClock.autoAdvance = false
        WatchSettings.save(c, settings)
    }

    private fun settle() {
        compose.mainClock.advanceTimeBy(400)
        val main = shadowOf(Looper.getMainLooper())
        repeat(300) { if (!main.isIdle) main.runOneTask() }
        compose.mainClock.advanceTimeBy(400)
    }
    private fun texts() = compose.onAllNodes(SemanticsMatcher("any") { true }).fetchSemanticsNodes().flatMap { n ->
        n.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } + n.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()
    }
    private fun see(text: String) = texts().any { text in it }
    private fun until(text: String) {
        repeat(400) { if (see(text)) return; settle(); Thread.sleep(10) }
        fail("$text never came: ${texts()}")
    }
    private fun tap(text: String) {
        val row = (hasText(text, substring = true) or hasContentDescription(text)) and hasClickAction()
        for (i in 0 until 24) {
            if (compose.onAllNodes(row).fetchSemanticsNodes().isNotEmpty()) break
            compose.onAllNodes(hasScrollToIndexAction())[0].performScrollToIndex(i)
            settle()
        }
        compose.onAllNodes(row)[0].performSemanticsAction(SemanticsActions.OnClick)
        settle()
    }
    /** The hour the chart is at: "f06". */
    private fun hour() = texts().firstNotNullOf { Regex("""f(\d\d)$""").find(it)?.groupValues?.get(1)?.toInt() }
    private fun open(screen: String? = null) = ActivityScenario.launch<MapActivity>(
        Intent(c, MapActivity::class.java).apply { screen?.let { putExtra(MapActivity.EXTRA_SCREEN, it) } })

    @Test fun aRunIsReadPinnedComparedAndReadAgainOffline() {
        val s = Recorded.Server(Recorded.NEW)
        var radar = 0
        var visit = 0
        fun ActivityScenario<MapActivity>.show() {
            onActivity { a ->
                val n = ++visit
                a.setContent {
                    androidx.compose.runtime.key(n) {
                        HookTheme { ModelWorkspace(null, ModelView(35.33, -97.60, "Oklahoma City", lead = 24),
                            listOf("Oklahoma City" to doubleArrayOf(35.33, -97.60)), settings, { radar++ }, {}, s.runs(tmp.root)) }
                    }
                }
            }
            settle()
        }
        open().use { app ->
            app.show()
            tap("Oklahoma City · Temp")
            until("Run 18Z")
            assertEquals("opens at the hour chosen", 24, hour())
            // The crown and a finger do the same thing.
            CrownTune.now = CrownTuning(sensitivity = 1)
            app.onActivity { CrownBus.dispatch(CHART_STEP_PX * 2 / CrownTune.now.gain + 1f) }
            settle()
            assertEquals(26, hour())
            tap("Earlier hour")
            assertEquals(25, hour())
            tap("Later hour")
            assertEquals(26, hour())

            // Pinned; then a newer run comes out. The latest moves, the pin does not.
            tap("More"); tap("Compare with a run"); until("22Z 26 Dec")
            tap("Back")
            s.now += 7200
            app.show()
            tap("Oklahoma City · Temp")
            until("Run 00Z")
            tap("More"); tap("Compare with a run"); until("22Z 26 Dec"); tap("18Z 26 Dec")
            until("vs 18Z"); until("Run 00Z")
            assertEquals(Recorded.OLD, ModelShelf.last(c)!!.pinRun)
            assertEquals("latest, not a fixed run", 0, ModelShelf.last(c)!!.run)
            tap("More"); tap("Biggest change")
            val runs = s.runs(tmp.root)
            val key = Recorded.okc.copy(run = Recorded.NEW)
            val top = (RunChange.of(runs.saved(key)!!, runs.saved(Recorded.okc)!!) as RunChange.Yes).biggest!!
            assertEquals((top.at - key.run) / 3600, hour().toLong())
            assertTrue("${texts()}", see("%.1f°C".format(kotlin.math.abs(top.change!!))))

            // A rebuilt activity's composition: the same run, pin and hour.
            tap("More"); tap("Save as favorite"); tap("Save")
            assertEquals("Oklahoma City · Temp", ModelShelf.favorites(c).single().name)
            assertEquals(Recorded.OLD, ModelShelf.favorites(c).single().pinRun)

            // No network and no phone: the last complete charts, with their age.
            s.down = true
            s.now += 3600
            app.show()
            tap("Oklahoma City · Temp")
            until("No connection · read")
            assertTrue(see("vs 18Z") && see("°C"))
            tap("More"); tap("Refresh")
            until("No connection · read")
            s.down = false
            tap("More"); tap("Refresh")
            until("Run 00Z")

            tap("More"); tap("Radar")
            assertEquals(1, radar)
        }
    }

    @Test fun theWorkspaceComesBackWithTheActivity() {
        WatchSettings.save(c, settings.copy(dashboard = true))
        ModelShelf.last(c, ModelView(35.33, -97.60, "Oklahoma City", field = PointField.Wind))
        open().use { app ->
            settle()
            tap("Tools"); tap("Models on watch")
            assertTrue("${texts()}", see("Models on this watch"))
            tap("Oklahoma City · Wind")
            until("No connection")
            app.recreate()
            settle()
            until("HRRR · Wind")
            tap("More"); tap("Radar")
            assertFalse(see("Wind"))
        }
    }
}
