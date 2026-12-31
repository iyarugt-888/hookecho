package io.hookecho.HookEcho.wear

import android.app.Application
import android.app.Service
import android.content.Context
import android.content.ContextWrapper
import androidx.test.core.app.ApplicationProvider
import androidx.wear.protolayout.LayoutElementBuilders
import androidx.wear.protolayout.TimelineBuilders
import androidx.wear.tiles.TileBuilders
import androidx.wear.tiles.TileService
import androidx.wear.watchface.complications.data.ComplicationType
import androidx.wear.watchface.complications.data.SmallImageComplicationData
import androidx.work.Configuration
import androidx.work.WorkManager
import java.io.File
import java.time.Instant
import java.time.ZoneOffset
import java.util.UUID
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What a tile host and a watch face show as their own clock runs on past every boundary with no worker, phone or network. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FaceFreshnessTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val scan = Instant.ofEpochSecond(Instant.now().epochSecond)
    private val pin = WatchSettings(site = "KTLX", locationMode = LocationMode.Manual, homeLat = 35.0, homeLon = -97.0)
    private val meta = Snapshot.Meta("KTLX", Product.Reflectivity, scan, 42f, 35.0, -97.0, origin = "Manual",
        generation = UUID.randomUUID().toString(), level3Code = "N0B")
    private inline fun <reified T : Service> service(): T = Robolectric.buildService(T::class.java).create().get()
    /** Its class names system types that only a watch has, so it is attached without Robolectric's reflection. */
    private fun <T : TileService> T.attached() = also {
        ContextWrapper::class.java.getDeclaredMethod("attachBaseContext", Context::class.java).apply { isAccessible = true }.invoke(it, app)
    }
    private fun radarTile(now: Instant) = RadarTileService().attached().tile(now)

    /** A stale reading asks for work; none ever runs here. */
    @Before fun work() {
        if (!WorkManager.isInitialized()) WorkManager.initialize(app, Configuration.Builder().setExecutor { }.build())
    }

    private fun save(m: Snapshot.Meta, s: WatchSettings = pin) {
        WatchSettings.save(app, s)
        File(app.filesDir, Snapshot.META).writeText(m.toJson())
        File(app.filesDir, "radar-frame-${m.generation}.png").writeBytes(byteArrayOf(1))
    }

    /** As a host picks: the shortest entry that holds [at], else the one without bounds. */
    private fun TileBuilders.Tile.words(at: Instant): String {
        val all = tileTimeline!!.timelineEntries
        val t = at.toEpochMilli()
        val e = all.filter { it.validity?.let { v -> t in v.startMillis until v.endMillis } == true }
            .minByOrNull { it.validity!!.endMillis - it.validity!!.startMillis } ?: all.single { it.validity == null }
        return texts(e).joinToString(" / ")
    }
    private fun texts(e: TimelineBuilders.TimelineEntry): List<String> {
        fun walk(x: LayoutElementBuilders.LayoutElement): List<String> = when (x) {
            is LayoutElementBuilders.Text -> listOf(x.text!!.value)
            is LayoutElementBuilders.Box -> x.contents.flatMap(::walk)
            is LayoutElementBuilders.Column -> x.contents.flatMap(::walk)
            is LayoutElementBuilders.Image -> listOf("[picture]")
            else -> emptyList()
        }
        return walk(e.layout!!.root!!)
    }
    private fun List<FaceSlot>.at(t: Instant) = first { it.until == null || it.until > t }.reading
    private fun after(min: Long) = scan.plusSeconds(min * 60)

    @Test fun theRadarTileStepsFromCurrentToExpiredByItself() {
        save(meta)
        val tile = radarTile(scan)
        fun at(m: Long) = tile.words(after(m))
        assertTrue(at(1), at(1).contains("KTLX · REF · 1 min ago") && at(1).contains("42 dBZ at pin"))
        assertTrue(at(5), at(5).contains("Delayed · KTLX"))
        assertTrue(at(10), at(10).contains("STALE · KTLX"))
        assertTrue(at(29), at(29).contains("STALE · KTLX"))
        for (m in listOf(30L, 60, 1440)) at(m).let {
            assertTrue(it, it.contains("No current radar"))
            assertFalse(it, it.contains("42") || it.contains("[picture]"))
        }
    }

    @Test fun theTilesWarningLineKeepsItsOwnTime() {
        save(meta)
        val alert = Alert("w", "Tornado Warning", "", "Extreme", "Immediate", "", scan.plusSeconds(1500), "", "")
        fun check(vararg a: Alert) = app.getSharedPreferences("nws_point_warning", 0).edit()
            .putString("check", PointCheck.of(a.toList(), scan, doubleArrayOf(35.0, -97.0), scan).json()).commit()
        assertTrue(radarTile(scan).words(scan).contains("Warnings not checked"))
        check()
        val clear = radarTile(scan)
        assertTrue(clear.words(after(14)).contains("No warnings · "))
        for (m in listOf(15L, 20, 30, 60)) clear.words(after(m)).let { assertTrue(it, it.contains("Warnings not checked since") && !it.contains("No warnings")) }
        check(alert)
        val warned = radarTile(scan)
        assertTrue(warned.words(after(14)).contains("⚠ Tornado Warning"))
        assertTrue(warned.words(after(16)).contains("Tornado Warning · not checked since"))
        // Its own end passes with radar still on screen.
        warned.words(after(26)).let { assertTrue(it, it.contains("Warnings not checked since") && !it.contains("Tornado")) }
    }

    @Test fun theFaceSlotStepsToStaleAndNamesItsSource() {
        save(meta)
        val slots = service<RadarComplicationService>().slots(scan)
        assertEquals("42", slots.at(scan).short)
        assertEquals("dBZ", slots.at(scan).title)
        assertTrue(slots.at(after(14)).long.startsWith("42 dBZ · "))
        for (m in listOf(15L, 30, 60)) {
            assertEquals("Stale", slots.at(after(m)).short)
            assertFalse(slots.at(after(m)).description.contains("42"))
        }
        // Asked again later with nothing new, it says the same.
        assertEquals("Stale", service<RadarComplicationService>().slots(after(45)).single().reading.short)
    }

    @Test fun anotherSiteTiltPlaceOrProductOfflineShowsNoOldNumber() {
        save(meta)
        for (s in listOf(pin.copy(site = "KINX"), pin.copy(tilt = 1), pin.copy(homeLat = 36.0), pin.copy(product = Product.Velocity),
            pin.copy(locationMode = LocationMode.Off), pin.copy(locationMode = LocationMode.Auto))) {
            WatchSettings.save(app, s)
            val r = service<RadarComplicationService>().slots(scan).single().reading
            assertEquals("$s", ReadingState.Missing, r.state)
            assertEquals("No data", r.short)
            radarTile(scan).words(scan).let { assertFalse(it, it.contains("42") || it.contains("[picture]")) }
        }
        WatchSettings.save(app, pin.copy(locationMode = LocationMode.Auto))
        assertTrue(radarTile(scan).words(scan).contains("No recent location"))
        WatchSettings.save(app, pin)
        assertEquals("42", service<RadarComplicationService>().slots(scan).first().reading.short)
    }

    @Test fun aSubstitutedStrengthSaysWhatItIs() {
        val slots = radarSlots(meta, pin.copy(product = Product.Correlation), scan, ZoneOffset.UTC)
        assertTrue(slots.first().reading.description.contains("Correlation coefficient has no strength, so this is reflectivity."))
        assertEquals("KTLX REF · 15 km", slots.first().reading.longTitle)
        assertEquals("KTLX · REF, not CC · 4 min ago", tileCaption(meta, after(4), Product.Correlation))
        val high = meta.copy(level3Code = "N2B")
        assertEquals("KTLX · REF T3 · 4 min ago", tileCaption(high, after(4)))
        assertEquals("KTLX REF T3 · 15 km", radarSlots(high, pin.copy(tilt = 2), scan).first().reading.longTitle)
        // The unit goes with the number it converts.
        val wind = meta.copy(product = Product.Velocity, strongest = 20f)
        for ((unit, words) in listOf(SpeedUnit.Knots to "39 kt", SpeedUnit.MetresPerSecond to "20 m/s", SpeedUnit.MilesPerHour to "45 mph"))
            assertTrue(radarSlots(wind, pin.copy(product = Product.Velocity, speedUnit = unit), scan).first().reading.long.startsWith(words))
        val none = radarSlots(meta.copy(strongest = null), pin, scan).first().reading
        assertEquals(ReadingState.Missing, none.state)
        assertTrue(none.long.startsWith("No echo sample"))
        assertEquals("Stale", radarSlots(meta.copy(scan = scan.minusSeconds(900)), pin, scan).single().reading.short)
        assertEquals(ReadingState.Missing, radarSlots(meta.copy(scan = scan.plusSeconds(120)), pin, scan).single().reading.state)
    }

    @Test fun aReadingFromMeEndsWithTheFixThatPlacedIt() {
        val slots = radarSlots(meta, pin, scan)
        val placed = slots.whilePlaced(after(4))
        assertEquals("42", placed.at(after(3)).short)
        assertEquals("No recent location", placed.at(after(4)).long)
        assertEquals(slots, slots.whilePlaced(null))
        // Stale first: it stays stale, which is the better reason.
        assertEquals(slots, slots.whilePlaced(after(20)))
        val storms = nearestStorm(doubleArrayOf(35.0, -97.0), listOf(StormTable("KTLX", 35.33, -97.28, scan, emptyList())), scan)
        assertEquals(listOf(ReadingState.Clear, ReadingState.Missing), storms.whilePlaced(after(6)).map { it.reading.state })
    }

    @Test fun forecastReadingsSayWhenTheyAreMissing() {
        for (c in listOf(service<TemperatureComplication>(), service<TodayTemperatureComplication>(), service<GustComplication>(), service<GaugeComplication>())) {
            val r = c.slots(scan).single().reading
            assertEquals(ReadingState.Missing, r.state)
            assertEquals("No data", r.short)
            assertTrue(r.description, r.description.contains(" to refresh"))
        }
    }

    @Test fun aPictureSlotNeverShowsAnOldPicture() {
        val c = service<RadarComplicationService>()
        assertTrue(c.getPreviewData(ComplicationType.SMALL_IMAGE) is SmallImageComplicationData)
        save(meta)
        val slots = c.slots(scan)
        assertEquals(meta.generation, slots.first().reading.frame)
        assertNull(slots.last().reading.frame)
    }

    @Test fun drawnTilesHoldOnlyAsLongAsWhatTheyDraw() {
        val d = exampleToday()
        // The station report runs out, then the hourly forecast.
        val reported = d.copy(obs = listOf(d.obs.last().copy(at = testHour - 600, c = 5.0)), hourlyIssued = testHour)
        assertEquals(testHour + 4800, TodayTile.holdsUntil(reported, testHour)!!.epochSecond)
        val hourly = reported.copy(obs = emptyList())
        assertEquals(testHour + 3600, TodayTile.holdsUntil(hourly, testHour + 60)!!.epochSecond)
        assertNull(TodayTile.holdsUntil(hourly.copy(hourlyIssued = testHour - 20000, hours = emptyList()), testHour))
        assertNull(TodayTile.holdsUntil(null, testHour))

        File(app.filesDir, "today.png").writeBytes(byteArrayOf(1))
        val tile = TodayTileService().attached().buildTile(scan, after(20))
        assertEquals("[picture]", tile.words(after(19)))
        for (m in listOf(20L, 600)) assertEquals("Today is out of date\nTap to open", tile.words(after(m)))
        // A picture that already says it is stale stays.
        assertEquals("[picture]", TodayTileService().attached().buildTile(scan, null).words(after(600)))
    }

    @Test fun theForecastPictureNamesTheTimeOfItsValues() {
        val t = Instant.parse("2026-12-14T16:00:00Z") // 12Z run
        val f = PhoneData.parseForecast(File("src/test/resources/phone_forecast_bg_okc.json").readText(), t)!!
        assertEquals("HRRR 12:00 pm · at 4:00 pm", ForecastTile.drawnHeader(f, t, ZoneOffset.UTC))
        assertEquals(Instant.parse("2026-12-14T18:00:00Z"), ForecastTile.holdsUntil(f, t))
        val late = t.plusSeconds(7200)
        assertEquals("HRRR · stale or unknown run", ForecastTile.drawnHeader(f, late, ZoneOffset.UTC))
        assertNull(ForecastTile.holdsUntil(f, late))
        assertNull(ForecastTile.holdsUntil(null, t))
    }
}
