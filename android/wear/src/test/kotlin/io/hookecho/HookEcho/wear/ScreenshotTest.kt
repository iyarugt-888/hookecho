package io.hookecho.HookEcho.wear

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.layout.Box
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.ComposeView
import androidx.wear.compose.material.MaterialTheme
import app.cash.paparazzi.DeviceConfig
import app.cash.paparazzi.Paparazzi
import com.android.resources.Density
import com.android.resources.ScreenRound
import org.junit.Rule
import org.junit.Test
import java.time.Instant

/**
 * The watch screens rendered off-device on a large round watch (456 × 456 px at 2× — the class
 * of the Pixel Watch 45 mm; no emulator is needed). The map is drawn from a real KATX N0B scan
 * (2026-12-09 17:27:21Z) rasterised by the same Rust code the watch runs
 * (`cargo run -p hookecho-lite --example watch_frame`), over real USGS tiles. `recordPaparazziRelease`
 * writes the images to `src/test/snapshots`.
 */
class ScreenshotTest {
    @Test fun faceGallery() {
        val rows = faceRows(io.hookecho.HookEcho.FaceCatalog.TABICO,
            FaceVersions(FaceVersion(6, "1.4"), null), true, null, {}, {})
        round { WatchList(rows, static = true) }
    }
    @Test fun updateFaceGallery() {
        val rows = faceRows(io.hookecho.HookEcho.FaceCatalog.TABICO,
            FaceVersions(FaceVersion(6, "1.4"), FaceVersion(5, "1.3")), true, null, {}, {})
        round { WatchList(rows.take(2), static = true) }
    }
    @Test fun smallUpdateFaceGallery() { smallRound(); updateFaceGallery() }
    @Test fun smallFaceGallery() { smallRound(); faceGallery() }
    @Test fun crownCalibration() {
        val rows = crownRows(CrownTuning(), CrownTuning(), "2 of 3 recognised", null, {}, {}, {})
        round { WatchList(rows.take(4), static = true) }
    }
    @Test fun crownRocking() {
        val rows = crownRows(CrownTuning(gesture = true), CrownTuning(gesture = true), "2 of 3 recognised", null, {}, {}, {})
        round { WatchList(rows.drop(4).take(4), static = true) }
    }
    @Test fun crownCalibrationKeep() {
        val rows = crownRows(CrownTuning(reversal = 2, gesture = true), CrownTuning(), "2 of 3 recognised", null, {}, {}, {})
        round { WatchList(rows.drop(7).take(3), static = true) }
    }
    @Test fun smallCrownCalibration() { smallRound(); crownCalibration() }
    @Test fun rainMaps() {
        round { WatchList(rainfallRows(view, "KATX", {}, {}).take(3), static = true) }
    }
    @Test fun smallRainMaps() { smallRound(); rainMaps() }
    @Test fun rainOutlooks() {
        round { WatchList(wpcRows(view, "KATX", {}).take(3), static = true) }
    }
    @Test fun smallRainOutlooks() { smallRound(); rainOutlooks() }
    @Test fun todayChance() {
        val hours = exampleToday().hours
        val series = ChartSeries("Chance", 0xff78dfff, hours.map { it.at }.toLongArray(), hours.map { it.pop?.toDouble() }, 3600)
        round(500) { ChartScreen("Chance", "NWS OUN", listOf(series), "%", 0, testHour + 7200, testHour, {}) }
    }
    @Test fun smallTodayChance() { smallRound(); todayChance() }
    @Test fun today() {
        round { WatchList(todayRows(testPoint,exampleToday(),WatchSettings(),testHour,null,WatchAlerts()){}.take(3),static=true) }
    }
    @Test fun smallToday(){smallRound();today()}
    @Test fun customTimeline() {
        val slots = RuleData(today = exampleToday()).evaluate(rulePresets.getValue("Rain or temp"), testHour)
        val rows = ruleTimelineRows(slots) {}
        round { WatchList(rows.take(3), static = true) }
    }
    @Test fun customTimelineSmall() { smallRound(); customTimeline() }
    @Test fun ruleEditor() = rulePreview(false)
    @Test fun ruleEditorSmall() { smallRound(); rulePreview(true) }
    private fun rulePreview(small: Boolean) {
        val rule = rulePresets.getValue("Rain or temp")
        val preview = RuleData(today = exampleToday()).evaluate(rule, testHour).first().reading
        val rows = ruleRows(0, rule, preview, "%") {}
        round { WatchList(rows.take(if (small) 2 else 3), static = true) }
    }

    @Test fun ruleConflict() = conflict()
    @Test fun ruleConflictSmall() { smallRound(); conflict() }
    private fun conflict() {
        val held = io.hookecho.HookEcho.RuleSlot(2, rulePresets.getValue("Gusts").json(), by = "phone", at = testHour)
        round { WatchList(conflictRows(0, held, rulePresets.getValue("Freezing"), {}, {}), static = true) }
    }

    @Test fun tileEditor() {
        val rows = tileRows(WatchSettings(), {}, TileActions(), {}, {}, TodayTile.render(exampleToday(), WatchSettings(), testHour))
        round { WatchList(rows.take(3), static = true) }
    }
    @Test fun tileEditorSmall() {
        smallRound()
        val rows = tileRows(WatchSettings(tileMetric = TileMetric.Wind), {}, TileActions(), {}, {})
        round { WatchList(rows.take(2), static = true) }
    }
    @Test fun tileTemperature() {
        val bitmap = TodayTile.render(exampleToday(), WatchSettings(tileMetric = TileMetric.Temperature, tileHours = 24), testHour)
        round { androidx.compose.foundation.Image(bitmap.asImageBitmap(), null, Modifier.fillMaxSize()) }
    }
    @Test fun tileTemperatureSmall() { smallRound(); tileTemperature() }
    @Test fun tileCursor() {
        val plot = TileMetric.Temperature.series(exampleToday(), testHour, WatchSettings(), 12)
        round(500) { ChartScreen(plot.title, "Issued " + stamp(testHour), listOf(plot.series),
            plot.unit, 0, testHour + 3600, testHour, {}, "Tile menu" to {}, tilePanel = true) }
    }
    @Test fun tileCursorSmall() { smallRound(); tileCursor() }
    @Test fun todayTile() {
        val bitmap=TodayTile.render(exampleToday(),WatchSettings(),testHour)
        round { androidx.compose.foundation.Image(bitmap.asImageBitmap(),null,Modifier.fillMaxSize()) }
    }
    @Test fun outingPlanner() {
        val rows = buildList<Row> {
            add { androidx.wear.compose.material.ListHeader { androidx.wear.compose.material.Text("Planner") } }
            outingRows(exampleToday().outings(testHour, 2, 24, true), 2, true, {}, {}, {})
        }
        round { WatchList(rows, static = true) }
    }

    @Test fun outingPlannerSmall() { smallRound(); outingPlanner() }

    @Test fun precipWindows() {
        val rows = buildList<Row> { precipRows(exampleToday().hours, 12, 40, true) {} }
        round { WatchList(rows.take(3), static = true) }
    }
    @Test fun smallPrecipWindows() { smallRound(); precipWindows() }
    @Test fun staleDailyTile() {
        val bitmap = TodayTile.render(exampleToday(), WatchSettings(), testHour + 10800)
        round { androidx.compose.foundation.Image(bitmap.asImageBitmap(), null, Modifier.fillMaxSize()) }
    }
    @Test fun smallTodayTile(){smallRound();todayTile()}

