package io.hookecho.HookEcho.wear

import android.content.Intent
import android.os.Looper
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The real map, left open behind the watch face for an hour: who it still tries to reach. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w228dp-h228dp-round-watch-xhdpi", shadows = [NoRaster::class])
class MapOffscreenTest {
    @get:Rule val compose = createEmptyComposeRule()

    @Test fun onlyTheWarningsAreAskedForBehindADarkScreen() {
        val c = ApplicationProvider.getApplicationContext<android.content.Context>()
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(c,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        compose.mainClock.autoAdvance = false
        // (No basemap: this harness runs a failed tile's state write off the main thread.)
        WatchSettings.save(c, WatchSettings(basemap = Basemap.None, notifyWarnings = false, locationMode = LocationMode.Off, storms = true, site = "KTLX"))
        val asked = CopyOnWriteArrayList<String>()
        // A proxy that notes the host and hangs up.
        ServerSocket(0, 50, InetAddress.getLoopbackAddress()).use { server ->
            Thread { runCatching { while (true) server.accept().use { s -> asked += s.getInputStream().bufferedReader().readLine().orEmpty().split(" ").getOrElse(1) { "" }.substringBefore(":4") } } }
                .apply { isDaemon = true; start() }
            for (scheme in listOf("http", "https")) {
                System.setProperty("$scheme.proxyHost", "127.0.0.1")
                System.setProperty("$scheme.proxyPort", "${server.localPort}")
            }
            fun pass(minutes: Int) = repeat(minutes * 4) {
                compose.mainClock.advanceTimeBy(15_000)
                shadowOf(Looper.getMainLooper()).idle()
                Thread.sleep(25)
            }
            ActivityScenario.launch<MapActivity>(Intent(c, MapActivity::class.java)).use {
                pass(3)
                assertTrue("the radar is asked for while it is shown: $asked", asked.any { "unidata" in it })
                it.moveToState(Lifecycle.State.CREATED)
                pass(2)
                asked.clear()
                pass(60)
                val hosts = asked.groupingBy { it }.eachCount()
                println("OFFSCREEN hour: $hosts")
                // Unanswered, they are asked for again each minute: the hour's worth, not one that was due.
                assertTrue("warnings still are: $hosts", hosts.filterKeys { "weather.gov" in it }.values.sum() >= 50)
                assertEquals(emptyList<String>(), hosts.keys.filter { "weather.gov" !in it })
                it.moveToState(Lifecycle.State.RESUMED)
                asked.clear()
                pass(1)
                assertTrue("the radar at once when it is back: $asked", asked.any { "unidata" in it })
            }
        }
    }
}
