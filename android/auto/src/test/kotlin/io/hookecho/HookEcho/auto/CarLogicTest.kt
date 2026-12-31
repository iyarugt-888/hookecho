package io.hookecho.HookEcho.auto

import io.hookecho.HookEcho.wear.MapMath
import io.hookecho.HookEcho.wear.Product
import io.hookecho.HookEcho.wear.Rotation
import io.hookecho.HookEcho.wear.Site
import io.hookecho.HookEcho.wear.StormCell
import io.hookecho.HookEcho.wear.StormCells
import io.hookecho.HookEcho.wear.TrackPoint
import io.hookecho.HookEcho.wear.View
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.Instant

class CarLogicTest {
    private val katx = Site("KATX", "Seattle", "WA", 48.1946, -122.4957)
    private val now = Instant.parse("2026-12-09T21:05:00Z")
    private fun res(name: String) = javaClass.getResource(name)!!.readText()

    @Test
    fun parsesRealNwsAlertsMostSevereFirst() {
        val a = CarAlerts.parse(res("/nws_alerts_wa_20261209.json"))
        assertEquals(12, a.size)
        // Severe warnings lead, then Moderate, then the Minor coastal flood advisory last.
        assertEquals(listOf("Severe"), a.take(5).map { it.severity }.distinct())
        assertTrue(a.take(5).all { it.event.endsWith("Warning") })
        assertEquals("Coastal Flood Advisory", a.last().event)
        assertTrue(a.all { it.expires != null && it.area.isNotBlank() })
        // Within one severity, the sooner-ending warning comes first.
        val severe = a.filter { it.severity == "Severe" }
        assertEquals(severe.sortedBy { it.expires }, severe)
    }

    @Test
    fun junkAlertsAreEmptyNotACrash() {
        assertEquals(emptyList<CarAlert>(), CarAlerts.parse("not json"))
        assertEquals(emptyList<CarAlert>(), CarAlerts.parse("""{"features":[{"properties":{"status":"Test","event":"Tornado Warning"}}]}"""))
        assertEquals(emptyList<CarAlert>(), CarAlerts.parse("""{"features":[{}]}"""))
    }

    @Test
    fun remainingTime() {
        assertEquals("Ends in 25 min", CarAlerts.remaining(now.plusSeconds(25 * 60), now))
        assertEquals("Ends in 2 h 5 min", CarAlerts.remaining(now.plusSeconds(125 * 60), now))
        assertEquals("Expired", CarAlerts.remaining(now.minusSeconds(120), now))
        assertEquals("No end time given", CarAlerts.remaining(null, now))
    }

    @Test
    fun alertUrlUsesADotWhateverTheLocale() {
        val old = java.util.Locale.getDefault()
        try {
            java.util.Locale.setDefault(java.util.Locale.GERMANY)
            assertEquals("https://api.weather.gov/alerts/active?point=47.6062,-122.3321", CarAlerts.url(47.60621, -122.33207))
        } finally {
            java.util.Locale.setDefault(old)
        }
    }

    @Test
    fun readingsText() {
        val m = CarModel(katx, view = View(47.6, -122.3, 8.0), position = doubleArrayOf(47.6, -122.3), scan = now.minusSeconds(240), strongest = 38.4f, loading = false)
        assertEquals("38 dBZ within 15 km", m.nearText())
        assertEquals("KATX Seattle · Reflectivity · 4 min old", m.statusText(now))
        assertEquals("No echo within 15 km", m.copy(strongest = null).nearText())
        // 20 m/s is 39 kt; velocity is shown in knots.
        assertEquals("39 kt within 15 km", m.copy(product = Product.Velocity, strongest = 20f).nearText())
        assertEquals("CC up to 0.98 within 15 km", m.copy(product = Product.Correlation, strongest = 0.98f).nearText())
        assertEquals("38 dBZ within 15 km of the radar", m.copy(position = null).nearText())
        assertEquals("KATX Seattle · Reflectivity · 20 min old, radar may be down", m.copy(scan = now.minusSeconds(1200)).statusText(now))
        assertEquals("Loading radar…", m.copy(scan = null, loading = true).nearText())
    }