    @get:Rule
    val paparazzi = Paparazzi(
        deviceConfig = DeviceConfig.WEAR_OS_SMALL_ROUND.copy(
            screenWidth = 456,
            screenHeight = 456,
            xdpi = 320,
            ydpi = 320,
            density = Density.XHIGH,
            screenRound = ScreenRound.ROUND,
        ),
        theme = "android:Theme.DeviceDefault",
    )

    private val katx = Site("KATX", "Seattle", "WA", 48.1946, -122.4957)
    private val view = View(47.75, -122.25, 8.5)

    private fun res(name: String): Bitmap? =
        javaClass.getResourceAsStream(name)?.use { BitmapFactory.decodeStream(it) }

    /**
     * Render on the round screen, [settleMs] into the composition: a scrolling list positions its
     * items in an effect after the first frame, so a single frame at time zero shows none.
     */
    private fun round(settleMs: Long = 0, look: Look = Look(), scrolls: Boolean = false, content: @androidx.compose.runtime.Composable () -> Unit) {
        val view = ComposeView(paparazzi.context).apply {
            setContent {
                HookTheme(look) {
                    Box(Modifier.fillMaxSize().clip(CircleShape).background(Color.Black)) { content() }
                }
            }
        }
        // A scrolling list needs several frames before it shows anything: the last is the one to look at.
        if (scrolls) paparazzi.gif(view, end = settleMs, fps = 20) else paparazzi.snapshot(view, offsetMillis = settleMs)
    }

