package io.hookecho.HookEcho.wear

import android.content.Context
import android.content.Intent
import android.os.Looper
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import java.time.Instant
import java.time.ZoneId
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** What a pin says, over the recorded NOMADS runs: 00Z against 18Z. */
class PinTest {
    @get:Rule val tmp = TemporaryFolder()
    private val zone = ZoneId.of("America/Chicago")
    private val celsius = WatchSettings(fahrenheit = false)
    private val home = ModelView(35.33, -97.60, "Home", lead = 3)
    private val pin = ModelPin(1, home.copy(pinRun = Recorded.OLD), before = false)
    private fun read(p: ModelPin, s: Recorded.Server = Recorded.Server()) = runBlocking { readPin(p, s.runs(tmp.root), s.now) }
    private val fresh = Recorded.NEW + 7200

    @Test fun aPinIsReadInAFewHoursAndSaysTheSignedChange() {
        val s = Recorded.Server()
        val r = read(pin, s)
        assertEquals(Recorded.NEW, r.line.key.run)
        assertEquals(Recorded.OLD, r.ref!!.key.run)
        assertTrue(r.fits(pin))
        assertTrue("not the whole run: ${r.line.published}", r.line.published == (2..14).toList() && !r.line.complete)
        assertTrue("${s.asked.size}", s.asked.size <= 30)
        assertTrue("a part is not offered as a run", s.runs(tmp.root).savedRuns(r.line.key).isEmpty())
        val g = pin.glance(r, celsius, fresh, zone)
        val at = Recorded.NEW + 3 * 3600L
        val change = (RunChange.of(r.line, r.ref!!) as RunChange.Yes).hours.first { it.at == at }.change!!
        assertEquals(signed(change, "°C", 1), g.value)
        assertEquals(ReadingState.Reading, g.state)
        assertEquals("9 pm", g.hour)
        assertEquals("HRRR 00Z vs 18Z", g.runs)
        assertTrue(g.short.length <= 7 && g.short.endsWith("°C") && g.short.first() in "+−")
        val f = pin.glance(r, celsius.copy(fahrenheit = true), fresh, zone)
        assertEquals("a difference has no 32 in it", signed(change * 1.8, "°F", 1), f.value)
        // Stored and read back the same, and not taken for another pin's.
        val back = ModelReading.parse(r.json())!!
        assertEquals(g.copy(series = emptyList()), pin.glance(back, celsius, fresh, zone).copy(series = emptyList()))
        for (other in listOf(home.copy(lat = 36.0), home.copy(field = PointField.Dew), home.copy(model = PointModel.Rap), home.copy(run = Recorded.OLD)))
            assertFalse(back.fits(pin.copy(view = other.copy(pinRun = Recorded.OLD))))
        assertEquals("Not read yet", pin.copy(view = pin.view.copy(field = PointField.Dew)).glance(back, celsius, fresh, zone).value)
        // Asking again reads only the listing.
        val before = s.asked.size
        runBlocking { readPin(pin, s.runs(tmp.root), s.now) }
        assertTrue(s.asked.size - before <= 4)
    }

    @Test fun aMissingHourIsNotZeroAndNoNeighbourStandsIn() {
        val s = Recorded.Server().apply { hidden = setOf("t2m-2026122700-03", "t2m-2026122618-11") }
        val r = read(pin, s)
        val g = pin.glance(r, celsius, fresh, zone)
        assertEquals(ReadingState.Missing, g.state)
        assertEquals("—", g.short)
        assertEquals("No f03 in 00Z", g.value)
        assertEquals("9 pm", g.hour)
        // The reference's f11 is the line's f05.
        val five = pin.copy(view = pin.view.copy(lead = 5))
        val h = five.glance(read(five, s), celsius, fresh, zone)
        assertEquals("Hour missing in 18Z", h.value)
        assertEquals("—", h.short)
        assertEquals(ReadingState.Missing, modelSlots(five, read(five, s), celsius, fresh, zone).first().reading.state)
        // A change that rounds to nothing is a reading.
        val same = r.copy(line = r.line.copy(samples = r.line.samples.mapValues { (_, v) -> v.copy(value = 280.0) }),
            ref = r.ref!!.copy(samples = r.ref!!.samples.mapValues { (_, v) -> v.copy(value = 280.0) }))
        val z = five.copy(view = five.view.copy(lead = 6)).glance(same, celsius, fresh, zone)
        assertEquals("No change", z.value)
        assertEquals("0.0°C", z.short)
        assertEquals(ReadingState.Reading, z.state)
    }