    @Test
    fun alertsText() {
        val m = CarModel(katx, view = View(47.6, -122.3, 8.0), position = doubleArrayOf(47.6, -122.3))
        assertEquals("Checking alerts…", m.alertsText(now))
        assertEquals("Alerts need your location", m.copy(position = null).alertsText(now))
        assertEquals("No active alerts here", m.copy(alerts = emptyList()).alertsText(now))
        val a = CarAlerts.parse(res("/nws_alerts_wa_20261209.json"))
        assertEquals("12 alerts · ${a.first().event}", m.copy(alerts = a).alertsText(now))
    }

    @Test
    fun gesturesMoveTheMapAndStopFollowing() {
        val m = CarModel(katx, view = View(47.6, -122.3, 8.0), position = doubleArrayOf(47.6, -122.3))
        // Dragging the finger left (distance +100) moves the content left: the centre goes east.
        val panned = m.scroll(100f, 0f)
        assertTrue(panned.view.lon > m.view.lon)
        assertFalse(panned.following)
        // Recentre goes back to the car and resumes following.
        val back = panned.recentre()
        assertEquals(47.6, back.view.lat, 1e-9)
        assertTrue(back.following)
        // A pinch keeps the point under the fingers still.
        val focus = MapMath.fromScreen(m.view, 600.0, 120.0, 800, 480)
        val z = m.scale(600f, 120f, 2f, 800, 480)
        assertEquals(9.0, z.view.zoom, 1e-9)
        val after = MapMath.toScreen(z.view, focus[0], focus[1], 800, 480)
        assertEquals(600.0, after[0], 0.5)
        assertEquals(120.0, after[1], 0.5)
        // Nonsense factors are ignored; zoom stays in range.
        assertEquals(m, m.scale(1f, 1f, Float.NaN, 800, 480))
        assertEquals(MapMath.MAX_ZOOM, (1..10).fold(m) { a, _ -> a.zoomIn() }.view.zoom, 1e-9)
    }

    @Test
    fun mapCentresInTheVisibleArea() {
        val v = View(47.6, -122.3, 8.0)
        // The host's pane covers the left 300 px: the view's centre lands mid-way in the rest.
        val sv = CarMapPainter.surfaceView(v, 800, 480, 550.0, 240.0)
        val c = MapMath.toScreen(sv, v.lat, v.lon, 800, 480)
        assertEquals(550.0, c[0], 0.5)
        assertEquals(240.0, c[1], 0.5)
        val same = CarMapPainter.surfaceView(v, 800, 480, 400.0, 240.0)
        assertEquals(v.lat, same.lat, 1e-9)
        assertEquals(v.lon, same.lon, 1e-9)
    }

    @Test
    fun scaleBarPicksRoundDistances() {
        assertEquals(20.0, CarMapPainter.scaleKm(500.0, 50.0), 0.0)
        assertEquals(50.0, CarMapPainter.scaleKm(600.0, 100.0), 0.0)
        assertEquals(100.0, CarMapPainter.scaleKm(1200.0, 100.0), 0.0)
    }