    @Test
    fun mapWithReadingOverTopo() {
        val frame = res("/katx_n0b_20261209_172721.png")!!
        val loop = Loop(katx, Product.Reflectivity, view, 456, 456, listOf(frame), listOf(Instant.parse("2026-12-09T17:27:21Z")))
        round {
            MapFace(
                settings = WatchSettings(),
                site = katx,
                here = doubleArrayOf(47.61, -122.33),
                view = view,
                loop = loop,
                frame = 0,
                tile = { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") },
                tilesVersion = 0,
                reading = Offset(330f, 300f) to "37.5 dBZ\n${whereText(MapMath.fromScreen(view, 330.0, 300.0, 456, 456), doubleArrayOf(47.61, -122.33), katx)}",
                status = "",
                onSettings = {},
                onToggleLoop = {},
                now = Instant.parse("2026-12-09T17:38:21Z"),
                clockText = "5:38 pm",
                alerts = WatchAlerts(area = alerts),
            )
        }
    }

    /** An old velocity loop, with the scale's ends named, and what a tap says over it. */
    private fun latePreview(width: Int, reading: String?) {
        val at = Instant.parse("2026-12-09T17:27:21Z")
        val now = at.plusSeconds(24 * 60)
        val loop = Loop(katx, Product.Velocity, view, 456, 456, listOf(res("/katx_n0b_20261209_172721.png")!!), listOf(at), listOf(.5f))
        round {
            MapFace(
                settings = WatchSettings(product = Product.Velocity), site = katx, here = null, view = view, loop = loop, frame = 0,
                tile = { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") }, tilesVersion = 0,
                reading = reading?.let { Offset(width * .7f, width * .66f) to it }, status = lateCaption(katx, Product.Velocity, "Delayed", at, now, 0, .5f),
                onSettings = {}, onToggleLoop = {}, now = now, clockText = "5:51 pm",
                legend = IntArray(48) { i -> if (i < 24) android.graphics.Color.rgb(0, 255 - i * 8, 90) else android.graphics.Color.rgb(60 + i * 4, 0, 30) },
            )
        }
    }
    @Test fun lateVelocity() = latePreview(456, "-32 kt inbound\nKATX ${WatchTime.time(Instant.parse("2026-12-09T17:27:21Z"))} · 12 km SW of you")
    private fun lateMark(width: Int) {
        val at = Instant.parse("2026-12-09T17:27:21Z")
        val m = RelayMark(RelayKind.Tornado, 47.6, -122.3, "Likely tornado signature", "score 0.82 · TDS on 3 tilts · rotation 48 kt")
        latePreview(width, relayText(Relayed("KATX", at, .5, at, listOf(m)), m, "12 km SW of you", at.plusSeconds(540)))
    }
    @Test fun lateRelayMark() = lateMark(456)
    @Test fun lateRelayMarkSmallLarge() { smallRound(1.24f); lateMark(384) }
    @Test fun lateVelocitySmallLarge() { smallRound(1.24f); latePreview(384, null) }

    @Test fun cursor() = cursorPreview(456)
    private fun cursorPreview(width: Int) {
        val frame = res("/katx_n0b_20261209_172721.png")!!
        val loop = Loop(katx, Product.Reflectivity, view, 456, 456, listOf(frame), listOf(Instant.parse("2026-12-09T17:27:21Z")))
        round {
            Box(Modifier.fillMaxSize()) {
                MapFace(
                    settings = WatchSettings(), site = katx, here = null, view = view, loop = loop, frame = 0,
                    tile = { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") }, tilesVersion = 0, reading = null, status = "",
                    onSettings = {}, onToggleLoop = {}, now = Instant.parse("2026-12-09T17:38:21Z"), clockText = "5:38 pm",
                )
                CrownOverlay(MapAction.PanY, view, width, "37.5 dBZ")
            }
        }
    }

    @Test
    fun smallCursor() {
        smallRound()
        cursorPreview(384)
    }

    @Test fun streetZoom() = streetPreview(456)
    @Test fun smallStreetZoom() { smallRound(); streetPreview(384) }

    private fun streetPreview(width: Int) {
        val ll = MapMath.unproject(10498.5 * 256, 22886.5 * 256, 16.0)
        val close = View(ll[0], ll[1], 17.0)
        round {
            Box(Modifier.fillMaxSize()) {
                MapBackdrop(close, Basemap.Topo, { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") })
                CrownOverlay(MapAction.Zoom, close, width, null)
            }
        }
    }

    @Test fun smallMapReports() { smallRound(); reportPreview(384) }
    @Test fun mapReportsPreview() = reportPreview(456)
    private fun reportPreview(width: Int) {
        // Layout fixtures only. Real reports in production come from the last observation lists.
        val reports = listOf(
            ReportPin(Offset(width / 2f - 86, width / 2f), MapReport(view, "12.3 ft", "", 1)),
            ReportPin(Offset(width / 2f + 60, width / 2f + 37), MapReport(view, "−12°C", "", 0)),
        )
        round {
            Box(Modifier.fillMaxSize()) {
                MapBackdrop(view, Basemap.Topo, { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") })
                ReportLayer(reports)
                CrownOverlay(MapAction.Zoom, view, width, null)
            }
        }
    }

    @Test fun retainedTiles() {
        val ll = MapMath.unproject(41.0 * 256, 89.0 * 256, 8.0)
        round {
            MapBackdrop(View(ll[0], ll[1], 7.99), Basemap.Topo, { _, _, _, _ -> null },
                { _, z, x, y -> if (z == 8) res("/tiles/${z}_${x}_$y.jpg") else null })
        }
    }

    @Test
    fun observations() {
        // KRQO fields from wxdata's METAR parser test, fixed preview time.
        val at = Instant.parse("2026-12-14T18:00:00Z")
        val report = testStation()
        round { WatchList(stationRows(stationOrigin, report, listOf(report), at.plusSeconds(600), SpeedUnit.Knots, {}, {}, {}, {}), static=true) }
    }
    // Layout-only stations and history for checking symbol spacing and chart gaps.
    @Test fun stationPlot(){
        val station=testStation()
        val rows=listOf(station,
            station.copy(point=View(35.68,-98.21,8.0),km=30.0,category="MVFR",direction=270.0,speed=25.0),
            station.copy(point=View(35.25,-97.82,8.0),km=29.5,category="IFR",direction=65.0,speed=15.0),
            station.copy(point=View(35.37,-98.38,8.0),km=36.1,category="LIFR",direction=190.0,speed=5.0))
        round { StationFace(stationOrigin,rows,0,stationTime.plusSeconds(600),SpeedUnit.Knots){} }
    }
    @Test fun smallStationPlot(){smallRound(); stationPlot()}
    @Test fun stationChart(){
        val history=listOf(8,7,6,5,2,1,0).map{testStation().copy(time=stationTime.minusSeconds(it*3600L),temp=34.0-it,dew=19.0+it*.25)}
        round { ChartScreen("KRQO","METAR · past 24h",StationField.Thermal.lines(history,SpeedUnit.Knots),"°C",1,null,null,{}) }
    }
    @Test fun smallStationChart(){smallRound(); stationChart()
    }

    @Test
    fun smallObservations() {
        smallRound()
        observations()
    }

    @Test
    fun radarSettings() {
        round {
            WatchList(settingsRows(WatchSettings(), katx, {}, {}, LocationActions(), {}, here = doubleArrayOf(47.61, -122.33)), static = true)
        }
    }

    @Test
    fun softwareUpdates() {
        // Illustrative state: Android asked to confirm although unattended install was requested.
        val t = Announcement(812, "0123456789abcdef0123456789abcdef01234567", "0.9.0", 90000)
        val u = UpdateUi(
            state = UpdateState(Phase.WaitingConfirm, "Android asked for confirmation", t, lastStatus = -1, lastStatusText = "PENDING_USER_ACTION"),
            config = UpdateConfig(auto = true, unattended = true),
            installed = "#800 · fedcba9 · 0.9.0 · code 90000",
            available = t,
            authorized = true,
            phoneConnected = true,
            sdk = 34,
        )
        round { WatchList(updateRows(u).take(6), static = true) }
    }

    // Real NWS alerts for Washington (2026-12-10): the Mason County Flood Warning polygon and twelve
    // zone-based alerts.
    private val alerts = NwsAlerts.parse(java.io.File("src/test/resources/nws_alerts_wa_20261210.json").readText())

    @Test
    fun locationSettings() {
        val manual = WatchSettings(locationMode = LocationMode.Manual, homeLat = 47.61, homeLon = -122.33)
        round {
            WatchList(settingsRows(manual, katx, {}, {}, LocationActions(), {}, alertCount = 13).drop(9).take(5), static = true)
        }
    }

    @Test
    fun mapWithWarningPolygon() {
        // Centred on the Mason County Flood Warning, radar off screen, no basemap: the polygon alone.
        round {
            MapFace(
                settings = WatchSettings(basemap = Basemap.None),
                site = katx,
                here = doubleArrayOf(47.31, -123.18),
                view = View(47.31, -123.2, 10.5),
                loop = null,
                frame = 0,
                tile = { _, _, _, _ -> null },
                tilesVersion = 0,
                reading = null,
                status = "",
                onSettings = {},
                onToggleLoop = {},
                now = Instant.parse("2026-12-10T18:00:00Z"),
                clockText = "10:00 am",
                alerts = WatchAlerts(here = alerts.filter { NwsAlerts.contains(it, 47.31, -123.18) }, area = alerts),
            )
        }
    }

    @Test
    fun alertsList() {
        round { WatchList(alertRows(WatchAlerts(area = alerts), Instant.parse("2026-12-10T18:00:00Z")) {}, static = true) }
    }

    @Test
    fun sitePicker() {
        val sites = Sites.parse(java.io.File("../../site/src/data/nexrad-sites.json").readText())
        round {
            WatchList(siteRows(sites, doubleArrayOf(47.61, -122.33), "KATX") {}, static = true)
        }
    }

    /** A 48 h temperature run in three models, read by the phone (values are illustrative). */
    private fun forecastLines(): List<ChartSeries> {
        val t0 = Instant.parse("2026-12-14T00:00:00Z").epochSecond
        val hours = (0..48 step 1).toList()
        fun line(label: String, color: Long, shift: Double, every: Int) = ChartSeries(
            label, color,
            hours.filter { it % every == 0 }.map { t0 + it * 3600L }.toLongArray(),
            hours.filter { it % every == 0 }.map { h -> 58 + shift + 14 * Math.sin((h - 9) / 24.0 * 2 * Math.PI) - h * 0.15 },
        )
        return listOf(
            line("HRRR", 0xFFFFA03C, 0.0, 1),
            line("NAM Nest", 0xFF50A5F5, -2.0, 1),
            line("GFS", 0xFF8CE68C, 1.5, 3),
        )
    }

    @Test
    fun modelSpread() {
        val lines = forecastLines().map { s ->
            ForecastLine("t2m", "Temp", "°F", 1, s.label, s.label, s.color, null,
                "done", null, s.times.size, s.times, s.values)
        }
        val now = lines.first().times.first()
        val rows = jumpRows(spreadJumps(lines, now, now), "°F", 1, "HRRR" to {}, {}, {})
        round { WatchList(rows, static = true) }
    }

    @Test fun modelSpreadSmall() { smallRound(); modelSpread() }

    @Test
    fun chartControls() {
        val rows = jumpRows(chartJumps(forecastLines(), null), "°F", 0, null, {}, {})
        round { WatchList(rows, static = true) }
    }

    @Test fun smallChartControls() { smallRound(); chartControls() }

    @Test
    fun forecastChartFromThePhone() {
        val t0 = Instant.parse("2026-12-14T00:00:00Z").epochSecond
        round(500) {
            ChartScreen(
                title = "Temperature (2 m)",
                subtitle = "3 models · 3 read",
                series = forecastLines(),
                unit = "°F",
                decimals = 0,
                startAt = t0 + 15 * 3600,
                now = t0 + 2 * 3600,
                onDismiss = {},
                action = "HRRR only" to {},
            )
        }
    }

    @Test
    fun phoneCellConsole() {
        val t0 = Instant.parse("2026-12-14T00:00:00Z").epochSecond
        val times = LongArray(12) { t0 + it * 300L }
        val cell = PhoneCell(
            id = "B2", lat = 47.9, lon = -122.1, severity = 72,
            attrs = mapOf("max_dbz" to 63.0, "vil" to 58.0, "top_kft" to 44.5, "hail_in" to 1.75, "mvt_deg" to 45.0, "mvt_kt" to 32.0),
            baseBelow = false, poh = 100, posh = 80, tvs = "TVS", meso = null, track = emptyList(),
            trendTimes = times,
            trends = mapOf(
                TrendKind.Reflectivity to times.indices.map { 50.0 + it * 1.2 },
                TrendKind.Vil to times.indices.map { 30.0 + it * 2.5 },
                TrendKind.Severity to times.indices.map { 20.0 + it * it * 0.4 },
            ),
        )
        round {
            WatchList(phoneCellRows(cell, katx, doubleArrayOf(47.6, -122.3), SpeedUnit.Knots, onTrend = {}, onShow = { _, _ -> }).take(5), static = true)
        }
    }

    /** The forecast tile from the real background forecast (HRRR 12Z, 2026-12-14, Oklahoma City). */
    @Test
    fun forecastTile() {
        val f = PhoneData.parseForecast(java.io.File("src/test/resources/phone_forecast_bg_okc.json").readText(), Instant.parse("2026-12-14T16:00:00Z"))
        val bmp = ForecastTile.render(f, ForecastTile.DEFAULT, Instant.parse("2026-12-14T17:00:00Z"), java.time.ZoneId.of("America/Chicago"), 456)
        round { androidx.compose.foundation.Image(bmp.asImageBitmap(), null, Modifier.fillMaxSize()) }
    }

    @Test
    fun archivePicker() {
        round(300) {
            ArchiveScreen(
                current = Instant.parse("2024-05-20T20:05:00Z"),
                onLoad = {}, onLive = {}, onDismiss = {},
                zone = java.time.ZoneId.of("America/Chicago"),
                now = Instant.parse("2026-12-14T18:00:00Z"),
            )
        }
    }

    @Test fun trackDetail() {
        val sc = StormCells.parse(javaClass.getResource("/nst_tlx_storms.txt")!!.readText())
        val cell = sc.cells.first { it.id == "T3" }
        val target = cell.track[1]
        val snap = TrackSnapshot(Site("KTLX", "Oklahoma City", "OK", 35.33, -97.28), sc.time!!, cell, false)
        val rows = snap.trackRows(snap.scan, doubleArrayOf(target.lat, target.lon), SpeedUnit.Knots,
            WatchAlerts(), { _, _ -> }, {}, {}, null, {})
        round { WatchList(rows.take(5), static=true) }
    }

    @Test fun trackDetailSmall() { smallRound(); trackDetail() }

    @Test fun stormImpact() {
        val sc = StormCells.parse(javaClass.getResource("/nst_tlx_storms.txt")!!.readText())
        val target = sc.cells.first { it.id == "T3" }.track[1]
        val rows = impactRows(sc, doubleArrayOf(target.lat, target.lon), sc.time!!) { _, _ -> }
        round { WatchList(rows.take(3), static=true) }
    }

    @Test fun smallStormImpact() { smallRound(); stormImpact() }

    @Test
    fun longPressMenu() {
        round {
            Box(Modifier.fillMaxSize()) {
                MapFace(
                    settings = WatchSettings(basemap = Basemap.None),
                    site = katx, here = null, view = view, loop = null, frame = 0,
                    tile = { _, _, _, _ -> null }, tilesVersion = 0, reading = null, status = "",
                    onSettings = {}, onToggleLoop = {}, now = Instant.parse("2026-12-10T18:00:00Z"), clockText = "10:00 am",
                )
                MapMenu(MapMenuState(Offset(150f, 200f), 47.75, -122.25, wheelMenu(WatchSettings()), index = 2), onPick = {}, onClose = {})
            }
        }
    }

    @Test
    fun dashboard() {
        round(500) {
            Dashboard(katx, WatchAlerts(area = alerts), null, Instant.parse("2026-12-10T18:00:00Z"), {}, {}, static = true)
        }
    }

    // The dashboard as the watch draws it, over the same Today fixture the tile tests use. The
    // storm cells are layout-only positions around that point.
    private fun glance(settings: WatchSettings = WatchSettings(), today: TodayData? = exampleToday(), warned: Boolean = true) {
        val now = Instant.ofEpochSecond(testHour)
        val cells = StormCells(now, listOf(StormCell("T3", testPoint.lat - .24, testPoint.lon - .32, 55f, 38f, emptyList())))
        val inForce = alerts.filter { it.event == "Flood Warning" }.take(1)
        round(500, settings.look()) {
            Dashboard(Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278), if (warned) WatchAlerts(here = inForce, area = inForce) else WatchAlerts(),
                null, now, {}, {}, settings = settings, today = today, storms = cells,
                here = doubleArrayOf(testPoint.lat, testPoint.lon), phone = "KTLX · 2 min ago", static = true)
        }
    }
    // The four top-level places as the watch opens them, the real scrolling list included.
    private val longWarning = """{"type":"FeatureCollection","features":[{"properties":{"id":"a","event":"%3${'$'}s",
        "headline":"","severity":"Extreme","urgency":"Immediate","areaDesc":"Oklahoma, OK","status":"Actual","messageType":"Alert",
        "sent":"%1${'$'}s","expires":"%2${'$'}s","description":"","instruction":""},"geometry":null}]}"""
    private fun danger(now: Instant, event: String) = NwsAlerts.parse(longWarning.format(now.minusSeconds(300), now.plusSeconds(2700), event)).also { check(it.size == 1) }
    private fun home(place: Home, warned: Boolean, known: Boolean = true, today: TodayData? = exampleToday(), event: String = "Severe Thunderstorm Warning") {
        val now = Instant.ofEpochSecond(testHour + 900)
        val storm = danger(now, event)
        val live = when {
            !known -> WatchAlerts(area = storm, areaAt = now, notice = "State only · OK")
            warned -> WatchAlerts(here = storm, area = storm, hereAt = now, areaAt = now)
            else -> WatchAlerts(hereAt = now, areaAt = now)
        }
        val here = doubleArrayOf(testPoint.lat, testPoint.lon).takeIf { known }
        val ktlx = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        round(500, scrolls = true) {
            when (place) {
                Home.Now -> Dashboard(ktlx, live, null, now, {}, {}, today = today, here = here, phone = "KTLX · 2 min ago")
                Home.Alerts -> HomeList(Home.Alerts, live, now, {}, alertRows(live, now) {})
                Home.Tools -> ToolsScreen(toolRows(null, now, {}) {}, live, now, {}, {})
                Home.Radar -> SettingsScreen(WatchSettings(), ktlx, {}, {}, LocationActions(), {}, null, here, {}, {}, phone = PhoneActions(now), alerts = live, home = {})
            }
        }
    }
    @Test fun homeNow() = home(Home.Now, false)
    @Test fun homeNowSmall() { smallRound(); home(Home.Now, false) }
    @Test fun homeNowWarned() = home(Home.Now, true)
    @Test fun homeNowWarnedSmallLarge() { smallRound(1.24f); home(Home.Now, true, event = "Extremely Dangerous Severe Thunderstorm Warning") }
    @Test fun homeNowNoLocation() = home(Home.Now, false, known = false, today = null)
    @Test fun homeNowNoLocationSmallLarge() { smallRound(1.24f); home(Home.Now, false, known = false, today = null) }
    @Test fun homeAlertsSmallLarge() { smallRound(1.24f); home(Home.Alerts, true) }
    @Test fun homeAlertsNone() = home(Home.Alerts, false)
    @Test fun homeTools() = home(Home.Tools, false)
    @Test fun homeToolsSmallLarge() { smallRound(1.24f); home(Home.Tools, true) }
    @Test fun homeSettingsSmall() { smallRound(); home(Home.Radar, false) }
    @Test fun dashboardGlance() = glance()
    @Test fun smallDashboardGlance() { smallRound(); glance() }
    /** With the dew point and wind a fuller METAR brings (fixture values, as the rest of it). */
    @Test fun dashboardFullReport() = glance(today = testSnapshot().let { snap ->
        snap.getJSONObject("station").getJSONArray("rows").getJSONObject(0).put("dew", 5).put("kmh", 24).put("dir", 170).put("gust", 41)
        TodayData.parse(testPoint, snap, testHour)
    })
    @Test fun dashboardGlanceEmpty() = glance(today = null, warned = false)
    @Test fun dashboardWarningFirst() = glance(WatchSettings(cards = listOf(DashCard.Alerts, DashCard.Now, DashCard.Storms), accent = Accent.Mint, compact = true))
    @Test fun dashboardCards() = round { WatchList(cardListRows(WatchSettings(cards = listOf(PinCard(1), DashCard.Now, DashCard.Rain)), {}, pinBoard()) {}.take(4), static = true) }
    @Test fun settingsIndexList() {
        val groups = settingsGroups(WatchSettings(), katx, {}, {}, LocationActions(), {}, alertCount = 13, here = doubleArrayOf(47.61, -122.33))
        round { WatchList(settingsIndex(groups) {}.drop(7), static = true) }
    }
    @Test fun lookSettings() {
        val groups = settingsGroups(WatchSettings(accent = Accent.Periwinkle), katx, {}, {}, LocationActions(), {})
        round(500, Look(Accent.Periwinkle)) { WatchList(groups.first { it.title == "App" }.rows.drop(3), static = true) }
    }
    @Test fun alertSettings() {
        val groups = settingsGroups(WatchSettings(), katx, {}, {}, LocationActions(), {}, alertCount = 13)
        round { WatchList(groups.first { it.title == "Alerts" }.rows.drop(2), static = true) }
    }
    @Test fun smallAlertSettings() { smallRound(); alertSettings() }
    @Test fun leavingByTheCrown() = round(500) { Box(Modifier.fillMaxSize()) { WatchList(alertRows(WatchAlerts(area = alerts), Instant.parse("2026-12-10T18:00:00Z")) {}, static = true); ExitArc(.6f) } }
    // Six frames of the one real KATX scan: the loop's place on the bezel, not six scans.
    private fun scanStep() {
        val frame = res("/katx_n0b_20261209_172721.png")!!
        val end = Instant.parse("2026-12-09T17:27:21Z")
        val loop = Loop(katx, Product.Reflectivity, view, 456, 456, List(6) { frame }, List(6) { end.minusSeconds((5L - it) * 300) })
        val table = IntArray(24) { android.graphics.Color.HSVToColor(floatArrayOf(240f - it * 10, .9f, .9f)) }
        round {
            Box(Modifier.fillMaxSize()) {
                MapFace(settings = WatchSettings(loop = false), site = katx, here = doubleArrayOf(47.61, -122.33), view = view, loop = loop, frame = 3,
                    tile = { _, z, x, y -> res("/tiles/${z}_${x}_$y.jpg") }, tilesVersion = 0, reading = null, status = "",
                    onSettings = {}, onToggleLoop = {}, now = end.plusSeconds(660), clockText = "5:38 pm", crownFrames = true,
                    alerts = WatchAlerts(area = alerts), legend = table)
                CrownOverlay(MapAction.Frames, view, 456, null)
            }
        }
    }
    @Test fun scanStepping() = scanStep()
    @Test fun smallScanStepping() { smallRound(); scanStep() }

    @Test
    fun smallDashboard() {
        smallRound()
        dashboard()
    }

    @Test
    fun smallCommands() {
        smallRound()
        longPressMenu()
    }

    @Test
    fun smallArchive() {
        smallRound()
        archivePicker()
    }

    @Test
    fun smallChart() {
        smallRound()
        forecastChartFromThePhone()
    }

    @Test
    fun savedPlaces() {
        val place = SavedPlace("KATX", 47.61, -122.33, 8.5)
        round {
            WatchList(savedRows(listOf(place), place.copy(lat = 47.75), listOf(katx), {}, {}), static = true)
        }
    }

    @Test
    fun smallSavedPlaces() {
        smallRound()
        savedPlaces()
    }

    @Test
    fun partialAlerts() {
        round {
            WatchList(alertRows(WatchAlerts(area = alerts, notice = "Point unavailable"),
                Instant.parse("2026-12-10T18:00:00Z")) {}, static = true, centre = 1)
        }
    }

    @Test fun alertsCheckedAndClear() {
        val now = Instant.parse("2026-12-10T18:00:00Z")
        round { WatchList(alertRows(WatchAlerts(hereAt = now.minusSeconds(240), areaAt = now), now) {}, static = true) }
    }
    @Test fun smallAlertsOverdue() {
        smallRound()
        val now = Instant.parse("2026-12-10T18:00:00Z")
        round { WatchList(alertRows(WatchAlerts(hereAt = now.minusSeconds(1800), areaAt = now.minusSeconds(1800)).active(now), now) {}, static = true) }
    }
    @Test
    fun compareModels() {
        round { WatchList(comparisonRows("cape") {}, static = true) }
    }

    @Test
    fun smallCompareModels() {
        smallRound()
        compareModels()
    }

    @Test
    fun smallPartialAlerts() {
        smallRound()
        partialAlerts()
    }

    @Test fun recentMaps() {
        val f=LocalFrame(WeatherKey(view,"KATX","hrrr","refc",run=1728000000L,lead=60),1728003600L,1728000000L)
        round { WatchList(recentRows(listOf(listOf(f.copy(valid=f.valid-3600,key=f.key.copy(lead=0)),f),listOf(f.copy(key=f.key.copy(field="temp"))))){},static=true) }
    }
    @Test fun smallRecentMaps(){ smallRound(); recentMaps() }
    @Test fun analysis() = round { WatchList(analysisRows("KATX") {}, static = true) }
    @Test fun pinnedAnalysis() = round { WatchList(analysisRows("KATX",MapShortcut("hrrr","refc")) {}, static = true) }
    @Test fun smallPinnedAnalysis() { smallRound(); pinnedAnalysis() }
    @Test fun smallAnalysis() { smallRound(); analysis() }

    // Synthetic instrument test only. No fixture data is compiled into the watch.
    private fun profile(which: String) {
        val levels = org.json.JSONArray()
        for (i in 0..24) levels.put(org.json.JSONArray(listOf(1000-i*35,i*500,24-i*3,20-i*4,5+i,i-6+kotlin.math.sin(i*.4)*6)))
        val body = org.json.JSONObject().put("levels",levels).put("valid",1728003600L)
        round { ProfilePlot(which,body) {} }
    }
    @Test fun savedProfiles() {
        val key = WeatherKey(view, "KATX", "nam-nest", "profile", "sounding", lead=18)
        val body = key.request().put("v",1).put("done",true).put("requestedRun",0)
            .put("run",1728000000L).put("valid",1728000000L+18*3600).put("now",1728000100L)
            .put("levels",plainsProfile().getJSONArray("levels")).put("indices",org.json.JSONObject())
        val profile = WeatherResult(key, body, true)
        round { WatchList(profileHistoryRows(listOf(profile)) {}, static=true) }
    }
    @Test fun smallSavedProfiles() { smallRound(); savedProfiles() }
    @Test fun shearLayers() = round { WatchList(layerRows(SoundingAnalysis.read(plainsProfile())),static=true) }
    @Test fun smallShearLayers() { smallRound(); shearLayers() }
    @Test fun motionPicker() = round { WatchList(motionRows(SoundingAnalysis.read(plainsProfile())){},static=true) }
    @Test fun smallMotionPicker(){smallRound(); motionPicker()}
    @Test fun freezingLevels() = round { WatchList(temperatureRows(SoundingAnalysis.read(plainsProfile())),static=true) }
    @Test fun smallFreezingLevels(){smallRound(); freezingLevels()}
    @Test fun motionPlot() = round { ProfilePlot("hodograph",plainsProfile(),StormVector.towards(55,25)){} }
    @Test fun smallMotionPlot(){smallRound(); motionPlot()}
    @Test fun thermal() = profile("thermal")
    @Test fun smallThermal() { smallRound(); thermal() }
    @Test fun hodograph() = profile("hodograph")
    @Test fun smallHodograph() { smallRound(); hodograph() }

    @Test fun validTimes() {
        val k = WeatherKey(view,"KATX","hrrr15","refc",run=Instant.parse("2026-12-09T16:00:00Z").epochSecond,lead=30)
        round { WatchList(listOf<Row>({ androidx.wear.compose.material.ListHeader { androidx.wear.compose.material.Text("Valid times") } }) + timeRows(k){}.drop(1),static=true,centre=1) }
    }
    @Test fun smallValidTimes() { smallRound(); validTimes() }

    @Test fun mapLayers() = round {
        WatchList(layerRows(null, null, null, false, {}, {}, {}, {}), static = true)
    }
    @Test fun smallMapLayers() { smallRound(); mapLayers() }
    @Test fun layeredRadar() = mapPattern("Time", layered = true)
    @Test fun smallLayeredRadar() { smallRound(); layeredRadar() }

    @Test fun stormLayerMenu() = round {
        WatchList(layerRows("storm", null, null, false, {}, {}, {}, {}), static = true)
    }
    @Test fun stormLayerMenuSmall() { smallRound(); stormLayerMenu() }
    @Test fun stormLayerSmall() { smallRound(); stormLayer() }
    @Test fun stormLayer() {
        // NOAA MRMS_MESH_00.50_20260518-230039, pixel peaks over central Kansas.
        val scan = Instant.parse("2026-05-18T23:00:39Z")
        val k = WeatherKey(View(38.3, -98.1, 8.0), "KICT", "storm", "mesh", run = scan.epochSecond)
        val bytes = java.io.ByteArrayOutputStream()
        val raw = checkNotNull(javaClass.getResourceAsStream("/mrms_mesh_20260518_230039.bin.gz"))
        java.util.zip.DeflaterOutputStream(bytes).use { out ->
            java.util.zip.GZIPInputStream(raw).use { it.copyTo(out) }
        }
        val packed = bytes.toByteArray()
        val body = k.request().put("v",1).put("done",true).put("requestedRun",k.run)
            .put("valid",k.run).put("run",0).put("now",k.run)
            .put("scale","linear").put("min",10).put("max",75).put("unit","mm")
            .put("projection","EPSG:3857").put("sha",digest(packed))
            .put("pixels",java.util.Base64.getEncoder().encodeToString(packed))
        val frame = WeatherResult(k, body, false)
        check(frame.indices.size == 65536 && frame.stormTarget != null)
        check(localFrame(body, k.run + 240)?.key == k)
        round { WeatherFace(k, Basemap.None, frame, "Pan E/W", null, null, {}, {},
            previewTime = scan.plusSeconds(240)) }
    }

    @Test fun goesInfrared() = infraredView(false)
    @Test fun goesInfraredClouds() = infraredView(true)
    @Test fun goesInfraredCloudsSmall() { smallRound(); infraredView(true) }

    private fun infraredView(illinois: Boolean) {
        // Derived NOAA ABI CMIPC M6C13 G19 s20263560101170, 2400x1400 grid over Oklahoma or Illinois.
        val scan = Instant.parse("2026-12-22T01:02:36Z")
        val k = if (illinois) WeatherKey(View(40.0, -90.0, 5.0), "KILX", "goes", "ir", run = scan.epochSecond)
            else WeatherKey(View(35.5, -97.5, 5.0), "KTLX", "goes", "ir", run = scan.epochSecond)
        val bytes = java.io.ByteArrayOutputStream()
        val prefix = if (illinois) "goes_ir_il" else "goes_ir"
        val raw = checkNotNull(javaClass.getResourceAsStream("/${prefix}_20261222_010236.bin.gz"))
        java.util.zip.DeflaterOutputStream(bytes).use { out ->
            java.util.zip.GZIPInputStream(raw).use { it.copyTo(out) }
        }
        val packed = bytes.toByteArray()
        val body = k.request().put("v",1).put("done",true).put("requestedRun",k.run)
            .put("valid",k.run).put("run",0).put("now",k.run).put("satellite","goes19")
            .put("scale","linear").put("min",-93.15).put("max",46.85).put("unit","°C")
            .put("projection","EPSG:3857").put("sha",digest(packed))
            .put("pixels",java.util.Base64.getEncoder().encodeToString(packed))
        val frame = WeatherResult(k, body, false)
        check(frame.indices.size == 65536 && frame.indices.any { it.toInt() != 0 })
        check(localFrame(body, k.run + 240)?.key == k)
        round { WeatherFace(k, Basemap.None, frame, "Pan E/W", null, null, {}, {},
            previewTime = scan.plusSeconds(240)) }
    }

    @Test fun goesInfraredSmall() { smallRound(); goesInfrared() }

    @Test fun rainScale() = mapPattern("Pan E/W", rain = true)
    @Test fun smallRainScale() { smallRound(); rainScale() }
    @Test fun rainAmounts() {
        val now = Instant.parse("2026-12-14T16:00:00Z")
        val f = PhoneData.parseForecast(java.io.File("src/test/resources/phone_forecast_bg_okc.json").readText(), now)!!
        val line = f.lines.single { it.product == "precip" }.hourlyPrecip()!!
        val series = line.rainChart(now.epochSecond, 12, true)!!
        round(500) {
            ChartScreen("HRRR · hour ending", "Run " + stamp(line.run!!.epochSecond), listOf(series),
                "mm", 1, now.epochSecond, now.epochSecond, {})
        }
    }
    @Test fun smallRainAmounts() { smallRound(); rainAmounts() }

    private fun mapPattern(mode: String, saved: String? = null, ruler: Boolean = false, layered: Boolean = false, rain: Boolean = false) {
        // Test pattern for palette, projection, timeline labels and round insets.
        val k = if (rain) WeatherKey(view, "KATX", "mrms", "qpe24h", run = Instant.parse("2026-12-14T00:00:00Z").epochSecond)
        else WeatherKey(view,"KATX","hrrr","temp",run=if (layered) Instant.parse("2026-12-09T17:00:00Z").epochSecond else 1728000000L,lead=120)
        val bytes = java.io.ByteArrayOutputStream()
        java.util.zip.DeflaterOutputStream(bytes).use { stream ->
            if (rain) {
                // NOAA MRMS Pass 2 over the Puget Sound region. This fixture includes the LUT.
                val raw = checkNotNull(javaClass.getResourceAsStream("/mrms_qpe24h_20261214_0000.bin.gz"))
                java.util.zip.GZIPInputStream(raw).use { it.copyTo(stream) }
            } else {
                stream.write(ByteArray(8))
                for (i in 2..255) stream.write(byteArrayOf(i.toByte(),60,(255-i).toByte(),-1))
                for (y in 0..255) for (x in 0..255) stream.write(2+(x+y)/3)
            }
        }
        val packed = bytes.toByteArray()
        val b = k.request().put("v",1).put("done",true).put("requestedRun",k.run)
            .put("valid",k.run+7200).put("now",k.run).put("min",-65).put("max",61.5)
            .put("unit","°C").put("projection","EPSG:3857").put("sha",digest(packed))
            .put("pixels",java.util.Base64.getEncoder().encodeToString(packed))
        if (rain) b.put("run",0).put("valid",k.run).put("scale","log").put("unit","mm").put("min",.25).put("max",250)
        val frame = WeatherResult(k,b,true)
        val radar = if (layered) {
            val at = Instant.parse("2026-12-09T17:27:21Z")
            val scan = Loop(katx, Product.Reflectivity, view, 456, 456, listOf(res("/katx_n0b_20261209_172721.png")!!), listOf(at))
            check(radarComparison(k,scan,at.epochSecond+900) == at)
            check(radarComparison(k,scan,at.epochSecond+901) == null)
            check(radarComparison(k.copy(field="refc"),scan,at.epochSecond) == null)
            check(radarComparison(k.copy(view=view.copy(zoom=9.0)),scan,at.epochSecond) == null)
            RadarContext(null,.85f,scan,{},{})
        } else null
        round { WeatherFace(k,Basemap.None,frame,mode,null,null,{},{},offlinePosition=saved,
            radar=radar,compareRadar=layered,previewTime=if(rain) Instant.ofEpochSecond(k.run+7200) else Instant.parse("2026-12-09T17:32:21Z"),
            rulerOrigin=if (ruler) MapMath.pan(k.view,100.0,-65.0) else null) }
    }
    @Test fun ruler() = mapPattern("Pan E/W", ruler=true)
    @Test fun smallRuler() { smallRound(); ruler() }
    @Test fun offlineMap() = mapPattern("Frames","3/6")
    @Test fun smallOfflineMap() { smallRound(); mapPattern("Pan E/W","1/1") }
    @Test fun forecastMap() = mapPattern("Time")
    @Test fun mapSample() = mapPattern("Pan E/W")
    @Test fun smallMapSample() { smallRound(); mapSample() }
    @Test fun smallForecastMap() { smallRound(); forecastMap() }

    @Test fun section() {
        val sweeps=org.json.JSONArray()
        for (i in 1..8) {
            val cut=org.json.JSONArray()
            for (j in 0..96) cut.put(org.json.JSONArray(listOf(i*(1+j*.05),65-kotlin.math.abs(j-48)-i*3)))
            sweeps.put(cut)
        }
        val b=org.json.JSONObject().put("section",sweeps).put("valid",1728003600L)
        round { ProfilePlot("section",b) {} }
    }
    @Test fun smallSection() { smallRound(); section() }

    @Test fun gaugeDetail() {
        val d = austinGauge()
        val rows = buildList<Row> {
            riverHeader(d.gauge.lid)
            addAll(gaugeDetails(d, d.gauge.time!! + 600, {}, {}))
        }
        round { WatchList(rows, static = true) }
    }
    @Test fun smallGaugeDetail() { smallRound(); gaugeDetail() }

    @Test fun floodMap() {
        val g = austinGauge().gauge
        val level = austinLevel()
        val shape = floodShape(waterFixture("extent"), g, level)
        round { FloodFace(g, level, shape, g.point, Basemap.None, "Stage", null, {}, {}) }
    }
    @Test fun smallFloodMap() { smallRound(); floodMap() }

    @Test fun hydrograph() {
        val h = hydro(waterFixture("history"))
        round { ChartScreen("ACRT2", "Stage · ft", h.lines(false, 168), "ft", 2, h.obs.last().at, null, {}) }
    }
    @Test fun smallHydrograph() { smallRound(); hydrograph() }
    @Test fun pinchTest() = round { WatchList(pinchRows(2, 1, null, WatchSettings(pinchSensitivity=2, pinchDouble=PinchAction.Select, pinchTriple=PinchAction.Back), {}, {}), static = true) }
    @Test fun smallPinchTest() { smallRound(); pinchTest() }

    private fun runs(field: PointField, seattle: Boolean = false, last: Int = 32): Pair<RunLine, RunLine> {
        val base = (if (seattle) Recorded.seattle else Recorded.okc).copy(field = field)
        fun line(run: Long, day: String, hours: IntRange) = RunLine(base.copy(run = run), hours.toList(), hours.associateWith {
            pointSample(base.copy(run = run), it, Recorded.files.getValue("${if (seattle) "rain" else "t2m"}-$day-%02d".format(it)))
        }, read = Recorded.NEW + 9000)
        return line(Recorded.NEW, "2026122700", (if (seattle) 1 else 0)..last) to line(Recorded.OLD, "2026122618", (if (seattle) 1 else 0)..if (seattle) 24 else 48)
    }
    private fun runChart(field: PointField, seattle: Boolean = false, compare: Boolean = true, status: String? = null, gap: Boolean = false) {
        var (line, pinned) = runs(field, seattle, if (seattle) 18 else 32)
        if (gap) line = line.copy(samples = line.samples - setOf(9, 10, 11), missing = mapOf(9 to "not published", 10 to "not published", 11 to "not published"))
        val hour = if (gap) 10 else 6
        round(500) {
            RunChart(ModelView(line.key.lat, line.key.lon, field = field), line, pinned.takeIf { compare }, status, WatchSettings(),
                Recorded.NEW + 9900, line.key.run + hour * 3600L, {}, {}) { emptyList() }
        }
    }
    /** Recorded HRRR runs, 00Z against 18Z, with one hour not published; and the one real KATX scan as a pinned product. */
    private fun pinBoard(lead: Int = 5, gap: Int = 9, run: Long = 0): PinBoard {
        val (line, ref) = runs(PointField.Temp, last = 17)
        val short = line.copy(published = (2..16).toList(), samples = line.samples.filterKeys { it in 2..16 && it != gap }, missing = mapOf(gap to "not published"), part = true)
        val model = ModelPin(1, ModelView(35.33, -97.6, "Home", lead = lead, run = run, pinRun = Recorded.OLD), before = false)
        val radar = RadarPin(2, "KATX", Product.Reflectivity, 0, 48.19, -122.5, 8.0)
        val scan = Snapshot.Meta("KATX", Product.Reflectivity, Instant.ofEpochSecond(pinNow - 420), 31f, 48.19, -122.5, level3Code = "N0B")
        return PinBoard(listOf(model, radar), mapOf(1 to ModelReading(short, ref, pinNow - 600)),
            mapOf(2 to (scan to res("/katx_n0b_20261209_172721.png"))), face = 1)
    }
    private val pinNow = Recorded.NEW + 9900
    private fun pins(board: PinBoard, settings: WatchSettings = WatchSettings(), now: Long = pinNow, order: List<Card> = listOf(DashCard.Alerts, PinCard(1), PinCard(2))) {
        val inForce = alerts.filter { it.event == "Flood Warning" }.take(1).map { it.copy(expires = Instant.ofEpochSecond(now + 3600)) }
        round(500, settings.look()) { Dashboard(katx, WatchAlerts(here = inForce, area = inForce), null, Instant.ofEpochSecond(now), {}, {}, static = true,
            settings = settings.copy(cards = order), here = doubleArrayOf(47.61, -122.33), board = board) }
    }
    @Test fun dashboardPins() = pins(pinBoard())
    @Test fun smallDashboardPins() { smallRound(); pins(pinBoard()) }
    @Test fun smallDashboardPinsMissing() { smallRound(); pins(pinBoard(lead = 9)) }
    @Test fun smallDashboardPinsLarge() { smallRound(1.24f); pins(pinBoard()) }
    @Test fun smallDashboardRadarPin() { smallRound(); pins(pinBoard(), order = listOf(PinCard(2), PinCard(1))) }
    @Test fun dashboardPinDated() = pins(pinBoard(run = Recorded.NEW), now = pinNow + 5 * 86400)
    @Test fun smallCardMoves() { smallRound(); round(500) { WatchList(cardRows(PinCard(1), WatchSettings(cards = listOf(PinCard(2), PinCard(1), DashCard.Now)), {}, pinBoard()) {}, static = true) } }

    /** A newer run on its way under the last comparison, a change under the pin's own threshold, and the queue. */
    private fun busyBoard(power: PinPower = PinPower()): PinBoard {
        val b = pinBoard()
        val pin = b.pins[0] as ModelPin
        val held = b.models.getValue(1)
        val at = Recorded.NEW + 10800
        val lead = pin.view.lead
        val fresh = ModelReading(held.line.copy(key = held.line.key.copy(run = at), published = listOf(lead), samples = mapOf(lead to held.line.samples.getValue(lead + 3)), missing = emptyMap()), null, pinNow)
        val more = pin.copy(id = 3, view = pin.view.copy(place = "Seattle", field = PointField.Rain))
        return PinBoard(listOf(pin.copy(worth = 10 / 1.8), b.pins[1], more), b.models, b.scans, 1, coming = mapOf(1 to fresh), power = power, tasks = listOf(
            PinTask(1, TaskState.Reading, true, pinNow, PinStage.Comparison), PinTask(2, TaskState.Queued, true, pinNow),
            PinTask(3, TaskState.Failed, true, pinNow, why = "No connection")).associateBy { it.id })
    }
    @Test fun dashboardPinComing() = pins(busyBoard())
    @Test fun smallDashboardPinComing() { smallRound(); pins(busyBoard()) }
    private fun queue(b: PinBoard) = round(500) { WatchList(queueRows(b, pinNow), static = true) }
    @Test fun pinQueue() = queue(busyBoard())
    @Test fun smallPinQueue() { smallRound(); queue(busyBoard()) }
    @Test fun smallPinQueueSaver() { smallRound(); queue(PinBoard(pinBoard().pins, pinBoard().models, power = PinPower(saver = true))) }

    private fun modelTile(board: PinBoard?, warning: String?, at: Long = pinNow, scale: Float = 1f) {
        val pin = board?.pins?.first() as ModelPin?
        val b = PinTile.render(pin?.glance(board!!.models[1], WatchSettings(), at), warning, WatchSettings(), scale)
        round { androidx.compose.foundation.Image(b.asImageBitmap(), null, Modifier.fillMaxSize()) }
    }
    @Test fun modelTile() = modelTile(pinBoard(), null)
    @Test fun modelTileWarned() = modelTile(pinBoard(), "Severe Thunderstorm Warning")
    @Test fun smallModelTileWarned() { smallRound(); modelTile(pinBoard(), "Flood Warning") }
    @Test fun smallModelTileMissing() { smallRound(); modelTile(pinBoard(lead = 9), "Flood Warning") }
    @Test fun smallModelTileLarge() { smallRound(); modelTile(pinBoard(), "Severe Thunderstorm Warning", scale = 1.24f) }
    @Test fun modelTileStale() = modelTile(pinBoard(), null, at = pinNow + 8 * 3600)
    @Test fun smallModelTileDated() { smallRound(); modelTile(pinBoard(run = Recorded.NEW), "Hurricane Force Wind Warning", at = pinNow + 5 * 86400) }
    @Test fun modelTileUnpinned() = modelTile(null, null)
    /** The picker's picture is the tile itself over the recorded runs: written out for the resource when asked. */
    @Test fun modelTilePreview() {
        val out = System.getenv("TILE_PREVIEW") ?: return
        java.io.File(out).outputStream().use {
            val b = pinBoard()
            PinTile.render((b.pins[0] as ModelPin).glance(b.models[1], WatchSettings(), pinNow), null, WatchSettings()).compress(Bitmap.CompressFormat.PNG, 100, it)
        }
    }
    private val shelf = listOf(ModelView(35.33, -97.6, "Home", lead = 12, pinRun = Recorded.OLD, name = "Home temperature"),
        ModelView(47.6, -122.3, "Seattle", PointModel.Hrrr, PointField.Rain, 6, name = "Seattle rain"))
    @Test fun runFavorites() { smallRound(); round(500) { WatchList(modelHome(shelf[0], shelf, { _, _ -> }, {}), static = true) } }
    @Test fun runAlone() = runChart(PointField.Temp, compare = false)
    @Test fun runChange() = runChart(PointField.Temp)
    @Test fun smallRunChange() { smallRound(); runChange() }
    @Test fun runChangeGap() { smallRound(); runChart(PointField.Temp, gap = true) }
    @Test fun runChangeRain() = runChart(PointField.Rain, seattle = true)
    @Test fun runChangeRejected() = runChart(PointField.Total, seattle = true)
    @Test fun runOffline() { smallRound(); runChart(PointField.Temp, status = "No connection · read 3 h ago") }

    private fun smallRound(text: Float = 1f) {
        paparazzi.unsafeUpdateConfig(deviceConfig = DeviceConfig.WEAR_OS_SMALL_ROUND.copy(
            screenWidth = 384, screenHeight = 384, xdpi = 320, ydpi = 320, density = Density.XHIGH, screenRound = ScreenRound.ROUND, fontScale = text,
        ))
    }
}
