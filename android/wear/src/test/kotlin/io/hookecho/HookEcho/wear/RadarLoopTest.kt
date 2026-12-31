package io.hookecho.HookEcho.wear

import android.content.Intent
import android.graphics.Bitmap
import android.os.Looper
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import java.time.Instant
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements

/** The bucket: scans every five minutes, answering, slow, refusing or handing out junk as told. */
@Implements(Level3::class)
class FakeBucket {
    @Implementation fun latestKeys(site: String, code: String, frames: Int, now: Instant): List<String> {
        listed += "$site/$code"
        if (!online) return emptyList()
        return (frames - 1 downTo 0).map { "${Level3.bucketSite(site)}_${code}_" + STAMP.format(newest.minusSeconds(it * 300L)) }
    }
    @Implementation fun fetch(key: String): ByteArray? {
        asked += key
        if (slow > 0) Thread.sleep(slow)
        return if (!online || down(key)) null else if (junk(key)) byteArrayOf(0) else byteArrayOf(1, 2, 3)
    }

    companion object {
        private val STAMP = java.time.format.DateTimeFormatter.ofPattern("yyyy_MM_dd_HH_mm_ss").withZone(java.time.ZoneOffset.UTC)
        val listed = CopyOnWriteArrayList<String>()
        val asked = CopyOnWriteArrayList<String>()
        @Volatile var newest: Instant = Instant.EPOCH
        @Volatile var online = true
        @Volatile var slow = 0L
        @Volatile var down: (String) -> Boolean = { false }
        @Volatile var junk: (String) -> Boolean = { false }
        fun reset() {
            listed.clear(); asked.clear()
            newest = Instant.now().minusSeconds(120); online = true; slow = 0; down = { false }; junk = { false }
        }
    }
}

/** Stands in for the native raster: what it was given and which views it drew. */
@Implements(LiteRaster::class, callThroughByDefault = false)
class FakeRaster {
    private val frames = ArrayList<ByteArray>()
    private var w = 0
    private var h = 0
    @Implementation fun __constructor__() {}
    @Implementation fun setProduct(product: Product) {}
    @Implementation fun setView(site: Site, view: View, w: Int, h: Int) { this.w = w; this.h = h; drawn += site.id to view }
    @Implementation fun getWidth() = w
    @Implementation fun getHeight() = h
    @Implementation fun addFrame(bytes: ByteArray): Boolean { decoded.incrementAndGet(); return (bytes[0].toInt() != 0).also { if (it) frames += bytes } }
    @Implementation fun getFrameCount() = frames.size
    @Implementation fun clear() = frames.clear()
    @Implementation fun render(idx: Int): Bitmap? = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
    @Implementation fun elevation(idx: Int): Float? = .5f
    @Implementation fun legend(n: Int) = IntArray(n)
    @Implementation fun reading(idx: Int, x: Int, y: Int) = -12.5f
    @Implementation fun close() {}

    companion object {
        val drawn = CopyOnWriteArrayList<Pair<String, View>>()
        val decoded = AtomicInteger()
        @JvmStatic @Implementation fun __staticInitializer__() {}
    }
}

