package io.hookecho.HookEcho.wear

import android.content.Intent
import android.os.Looper
import androidx.activity.compose.setContent
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Composable
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** What a screen left behind the watch face still does: nothing by the clock. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w228dp-h228dp-round-watch-xhdpi", shadows = [NoRaster::class])
class OnScreenTest {
    @get:Rule val compose = createEmptyComposeRule()

    @org.junit.Before fun offline() {
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(
            ApplicationProvider.getApplicationContext(), androidx.work.Configuration.Builder().setExecutor {}.build())
        for (scheme in listOf("http", "https")) {
            System.setProperty("$scheme.proxyHost", "127.0.0.1")
            System.setProperty("$scheme.proxyPort", "9")
        }
        // Effects wait by this clock.
        compose.mainClock.autoAdvance = false
    }

    private fun open(content: @Composable () -> Unit) =
        ActivityScenario.launch<MapActivity>(Intent(ApplicationProvider.getApplicationContext(), MapActivity::class.java)).onActivity { it.setContent { content() } }

    private fun pass(seconds: Long) = repeat(seconds.toInt()) {
        compose.mainClock.advanceTimeBy(1000)
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test fun aLoopRestsBehindADarkScreenAndRunsAtOnceWhenItIsBack() {
        var turns = 0
        open {
            val screen = screenLifecycle()
            LaunchedEffect(screen) { while (true) { screen.shownDelay(60_000); turns++ } }
        }.use {
            pass(130)
            assertEquals(2, turns)
            it.moveToState(Lifecycle.State.CREATED)
            pass(3600)
            assertEquals("an hour behind the watch face", 2, turns)
            it.moveToState(Lifecycle.State.RESUMED)
            pass(1)
            assertEquals("due once, not sixty times", 3, turns)
            pass(60)
            assertEquals(4, turns)
        }
    }

    @Test fun noTimerIsLeftRunningByTheScreensThatCount() {
        val c = ApplicationProvider.getApplicationContext<android.content.Context>()
        val screens = mapOf<String, @Composable () -> Unit>(
            "software updates" to { rememberUpdateUi(c) },
            "models" to { ModelWorkspace(null, ModelView(35.33, -97.60, "Home"), emptyList(), WatchSettings(), {}, {}) },
        )
        for ((name, content) in screens) open(content).use {
            pass(5)
            it.moveToState(Lifecycle.State.CREATED)
            // What was on its way ends.
            pass(60)
            var writes = 0
            val watching = Snapshot.registerGlobalWriteObserver { writes++ }
            pass(1200)
            watching.dispose()
            assertEquals("$name wrote state behind the watch face", 0, writes)
        }
    }
}