    @Test fun aLatestPinExpiresByItselfAndAFixedOneIsDated() {
        val r = read(pin)
        val over = Recorded.NEW + 3 * 3600 + 1800
        val slots = modelSlots(pin, r, celsius, fresh, zone)
        assertEquals(listOf(Instant.ofEpochSecond(over), null), slots.map { it.until })
        assertEquals(listOf(ReadingState.Reading, ReadingState.Stale), slots.map { it.reading.state })
        assertEquals("Stale", slots[1].reading.short)
        assertEquals("That hour has passed", pin.glance(r, celsius, over.toLong(), zone).value)
        val late = pin.copy(view = pin.view.copy(lead = 12))
        assertEquals("A newer run is due", late.glance(r, celsius, Recorded.NEW + 6 * 3600L, zone).value)

        val fixed = pin.copy(view = pin.view.copy(run = Recorded.NEW))
        assertTrue(r.fits(fixed))
        val then = fixed.glance(r, celsius, Recorded.NEW + 9 * 86400L, zone)
        assertEquals("a saved comparison stays", ReadingState.Reading, then.state)
        assertEquals("HRRR 00Z 27 Dec vs 18Z 26 Dec", then.runs)
        assertTrue(then.hour, then.hour.startsWith("Dec 26"))
        assertNull(then.until)
        assertEquals("26 Dec", modelSlots(fixed, r, celsius, Recorded.NEW + 9 * 86400L, zone).single().reading.title)
        val ahead = modelSlots(fixed, r, celsius, fresh, zone)
        assertEquals("dated once its hour is over", listOf("9 pm", "26 Dec"), ahead.map { it.reading.title })
    }

    @Test fun theRunBeforeIsWhicheverReachesTheHour() {
        val before = ModelPin(2, home.copy(lead = 20), before = true)
        val s = Recorded.Server()
        val r = read(before, s)
        assertEquals("23Z to 19Z end at 18 h", Recorded.OLD, r.ref!!.key.run)
        assertTrue(r.fits(before))
        // Delayed publication: 00Z is listed but its hour is not out. The last run that has it is read, and says so.
        val early = Recorded.Server(Recorded.NEW)
        assertEquals("18Z", cycleName(read(before, early).line.key.run).take(3))
        // A fixed run that is gone is not replaced.
        s.down = true
        val gone = runCatching { read(before.copy(view = home.copy(lat = 40.0)), s) }
        assertTrue(gone.exceptionOrNull() is java.io.IOException)
        val lost = pin.copy(view = pin.view.copy(pinRun = Recorded.OLD - 30 * 86400L))
        val l = read(lost)
        assertNull(l.ref)
        assertEquals("Pinned run no longer published", lost.glance(l, celsius, fresh, zone).value)
    }

    @Test fun oldSettingsAndOrdersCarryOver() {
        val s = WatchSettings(cards = DashCard.parse("Storms,Now,Pin:4,Pin:x,Pin:4,Gone"))
        assertEquals(listOf(DashCard.Storms, DashCard.Now, PinCard(4)), s.cards)
        assertEquals("Storms,Now,Pin:4", s.cards.joinToString(",") { it.name })
        assertEquals("an old order is kept, a pin goes first", listOf(PinCard(5), DashCard.Storms, DashCard.Now, PinCard(4)), s.withCard(PinCard(5)).cards)
        assertEquals(listOf(DashCard.Now, DashCard.Storms, PinCard(4)), s.moveCard(DashCard.Now, -1).cards)
        assertEquals(s, s.moveCard(DashCard.Storms, -1))
        assertEquals("a card whose pin is gone is not listed", listOf(DashCard.Storms, DashCard.Now), dashOrder(s, PinBoard()).take(2))
        val pins = listOf(pin, RadarPin(7, "KTLX", Product.Velocity, 1, 35.3, -97.5, 8.5))
        assertEquals(pins, pins.map { parsePin(org.json.JSONObject(it.json().toString())) })
        assertEquals("KTLX VEL · tilt 2", pins[1].title)
        assertNull(parsePin(org.json.JSONObject("""{"id":1,"model":{}}""")))
    }
}

