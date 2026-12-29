package io.hookecho.HookEcho.auto

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Rect
import androidx.car.app.model.Action
import androidx.car.app.model.CarIcon
import androidx.car.app.model.ListTemplate
import androidx.car.app.model.PaneTemplate
import androidx.car.app.model.Row
import androidx.car.app.navigation.model.MapWithContentTemplate
import androidx.core.graphics.drawable.IconCompat
import app.cash.paparazzi.DeviceConfig
import app.cash.paparazzi.Paparazzi
import io.hookecho.HookEcho.wear.Product
import io.hookecho.HookEcho.wear.Site
import io.hookecho.HookEcho.wear.View
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.io.File
import java.time.Instant

/**
 * The car screen off the car: the real templates built from a real model (what the host would
 * receive), and the map surface painted at the Desktop Head Unit's default 800 × 480 from a real
 * KATX scan (2026-12-09 21:01:33Z, rasterised by the Rust code with
 * `cargo run -p hookecho-lite --example watch_frame`) over real USGS tiles.
 */
class CarScreenTest {
    @get:Rule
    val paparazzi = Paparazzi(deviceConfig = DeviceConfig(screenWidth = 800, screenHeight = 480, xdpi = 160, ydpi = 160))

    private val katx = Site("KATX", "Seattle", "WA", 48.1946, -122.4957)
    private val scan = Instant.parse("2026-12-09T21:01:33Z")
    private val now = Instant.parse("2026-12-09T21:05:00Z")
    private val seattle = doubleArrayOf(47.6062, -122.3321)

    private fun res(name: String): Bitmap? =
        javaClass.getResourceAsStream(name)?.use { BitmapFactory.decodeStream(it) }

    private val alerts by lazy {
        CarAlerts.parse(javaClass.getResource("/nws_alerts_wa_20261209.json")!!.readText())
    }

    private val calls = mutableListOf<String>()
    private val actions = object : CarActions {
        override fun zoomIn() { calls += "zoomIn" }
        override fun zoomOut() { calls += "zoomOut" }
        override fun recentre() { calls += "recentre" }
        override fun refresh() { calls += "refresh" }
        override fun toggleProduct() { calls += "toggle" }
        override fun openAlerts() { calls += "alerts" }
        override fun openSites() { calls += "sites" }
        override fun askLocation() { calls += "location" }
    }

    private fun icons(): CarIcons {
        fun i(id: Int) = CarIcon.Builder(IconCompat.createWithResource(paparazzi.context, id)).build()
        return CarIcons(i(R.drawable.ic_zoom_in), i(R.drawable.ic_zoom_out), i(R.drawable.ic_my_location), i(R.drawable.ic_refresh), i(R.drawable.ic_car_radar))
    }

    private val model = CarModel(
        site = katx,
        view = View(47.75, -122.25, 8.0),
        position = seattle,
        scan = scan,
        strongest = 41f,
        loading = false,
    )

    @Test
    fun radarTemplateCarriesTheReadingsAndTheMapButtons() {
        val t = CarTemplates.radar(model.copy(alerts = alerts), now, icons(), actions, mapAllowed = true)
        assertTrue(t is MapWithContentTemplate)
        t as MapWithContentTemplate
        val pane = (t.contentTemplate as PaneTemplate).pane
        val rows = pane.rows.map { it as Row }
        assertEquals(listOf("41 dBZ within 15 km", "KATX Seattle · Reflectivity · 3 min old"), rows[0].texts.map { it.toString() })
        assertEquals("12 alerts · ${alerts.first().event}", rows[1].texts[0].toString())
        assertEquals(listOf("Alerts", "Velocity"), pane.actions.map { it.title.toString() })
        // A Severe warning nearby turns the Alerts button red.
        assertNotNull(pane.actions[0].backgroundColor)
        val map = t.mapController!!.mapActionStrip!!.actions
        assertEquals(Action.TYPE_PAN, map[0].type)
        assertEquals(4, map.size)
        // The top strip has refresh and the site picker, and no location button while it is on.
        assertEquals(listOf(null, "KATX"), t.actionStrip!!.actions.map { it.title?.toString() })
    }

    @Test
    fun olderHostsGetThePaneAndALocationButton() {
        val t = CarTemplates.radar(model.copy(position = null), now, icons(), actions, mapAllowed = false)
        assertTrue(t is PaneTemplate)
        t as PaneTemplate
        val rows = t.pane.rows.map { it as Row }
        assertEquals(listOf("Radar", "Weather alerts", "Location is off"), rows.map { it.title.toString() })
        assertEquals("41 dBZ within 15 km of the radar", rows[0].texts[0].toString())
        assertEquals("Alerts need your location", rows[1].texts[0].toString())
        assertTrue(t.actionStrip!!.actions.last().onClickDelegate!!.isParkedOnly)
        assertEquals(listOf(null, "Location"), t.actionStrip!!.actions.map { it.title?.toString() })
    }