    @Test
    fun aStormWhoseTrackReachesTheCarIsNamedInThePane() {
        val t3 = StormCell(
            "T3", 35.1777, -97.0662, 47f, 38f,
            listOf(TrackPoint(15, 35.2804, -96.9163), TrackPoint(30, 35.3877, -96.7925)),
        )
        val sc = StormCells(null, listOf(t3, StormCell("M9", 35.2682, -96.6143, null, null, emptyList())))
        val m = CarModel(site = null, view = View(35.3, -97.0, 8.0), storms = sc)
        assertNull("no position, no storm row", m.stormText(now))
        assertEquals(
            "Storm T3 reaches you in about 30 min, moving NE 38 kt",
            m.copy(position = doubleArrayOf(35.3877, -96.7925)).stormText(now),
        )
        assertEquals("Storm T3 is at your location, moving NE 38 kt", m.copy(position = doubleArrayOf(35.1777, -97.0662)).stormText(now))
        assertNull("a new cell heads nowhere", m.copy(position = doubleArrayOf(35.2682, -96.6143)).stormText(now))
        assertNotEquals(m, m.copy(storms = null))
        // A TVS within 40 km outranks the cell's track; a mesocyclone does not.
        val here = doubleArrayOf(35.3877, -96.7925)
        val spun = m.copy(position = here, storms = sc.copy(rotations = listOf(Rotation("MDA", 35.39, -96.79), Rotation("TVS", 35.4877, -96.7925))))
        assertEquals("Tornado vortex signature 11 km N", spun.stormText(now))
    }

    private val here = doubleArrayOf(47.6, -122.3)
    private fun alert(expires: Instant?) =
        CarAlert("a", "Tornado Warning", "h", "Extreme", "Immediate", "King, WA", expires, "", "")

    @Test
    fun aFailedCheckKeepsTheWarningAndItsAge() {
        val seen = CarModel(katx, view = View(47.6, -122.3, 8.0))
            .checkedAlerts(here, now, listOf(alert(now.plusSeconds(1800))), now)
        assertNull(seen.alertsNote(now))
        val later = now.plusSeconds(600)
        val failed = seen.checkedAlerts(here, later, null, later)
        assertEquals("1 alert · Tornado Warning", failed.alertsText(later))
        assertEquals("Last checked 10 min ago", failed.alertsNote(later))
        // It ends on time without a check to say so, and that is not an all-clear.
        val after = now.plusSeconds(1801)
        assertEquals("Could not check alerts", failed.alertsText(after))
        assertEquals("No active alerts here", failed.checkedAlerts(here, after, emptyList(), after).alertsText(after))
    }

    @Test
    fun aFailedCheckNeverReadsAsStillCheckingOrAsNoAlerts() {
        val m = CarModel(katx, view = View(47.6, -122.3, 8.0))
        val first = m.checkedAlerts(here, now, null, now)
        assertEquals("Could not check alerts", first.alertsText(now))
        assertEquals("Trying again every 2 minutes", first.alertsNote(now))
        // Twenty kilometres on, what was in effect back there is not what is in effect here.
        val away = m.checkedAlerts(here, now, listOf(alert(null)), now).checkedAlerts(doubleArrayOf(47.8, -122.3), now, null, now)
        assertEquals("Could not check alerts", away.alertsText(now))
        assertNull(away.alerts)
        // Location taken away: nothing is kept.
        assertEquals("Alerts need your location", first.checkedAlerts(null, null, null, now).alertsText(now))
    }

    @Test
    fun anOldFixIsNotCalledHere() {
        val m = CarModel(katx, view = View(47.6, -122.3, 8.0)).checkedAlerts(here, now, emptyList(), now)
        assertEquals("Storm tracks", m.lastRow(now).first)
        val later = now.plusSeconds(25 * 60)
        assertEquals("No active alerts", m.alertsText(later))
        assertEquals("For where you were 25 min ago", m.alertsNote(later))
        assertEquals("Location is old" to "Last known 25 min ago", m.lastRow(later))
    }

    @Test
    fun oldStormTracksAreDropped() {
        val cell = StormCell("T3", 47.6, -122.3, 47f, 38f, emptyList())
        val m = CarModel(katx, view = View(47.6, -122.3, 8.0), position = here, storms = StormCells(now, listOf(cell)))
        assertEquals("Storm T3 is at your location, moving NE 38 kt", m.lastRow(now).second)
        assertEquals("Not available now", m.lastRow(now.plusSeconds(16 * 60)).second)
        assertEquals("None tracked toward you", m.copy(storms = StormCells(now, emptyList())).lastRow(now).second)
    }
}