/** The loop through what a watch meets: a bad link, a slow one, a change of radar half way, a turning crown. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w228dp-h228dp-round-watch-xhdpi", shadows = [FakeRaster::class, FakeBucket::class])
class RadarLoopTest {
    @get:Rule val compose = createEmptyComposeRule()
    private val tlx = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
    private val inx = Site("KINX", "Tulsa", "OK", 36.175, -95.564)
    private val view = View(35.333, -97.278, 8.0)

    @Before fun start() {
        FakeBucket.reset()
        FakeRaster.drawn.clear()
        FakeRaster.decoded.set(0)
        compose.mainClock.autoAdvance = false
    }
    @After fun stop() = FakeBucket.reset()

    @Test fun anOvertakenLoadGivesUpItsPlaceInTheQueue() = Radar().use { r ->
        FakeBucket.slow = 100
        val old = Thread { r.load(tlx, Product.Reflectivity, 12) }.apply { start() }
        while (FakeBucket.asked.size < 4) Thread.sleep(5)
        r.load(inx, Product.Reflectivity, 3)
        old.join()
        // One it started with, then at most the three in flight and none after.
        val stale = FakeBucket.asked.count { it.startsWith("TLX") }
        assertTrue("$stale scans of the radar that was left", stale <= 7)
        assertEquals(3, r.render(view, 100, 100)!!.frames.size)
        assertEquals("KINX", r.render(view, 100, 100)!!.site.id)
        assertNull(r.renderMatching(tlx, Product.Reflectivity, 0, null, view, 100, 100, 1))
    }

    @Test fun aScanThatCannotBeReadIsFetchedAgainButNotForEver() = Radar().use { r ->
        FakeBucket.junk = { it == FakeBucket.asked.first() }
        r.load(tlx, Product.Reflectivity, 4)
        assertEquals("the rest still play", 3, r.render(view, 100, 100)!!.frames.size)
        FakeBucket.junk = { false }
        r.load(tlx, Product.Reflectivity, 4)
        assertEquals(4, r.render(view, 100, 100)!!.frames.size)
        // One the radar itself wrote badly is asked for twice, and then left.
        FakeBucket.reset()
        FakeBucket.junk = { true }
        repeat(6) { r.load(inx, Product.Reflectivity, 1); r.render(view, 100, 100) }
        assertEquals(2, FakeBucket.asked.size)
    }

    @Test fun everyProductAndTiltLoadsItsOwnScansAndPanningCostsNothing() = Radar().use { r ->
        for (p in Product.entries) for (tilt in 0 until p.tilts) {
            assertTrue(r.load(tlx, p, 3, tilt))
            val l = r.renderMatching(tlx, p, tilt, null, view, 100, 100, 2)!!
            assertEquals("$p $tilt", listOf(p, 3), listOf(l.product, l.frames.size))
            assertTrue("$p $tilt", FakeBucket.asked.takeLast(3).all { "_${p.codeAt(tilt)}_" in it })
            val cost = FakeBucket.asked.size to FakeRaster.decoded.get()
            repeat(5) { r.render(view.copy(zoom = 6.0 + it), 100, 100) }
            assertEquals(cost, FakeBucket.asked.size to FakeRaster.decoded.get())
        }
        // The product just left comes back at once, and with no link at all.
        FakeBucket.online = false
        val asked = FakeBucket.asked.size
        r.load(tlx, Product.RainHour, 3)
        assertEquals(3, r.renderMatching(tlx, Product.RainHour, 0, null, view, 100, 100, 1)!!.frames.size)
        assertTrue("and says it is held, not live", r.retained)
        assertEquals(asked, FakeBucket.asked.size)
    }

    private fun map(settings: WatchSettings = WatchSettings(loop = false), block: (ActivityScenario<MapActivity>) -> Unit) {
        val c = ApplicationProvider.getApplicationContext<android.content.Context>()
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(c,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        for (scheme in listOf("http", "https")) { System.setProperty("$scheme.proxyHost", "127.0.0.1"); System.setProperty("$scheme.proxyPort", "9") }
        // (No basemap: this harness runs a failed tile's state write off the main thread.)
        WatchSettings.save(c, settings.copy(site = "KTLX", basemap = Basemap.None, notifyWarnings = false, locationMode = LocationMode.Off,
            storms = false, frames = 4))
        ActivityScenario.launch<MapActivity>(Intent(c, MapActivity::class.java)).use(block)
    }
    private fun pass(ms: Long) {
        for (i in 0 until (ms / 50).coerceAtLeast(1)) {
            compose.mainClock.advanceTimeBy(50)
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(3)
        }
    }
    private fun see(text: String) = compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    @Test fun aLongZoomIsDrawnOnTheWayNotOnlyAtTheEnd() = map(WatchSettings(lat = 35.333, lon = -97.278, zoom = 8.5, loop = true)) { _ ->
        pass(2000)
        val first = FakeRaster.drawn.last().second.zoom
        FakeRaster.drawn.clear()
        // Two and a half levels out over three seconds, never still for 150 ms.
        repeat(60) { CrownBus.dispatch(7.5f); pass(50) }
        val onTheWay = FakeRaster.drawn.map { it.second.zoom }
        assertTrue("drawn while turning: $onTheWay from $first", onTheWay.any { it < first - .3 && it > first - 2.4 })
        assertTrue("not at every step: ${onTheWay.size}", onTheWay.size < 30)
        pass(500)
        assertEquals("and where it stopped", first - 2.5, FakeRaster.drawn.last().second.zoom, .01)
        // (The raster is drawn at half size, a level below the map.)
        assertEquals("which is what is kept", first - 1.5, WatchSettings.load(ApplicationProvider.getApplicationContext()).zoom, .01)
    }

    @Test fun aPanKeepsTheSettingsChangedSinceTheMapWasDrawn() = map(WatchSettings(loop = true)) { _ ->
        fun kept() = WatchSettings.load(ApplicationProvider.getApplicationContext())
        pass(2000)
        compose.onNodeWithContentDescription("Pause the loop and step scans").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        pass(500)
        assertFalse(kept().loop)
        val before = kept().lon
        compose.onNodeWithContentDescription("Radar map", substring = true).performTouchInput {
            down(center); moveBy(androidx.compose.ui.geometry.Offset(60f, 0f)); moveBy(androidx.compose.ui.geometry.Offset(60f, 0f)); up()
        }
        pass(1000)
        assertNotEquals(before, kept().lon, 1e-9)
        assertFalse("still paused", kept().loop)
    }

    @Test fun aMapLeftOnNearestStaysPutWhenTheRadarUnderItChanges() {
        val mine = View(35.9, -96.4, 9.0)
        val nearest = WatchSettings(site = "", zoom = 7.0)
        assertEquals(mine, startView(nearest, inx, mine))
        assertEquals("nothing there to see", View(inx.lat, inx.lon, 7.0), startView(nearest, inx, View(47.0, -122.0, 9.0)))
        assertEquals("a radar asked for by name", View(inx.lat, inx.lon, 7.0), startView(nearest.copy(site = "KINX"), inx, mine))
        assertEquals(View(35.1, -97.0, 7.0), startView(nearest.copy(site = "KTLX", lat = 35.1, lon = -97.0), tlx, mine))
        assertEquals(View(tlx.lat, tlx.lon, 7.0), startView(nearest, tlx, null))
    }

    @Test fun aLoopCoversAScreenUntilItsEdgeShows() {
        val l = Loop(tlx, Product.Reflectivity, view, 456, 456, emptyList(), emptyList())
        fun at(v: View) = covers(l, v, 456, 456)
        assertTrue(at(view))
        assertTrue("a sliver", at(view.copy(zoom = 7.8)))
        assertFalse(at(view.copy(zoom = 7.0)))
        assertTrue("closer still fills it", at(view.copy(zoom = 9.5)))
        assertFalse("but not as a blur", at(view.copy(zoom = 10.5)))
        assertFalse(at(MapMath.pan(view, 100.0, 0.0)))
        assertFalse(at(MapMath.pan(view, 0.0, -100.0)))
    }

    @Test fun aLoopThatIsNotLiveSaysHowOldAndWhatItIs() {
        val now = Instant.parse("2026-12-24T20:00:00Z")
        fun say(ago: Long, state: String = "Cached") = lateCaption(tlx, Product.Velocity, state, now.minusSeconds(ago), now, 1, 1.3f).lines()
        assertEquals("KTLX · VEL 1.3° · Cached", say(600)[0])
        assertTrue(say(600)[1].endsWith(" · 10 min ago"))
        assertTrue("not only a time of day", say(2 * 86400)[1].endsWith("2 d ago"))
        assertFalse("ahead of the clock has no age", "ago" in say(-600, "Check clock")[1])
        assertTrue("No scan time" in lateCaption(tlx, Product.Vil, "Partial", null, now))
    }

    @Test fun aMarkFromThePhoneSaysItIsAGuessAndFromWhichScan() {
        val now = Instant.parse("2026-12-24T20:00:00Z")
        val m = RelayMark(RelayKind.Tornado, 35.2, -97.4, "Likely tornado signature", "score 0.82")
        val r = Relayed("KINX", now.minusSeconds(540), .5, now, listOf(m))
        val text = relayText(r, m, "12 km SW of you", now)
        assertTrue(text, "Experimental · KINX scan 9 min ago, ${WatchTime.time(now.minusSeconds(540))}" in text)
        assertTrue("KINX scan time unknown" in relayText(r.copy(volumeTime = null), m, "", now))
    }

    @Test fun aMissingMapTileIsAskedForUntilItComes() {
        assertEquals(listOf(0L, 1200L, 5000L, 20000L, 60000L, 60000L, 60000L), tileWaits().take(7).toList())
    }

    @Test fun aHalfDownloadedLoopIsFinishedSoonAfterTheLinkIsBack() {
        FakeBucket.down = { it != FakeBucket.asked.first() }
        map { _ ->
            pass(3000)
            assertTrue("the one that came is shown, and said to be part", see("Partial"))
            FakeBucket.down = { false }
            FakeBucket.asked.clear()
            pass(20_000)
            assertEquals(3, FakeBucket.asked.size)
            assertFalse(see("Partial"))
        }
    }

    @Test fun anArchiveLoopIsFinishedTooAndThenLeftAlone() {
        FakeBucket.down = { it != FakeBucket.asked.first() }
        map(WatchSettings(loop = false, archiveAt = FakeBucket.newest.epochSecond)) { _ ->
            pass(3000)
            FakeBucket.down = { false }
            FakeBucket.asked.clear()
            pass(20_000)
            assertEquals(3, FakeBucket.asked.size)
            FakeBucket.listed.clear()
            pass(150_000)
            assertEquals("nothing new will come", emptyList<String>(), FakeBucket.listed.toList())
        }
    }

    @Test fun withNoLinkTheLoopStaysAndSaysHowOldItIs() {
        FakeBucket.newest = Instant.now().minusSeconds(20 * 60)
        map { _ ->
            pass(3000)
            assertTrue(see("Delayed"))
            assertTrue("the age with the time", see("20 min ago"))
            assertTrue("a name, not a bucket code", see("REF 0.5°"))
            FakeBucket.online = false
            pass(300_000)
            assertTrue("kept, and said to be", see("Cached"))
            // No answer is asked for less and less often: not every 15 s for five minutes.
            assertTrue("${FakeBucket.listed.size}", FakeBucket.listed.size <= 7)
            FakeBucket.online = true
            FakeBucket.newest = Instant.now()
            pass(125_000)
            assertFalse(see("Cached"))
        }
    }

    @Test fun aTapReadsTheGateWithItsTimeAndSaysSoWhenThereIsNone() {
        map(WatchSettings(product = Product.Velocity, loop = false)) { _ ->
            pass(3000)
            tap()
            assertTrue(see("inbound"))
            assertTrue("which radar and when", see("KTLX " + WatchTime.time(FakeBucket.newest)))
        }
        FakeBucket.online = false
        map { _ -> pass(3000); tap(); assertTrue(see("Scan unavailable")) }
    }
    private fun tap() {
        compose.onNodeWithContentDescription("Radar map", substring = true).performTouchInput { click(center) }
        pass(600)
    }
}