/** The pins used in the app itself, on the smallest round screen, with neither network nor phone. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w192dp-h192dp-round-watch-xhdpi", shadows = [NoRaster::class])
class PinJourneyTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val tmp = TemporaryFolder()
    private val c get() = ApplicationProvider.getApplicationContext<Context>()
    private val view = ModelView(35.33, -97.60, "Home", lead = 3, pinRun = Recorded.OLD)

    @org.junit.Before fun quiet() {
        PinQueue.forget()
        if (!androidx.work.WorkManager.isInitialized()) androidx.work.WorkManager.initialize(c,
            androidx.work.Configuration.Builder().setExecutor {}.build())
        for (scheme in listOf("http", "https")) {
            System.setProperty("$scheme.proxyHost", "127.0.0.1")
            System.setProperty("$scheme.proxyPort", "9")
        }
        compose.mainClock.autoAdvance = false
        WatchSettings.save(c, WatchSettings(basemap = Basemap.None, notifyWarnings = false, locationMode = LocationMode.Off, storms = false, fahrenheit = false,
            cards = listOf(DashCard.Alerts, DashCard.Now)))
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
    private fun until(text: String) {
        repeat(300) { if (texts().any { text in it }) return; settle(); Thread.sleep(10) }
        fail("$text never came: ${texts()}")
    }
    private fun tap(text: String) {
        val row = (hasText(text, substring = true) or hasContentDescription(text, substring = true)) and hasClickAction()
        for (i in 0 until 26) {
            if (compose.onAllNodes(row).fetchSemanticsNodes().isNotEmpty()) break
            compose.onAllNodes(hasScrollToIndexAction())[0].performScrollToIndex(i)
            settle()
        }
        compose.onAllNodes(row)[0].performSemanticsAction(SemanticsActions.OnClick)
        settle()
    }
    private fun open(screen: String) = ActivityScenario.launch<MapActivity>(
        Intent(c, MapActivity::class.java).putExtra(MapActivity.EXTRA_SCREEN, screen))

    @Test fun pinsAreMadeOrderedOpenedAndRemoved() {
        val runs = Recorded.Server().runs(java.io.File(c.filesDir, "models"))
        val model = PinStore.add(c) { ModelPin(it, view, before = false) } as ModelPin
        assertEquals("the same thing is one pin", model, PinStore.add(c) { ModelPin(it, view, before = false) })
        WatchSettings.save(c, WatchSettings.load(c).withCard(PinCard(model.id)))
        runBlocking { PinWorker.readAll(c, listOf(model), runs) }
        assertNotNull(PinStore.model(c, model))
        open("dashboard").use { app ->
            until("Home · Temp")
            until("HRRR 00Z 27 Dec vs 18Z 26 Dec")
            // The card opens its own runs and hour, though they are past.
            tap("Home · Temp")
            until("HRRR · Temperature")
            until("f03")
            assertTrue("${texts()}", texts().any { "00Z" in it })
            assertEquals(Recorded.NEW to Recorded.OLD, ModelView.parse(org.json.JSONObject(
                c.getSharedPreferences("model_workspace", 0).getString("last", null) ?: view.copy(run = Recorded.NEW).json().toString()))!!.let { it.run to it.pinRun })
            tap("More"); tap("Pin to dashboard")
            assertEquals("a chart of one certain run is pinned as that", Recorded.NEW, (PinStore.all(c).last() as ModelPin).view.run)
            app.onActivity { it.onBackPressedDispatcher.onBackPressed() }; settle()

            tap("Edit dashboard"); tap("Pin a radar product"); tap("Pin to dashboard")
            val radar = PinStore.all(c).last() as RadarPin
            assertEquals(Product.Reflectivity, radar.product)
            assertEquals(PinCard(radar.id), WatchSettings.load(c).cards.first())
            // Off, up and down, through a rebuilt activity.
            app.recreate(); settle()
            until("Pins ·")
            tap("${radar.site} REF"); tap("Move down")
            assertEquals(1, WatchSettings.load(c).cards.indexOf(PinCard(radar.id)))
            tap("Remove pin")
            assertNull(PinStore.find(c, radar.id))
            assertFalse(PinCard(radar.id) in WatchSettings.load(c).cards)
            tap("Home · Temp"); tap("On the tile and face")
        }
        open("pin/99").use { until("Tools") }
        // A pin's tile reopens it.
        open("pin/${model.id}").use { until("HRRR · Temperature"); until("f03") }
    }

    @Test fun theQueueIsSeenCancelledAndRetriedAndAThresholdIsSet() {
        val runs = Recorded.Server().runs(java.io.File(c.filesDir, "models"))
        val model = PinStore.add(c) { ModelPin(it, view, before = false) } as ModelPin
        val other = PinStore.add(c) { ModelPin(it, view.copy(lead = 6, place = "Work"), before = false) } as ModelPin
        WatchSettings.save(c, WatchSettings.load(c).copy(cards = listOf(PinCard(model.id), PinCard(other.id))))
        runBlocking { PinWorker.readAll(c, listOf(model), runs) }
        shadowOf(c.getSystemService(android.net.ConnectivityManager::class.java)).setDefaultNetworkActive(false)
        open("dashboard").use { app ->
            until("Home · Temp")
            tap("Refresh pins")
            tap("Refresh queue")
            until("Cancel all")
            assertTrue(PinQueue.load(c).values.all { it.state == TaskState.Queued && it.asked })
            tap("Work · Temp")
            assertEquals(TaskState.Cancelled, PinQueue.load(c)[other.id]!!.state)
            until("Cancelled · tap to read")
            // Through a rebuilt activity the queue is still up, and as it was.
            app.recreate(); settle()
            until("Cancelled · tap to read")
            tap("Work · Temp")
            assertEquals(TaskState.Queued, PinQueue.load(c)[other.id]!!.state)
            tap("Cancel all")
            until("Read all now")
            app.onActivity { it.onBackPressedDispatcher.onBackPressed() }; settle()
            tap("Edit dashboard"); tap("Home · Temp"); tap("Name changes from 1.7°C")
            assertEquals(2.0, (PinStore.find(c, model.id) as ModelPin).worth!!, 1e-9)
            assertNotNull("read for the same pin", PinStore.model(c, PinStore.find(c, model.id) as ModelPin))
            tap("Usual threshold")
            assertNull((PinStore.find(c, model.id) as ModelPin).worth)
        }
    }

    @Test fun aPinnedProductOpensAsItWasPinned() {
        val p = PinStore.add(c) { RadarPin(it, "KFWS", Product.Velocity, 1, 32.5, -97.25, 9.0) }!!
        WatchSettings.save(c, WatchSettings.load(c).copy(archiveAt = 1_700_000_000, followPhone = true))
        open("pin/${p.id}").use {
            repeat(100) { if (WatchSettings.load(c).site != "KFWS") { settle(); Thread.sleep(10) } }
            val s = WatchSettings.load(c)
            assertEquals(listOf("KFWS", Product.Velocity, 1, 32.5, -97.25, 0L, false), listOf(s.site, s.product, s.tilt, s.lat, s.lon, s.archiveAt, s.followPhone))
        }
    }

    @Test fun theHostStepsThroughTheTileWithoutAsking() {
        val now = Recorded.NEW + 7200
        val pin = PinStore.add(c) { ModelPin(it, view, before = false) } as ModelPin
        PinStore.publish(c, pin, runBlocking { readPin(pin, Recorded.Server().runs(tmp.root), now) }.json())
        repeat(100) { if (PinTile.pin(c) != pin.id) Thread.sleep(10) }
        PinTile.write(c, now)
        val entries = ModelTileService.tile(c, now).tileTimeline!!.timelineEntries
        assertEquals(2, entries.size)
        assertEquals((Recorded.NEW + 3 * 3600 + 1800) * 1000, entries[0].validity!!.endMillis)
        assertNull(entries[1].validity)
        // Later, with nothing read since: only what is out of date is left.
        val later = ModelTileService.tile(c, now + 86400)
        assertEquals(1, later.tileTimeline!!.timelineEntries.size)
        assertEquals(1, ModelTileService.pictures(c, later.resourcesVersion).idToImageMapping.size)
        assertTrue(PinTile.frames(c)!!.last().words.contains("That hour has passed"))
        // With a warning, one more step, and the warning's own words first.
        val warned = PointWarning("Flood Warning", Instant.ofEpochSecond(now + 900))
        assertEquals(listOf(now + 900, Recorded.NEW + 3 * 3600L + 1800),
            PinTile.changes(pin.glance(PinStore.model(c, pin), WatchSettings.load(c), now), warned, now))
        assertNull("no other file is served", PinTile.png(c, "../watch_settings.xml"))
        // Removed: the tile says how to pin, not the old numbers.
        PinStore.save(c, emptyList())
        PinTile.write(c, now)
        assertEquals("", PinTile.frames(c)!!.single().words)
    }
}