    @Test
    fun loadingShowsTheHostSpinner() {
        val t = CarTemplates.pane(model.copy(site = null, scan = null, loading = true), now, actions)
        assertTrue(t.pane.isLoading)
    }

    /** A host counts a pane as a new step when its row titles change, and stops an app after five. */
    @Test
    fun refreshesKeepTheSameRowTitles() {
        val titles = listOf(
            model,
            model.copy(strongest = null, alerts = alerts),
            model.copy(scan = null, strongest = null, loading = true),
            model.copy(alertsFailed = true, problem = "No recent scans"),
        ).map { m -> CarTemplates.pane(m, now, actions).pane.rows.map { (it as Row).title.toString() } }
        assertEquals(1, titles.distinct().size)
        val a = alerts.first()
        val detail = listOf(now, now.plusSeconds(600)).map { t -> CarTemplates.alert(a, t).pane.rows.map { it.title.toString() } }
        assertEquals(detail[0], detail[1])
    }

    @Test
    fun alertsListAndDetail() {
        val list = CarTemplates.alerts(model.copy(alerts = alerts), now) {}
        val items = list.singleList!!.items.map { it as Row }
        assertEquals(CarTemplates.MAX_LIST, items.size)
        // The five Severe warnings first, then the Moderate advisories.
        assertTrue(items.take(5).all { it.title.toString().endsWith("Warning") })
        assertEquals("Moderate", items[5].texts[0].toString().substringBefore(" ·"))
        assertEquals("Alerts here: 6 of 12", list.title.toString())
        assertTrue(CarTemplates.alerts(model, now) {}.isLoading)
        fun empty(m: CarModel) = CarTemplates.alerts(m, now) {}.singleList!!.noItemsMessage.toString()
        assertEquals("No active alerts here", empty(model.copy(alerts = emptyList())))
        assertEquals("Could not check alerts. Trying again every 2 minutes", empty(model.copy(alertsFailed = true)))
        assertEquals("Alerts need your location", empty(model.copy(position = null)))
        val ended = CarTemplates.alert(alerts.first(), now, listed = false).pane.rows[1] as Row
        assertEquals("No longer in effect here", ended.texts[0].toString())
        val detail = CarTemplates.alert(alerts.first(), now)
        assertEquals(alerts.first().event, detail.title.toString())
        assertTrue(detail.pane.rows.size in 3..4)
    }

    @Test
    fun sitePicker() {
        val t: ListTemplate = CarTemplates.sites(listOf(katx, Site("KRTX", "Portland", "OR", 45.715, -122.965)), "KATX") {}
        val titles = t.singleList!!.items.map { (it as Row).title.toString() }
        assertEquals(listOf("Nearest radar", "✓ KATX Seattle, WA", "KRTX Portland, OR"), titles)
    }

    /** The map surface the driver sees right of the host's pane (DHU default 800 × 480). */
    @Test
    fun mapSurface() {
        val w = 800
        val h = 480
        val frame = res("/katx_n0b_20261209_210133_800x480.png")!!
        val out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        // The frame was rasterised for View(47.75, -122.25, 8.0) on the whole surface; with no
        // pane covering it the map centres on the surface.
        CarMapPainter.paint(
            Canvas(out), w, h, Rect(0, 0, w, h), model.view, frame, katx, seattle, scan, Product.Reflectivity,
            { z, x, y -> res("/tiles/${z}_${x}_$y.jpg") },
        )
        val dir = File("build/car-surface").apply { mkdirs() }
        File(dir, "car-map-800x480.png").outputStream().use { out.compress(Bitmap.CompressFormat.PNG, 100, it) }
        // Radar colours reached the surface: some pixel is neither grey basemap nor black.
        var coloured = 0
        for (y in 0 until h step 4) for (x in 0 until w step 4) {
            val p = out.getPixel(x, y)
            val r = (p shr 16) and 0xFF
            val g = (p shr 8) and 0xFF
            val b = p and 0xFF
            if (maxOf(r, g, b) - minOf(r, g, b) > 60) coloured++
        }
        assertTrue("radar pixels: $coloured", coloured > 200)
        paparazzi.snapshot(
            object : android.view.View(paparazzi.context) {
                override fun onDraw(canvas: Canvas) {
                    canvas.drawBitmap(out, 0f, 0f, null)
                }
            },
            "map",
        )
    }
}
