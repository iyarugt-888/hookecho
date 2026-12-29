package io.hookecho.HookEcho.wear

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.time.Instant

/** The watch's Android-free logic: map math, bucket keys, sites, settings and readings. */
class WearLogicTest {
    private val originalZone = java.util.TimeZone.getDefault()
    @org.junit.Before fun fixtureZone() = java.util.TimeZone.setDefault(java.util.TimeZone.getTimeZone("UTC"))
    @org.junit.After fun restoreZone() = java.util.TimeZone.setDefault(originalZone)

    private val tlx = View(35.333, -97.278, 8.0)

    @Test
    fun projectAndUnprojectRoundTrip() {
        val p = MapMath.project(35.333, -97.278, 8.5)
        val ll = MapMath.unproject(p[0], p[1], 8.5)
        assertEquals(35.333, ll[0], 1e-9)
        assertEquals(-97.278, ll[1], 1e-9)
    }

    @Test
    fun aDragMovesTheMapWithTheFinger() {
        // Dragging right by 100 px moves the content right: the centre moves west.
        val moved = MapMath.pan(tlx, 100.0, 0.0)
        assertTrue(moved.lon < tlx.lon)
        assertEquals(tlx.lat, moved.lat, 1e-9)
        // The old centre is now 100 px right of the middle.
        val s = MapMath.toScreen(moved, tlx.lat, tlx.lon, 450, 450)
        assertEquals(325.0, s[0], 1e-6)
        assertEquals(225.0, s[1], 1e-6)
        // And fromScreen inverts toScreen.
        val back = MapMath.fromScreen(moved, s[0], s[1], 450, 450)
        assertEquals(tlx.lon, back[1], 1e-9)
    }

    @Test
    fun zoomIsClampedToWhatTheProductCanShow() {
        assertEquals(MapMath.MAX_ZOOM, MapMath.zoomBy(tlx, 99.0).zoom, 0.0)
        assertEquals(MapMath.MIN_ZOOM, MapMath.zoomBy(tlx, -99.0).zoom, 0.0)
    }

    @Test
    fun tilesCoverTheRoundScreenAtFractionalZoom() {
        val v = tlx.copy(zoom = 8.5)
        val tiles = MapMath.tiles(v, 450, 450)
        assertTrue(tiles.all { it.z == 8 && it.size == 256.0 * Math.pow(2.0, 0.5) })
        // Every screen corner falls inside some tile.
        for ((x, y) in listOf(0.0 to 0.0, 449.0 to 0.0, 0.0 to 449.0, 449.0 to 449.0, 225.0 to 225.0)) {
            assertTrue(tiles.any { x >= it.left && x < it.left + it.size && y >= it.top && y < it.top + it.size })
        }
    }

    @Test
    fun bucketKeysParseAndSitesMapToTheBucketsCodes() {
        assertEquals(Instant.parse("2026-08-27T18:30:40Z"), Level3.timeOf("TLX_N0B_2026_08_27_18_30_40"))
        assertNull(Level3.timeOf("TLX_N0B_garbage"))
        assertEquals("TLX", Level3.bucketSite("KTLX"))
        assertEquals("HMO", Level3.bucketSite("PHMO"))
        assertEquals("JUA", Level3.bucketSite("TJUA"))
        val urls = Level3.listUrls("KTLX", Product.Velocity, Instant.parse("2026-12-09T17:10:00Z"))
        assertEquals(
            "${Level3.BUCKET}/?list-type=2&prefix=TLX_N0G_2026_12_09&start-after=TLX_N0G_2026_12_09_15",
            urls[0],
        )
        assertTrue(urls[1].endsWith("prefix=TLX_N0G_2026_12_08"))
        val xml = "<ListBucketResult><Contents><Key>TLX_N0B_2026_12_09_17_01_02</Key></Contents>" +
            "<Contents><Key>TLX_N0B_2026_12_09_17_05_44</Key></Contents></ListBucketResult>"
        assertEquals(listOf("TLX_N0B_2026_12_09_17_01_02", "TLX_N0B_2026_12_09_17_05_44"), Level3.parseKeys(xml))
    }

    @Test
    fun theRegistryGivesNexradSitesOnlyAndNearestIsNearest() {
        val json = File("../../site/src/data/nexrad-sites.json").readText()
        val sites = Sites.parse(json)
        assertTrue(sites.size > 140)
        assertTrue(sites.none { it.id.startsWith("T") && it.id != "TJUA" })
        val near = Sites.nearest(sites, 35.2, -97.4, 3)
        assertEquals("KTLX", near.first().id)
    }

    @Test
    fun readingsSayWhatTheGateHolds() {
        assertEquals("42.5 dBZ", formatReading(42.5f, Product.Reflectivity, SpeedUnit.Knots))
        assertEquals("-39 kt inbound", formatReading(-20f, Product.Velocity, SpeedUnit.Knots))
        assertEquals("20 m/s outbound", formatReading(20f, Product.Velocity, SpeedUnit.MetresPerSecond))
        assertEquals("Range folded", formatReading(Float.POSITIVE_INFINITY, Product.Velocity, SpeedUnit.Knots))
        assertEquals("Below threshold", formatReading(Float.NEGATIVE_INFINITY, Product.Reflectivity, SpeedUnit.Knots))
        assertEquals("No data", formatReading(Float.NaN, Product.Reflectivity, SpeedUnit.Knots))
        assertEquals("CC 0.97", formatReading(0.97f, Product.Correlation, SpeedUnit.Knots))
    }

    @Test
    fun settingsChipsCycleAndTheSnapshotRoundTrips() {
        assertEquals(10, cycle(WatchSettings.FRAME_CHOICES, 6))
        assertEquals(4, cycle(WatchSettings.FRAME_CHOICES, 10))
        assertEquals(Basemap.Relief, cycle(Basemap.entries, Basemap.Topo))
        val m = Snapshot.Meta("KTLX", Product.Reflectivity, Instant.parse("2026-12-09T17:05:44Z"), 38.5f, 35.2, -97.4)
        assertEquals(m, Snapshot.Meta.parse(m.toJson()))
        val none = m.copy(strongest = null)
        assertEquals(none, Snapshot.Meta.parse(none.toJson()))
        assertEquals("—", strongestText(none, SpeedUnit.Knots))
        assertEquals("KTLX · REF · 4 min ago", tileCaption(m, Instant.parse("2026-12-09T17:10:00Z")))
    }

    // A real api.weather.gov area=WA response (2026-12-10), trimmed of zone lists: one Flood
    // Warning with its own polygon over Mason County, twelve zone-based watches and advisories.
    private val wa = NwsAlerts.parse(File("src/test/resources/nws_alerts_wa_20261210.json").readText())

    @Test
    fun locationIsAutomaticByHandOrOff() {
        val fix = doubleArrayOf(47.61, -122.33)
        val auto = WatchSettings()
        assertEquals(LocationMode.Auto, auto.locationMode)
        assertTrue(auto.home(fix)!!.contentEquals(fix))
        assertNull("no fix yet", auto.home(null))
        // By hand: the set point, whatever the watch thinks; nothing until one is set.
        val manual = auto.copy(locationMode = LocationMode.Manual, homeLat = 35.33, homeLon = -97.28)
        assertTrue(manual.home(fix)!!.contentEquals(doubleArrayOf(35.33, -97.28)))
        assertNull(auto.copy(locationMode = LocationMode.Manual).home(fix))
        assertTrue(manual.useLocation)
        // Off: never "me", even with a fix.
        val off = auto.copy(locationMode = LocationMode.Off)
        assertNull(off.home(fix))
        assertTrue(!off.useLocation)
        // The settings chip cycles through all three.
        assertEquals(LocationMode.Manual, cycle(LocationMode.entries, LocationMode.Auto))
        assertEquals(LocationMode.Auto, cycle(LocationMode.entries, LocationMode.Off))
        assertEquals("47.61, -122.33", formatPoint(47.61, -122.33))
        assertEquals("not set", formatPoint(Double.NaN, Double.NaN))
    }

    @Test
    fun realAlertsKeepTheirPolygonsAndRankWarningsFirst() {
        assertEquals(13, wa.size)
        val flood = wa.single { it.polygons.isNotEmpty() }
        assertEquals("Flood Warning", flood.event)
        assertEquals(7, flood.polygons.single().size)
        // [lat, lon] order, not GeoJSON's [lon, lat].
        assertEquals(47.33, flood.polygons.single()[0][0], 1e-9)
        assertEquals(-123.1, flood.polygons.single()[0][1], 1e-9)
        assertTrue("inside the warning", NwsAlerts.contains(flood, 47.31, -123.18))
        assertTrue("Seattle is outside it", !NwsAlerts.contains(flood, 47.61, -122.33))
        // Most serious first: the Severe warnings, then the Moderate advisories, Minor last.
        val ranked = NwsAlerts.rank(wa)
        assertEquals("Severe", ranked.first().severity)
        assertEquals("Coastal Flood Advisory", ranked.last().event)
        // Only the polygon is drawn; "here" alerts come first and are not listed twice.
        val alerts = WatchAlerts(here = listOf(wa[9]), area = wa)
        assertEquals(listOf(flood), alerts.drawn)
        assertEquals(13, alerts.all.size)
        assertEquals(wa[9].id, alerts.all.first().id)
        assertEquals(0xFF00FF00.toInt(), NwsAlerts.color(flood.event))
    }

    @Test
    fun aReadingSaysHowFarAndWhichWayFromYou() {
        assertEquals("N", compass(47.0, -122.0, 48.0, -122.0))
        assertEquals("SW", compass(47.0, -122.0, 46.5, -122.7))
        assertEquals("E", compass(47.0, -122.0, 47.0, -121.0))
        val katx = Site("KATX", "Seattle", "WA", 48.1946, -122.4957)
        // 0.5 deg of latitude north of Seattle is about 56 km.
        assertEquals("56 km N of you", whereText(doubleArrayOf(48.11, -122.33), doubleArrayOf(47.61, -122.33), katx))
        assertEquals("at your location", whereText(doubleArrayOf(47.61, -122.33), doubleArrayOf(47.61, -122.33), katx))
        assertTrue(whereText(doubleArrayOf(47.61, -122.33), null, katx).endsWith("km from KATX"))
    }

    @Test
    fun aMissingTileFallsBackToTheNearestHeldAncestor() {
        val held = setOf(Triple(6, 10, 22))
        // z8 tile 42,89 is the (2, 1) cell of a 4 × 4 split of z6 tile 10,22.
        val got = MapMath.ancestor(8, 42, 89, 4) { z, x, y -> if (Triple(z, x, y) in held) "z$z" else null }!!
        assertEquals("z6", got.first)
        assertEquals(MapMath.Part(4, 2, 1), got.second)
        assertNull(MapMath.ancestor(8, 42, 89, 1) { z, x, y -> if (Triple(z, x, y) in held) "z$z" else null })
        assertNull(MapMath.ancestor(0, 0, 0, 4) { _, _, _ -> "never asked" })
    }

    @Test
    fun theSnapshotCarriesTheAlertAndOldOnesStillRead() {
        val m = Snapshot.Meta("KATX", Product.Reflectivity, Instant.parse("2026-12-10T18:00:00Z"), 31f, 47.61, -122.33, "Flood Warning")
        assertEquals(m, Snapshot.Meta.parse(m.toJson()))
        val old = """{"site":"KATX","velocity":false,"scan":"2026-12-10T18:00:00Z","strongest":null,"homeLat":47.61,"homeLon":-122.33}"""
        assertNull(Snapshot.Meta.parse(old)!!.alert)
        assertEquals(Product.Reflectivity, Snapshot.Meta.parse(old)!!.product)
        assertEquals(Product.Velocity, Snapshot.Meta.parse(old.replace("\"velocity\":false", "\"velocity\":true"))!!.product)
    }

    @Test
    fun productsStepAndOldVelocitySwitchesMigrate() {
        assertEquals(Product.Velocity, Product.Reflectivity.next())
        assertEquals(Product.Correlation, Product.Velocity.next())
        assertEquals(Product.Hydrometeor, Product.Correlation.next())
        assertEquals(Product.EchoTops, Product.Hydrometeor.next())
        assertEquals(Product.Reflectivity, Product.RainTotal.next())
        assertEquals(Product.Velocity, Product.saved(null, legacyVelocity = true))
        assertEquals(Product.Reflectivity, Product.saved(null, legacyVelocity = false))
        assertEquals(Product.Correlation, Product.saved("Correlation", legacyVelocity = true))
        assertTrue(Level3.listUrls("KTLX", Product.Correlation, Instant.parse("2026-12-09T17:10:00Z"))[0].contains("TLX_N0C_"))
    }

    @Test
    fun stormCellsFromARealNstProductParseAndFindTheOneHeadingHere() {
        // The Rust core's text for KTLX NST 2020-03-31 00:02:54Z
        // (`cargo run -p hookecho-lite --example storm_text`).
        val text = javaClass.getResource("/nst_tlx_storms.txt")!!.readText()
        val sc = StormCells.parse(text)
        assertEquals(Instant.parse("2020-03-31T00:02:54Z"), sc.time)
        assertEquals(10, sc.cells.size)
        val g9 = sc.cells.first { it.id == "G9" }
        assertEquals(51f, g9.towardDeg)
        assertEquals(44f, g9.speedKt)
        assertEquals(listOf(15, 30, 45, 60), g9.track.map { it.minutes })
        val m9 = sc.cells.first { it.id == "M9" }
        assertNull(m9.towardDeg)
        assertTrue(m9.track.isEmpty())
        // A point on T3's 30-minute forecast position: T3 gets there in about 30 minutes.
        val t3at30 = sc.cells.first { it.id == "T3" }.track[1]
        val near = sc.heading(t3at30.lat, t3at30.lon)!!
        assertEquals("T3", near.cell.id)
        assertEquals(30, near.minutes)
        assertEquals("Storm T3 in 30 min", approachText(near))
        val here = doubleArrayOf(t3at30.lat, t3at30.lon)
        assertEquals(
            "Storm T3 · moving NE 38 kt\nNear you in about 30 min",
            stormText(near.cell, sc, here, SpeedUnit.Knots),
        )
        assertEquals("Storm G9 · moving NE 23 m/s", stormText(g9, sc, here, SpeedUnit.MetresPerSecond))
        assertEquals("Storm M9 · new, no motion yet", stormText(m9, sc, null, SpeedUnit.Knots))
        // A new cell never "heads" anywhere, and nowhere near the cells there is nothing.
        assertNull(sc.heading(m9.lat, m9.lon, km = 0.5))
        assertNull(sc.heading(47.6, -122.3))
        assertEquals("N", compassName(359f))
        assertEquals("SW", compassName(-135f))
    }

    @Test
    fun theSnapshotCarriesAStormHeadingHome() {
        val m = Snapshot.Meta("KTLX", Product.Reflectivity, Instant.parse("2026-12-10T18:00:00Z"), 31f, 35.3, -97.2, null, "Storm T3 in 30 min")
        assertEquals(m, Snapshot.Meta.parse(m.toJson()))
        val old = """{"site":"KATX","product":"Reflectivity","scan":"2026-12-10T18:00:00Z","strongest":null,"homeLat":47.61,"homeLon":-122.33,"alert":null}"""
        assertNull(Snapshot.Meta.parse(old)!!.storm)
    }

    @Test
    fun rotationsFromARealNmdProductParseAndATvsNearHomeLeadsTheTile() {
        // `--example storm_text` over KTLX NMD from the same volume: one MDA detection.
        val nmd = StormCells.parse(javaClass.getResource("/nmd_tlx_rotations.txt")!!.readText())
        assertTrue(nmd.cells.isEmpty())
        assertEquals(1, nmd.rotations.size)
        val mda = nmd.rotations[0]
        assertEquals("MDA", mda.kind)
        assertFalse(mda.tornadic)
        assertEquals("Mesocyclone (MDA)", mda.label)
        val cells = StormCells.parse(javaClass.getResource("/nst_tlx_storms.txt")!!.readText())
        val both = cells.copy(rotations = nmd.rotations)
        val t3at30 = cells.cells.first { it.id == "T3" }.track[1]
        // A mesocyclone is not named on the tile; the cell heading home is.
        assertEquals("Storm T3 in 30 min", tileStormLine(both, t3at30.lat, t3at30.lon))
        // A TVS 0.1° north of home is named first, with distance and direction.
        val tvs = both.copy(rotations = listOf(Rotation("TVS", t3at30.lat + 0.1, t3at30.lon)))
        assertTrue(tvs.rotations[0].tornadic)
        assertEquals("TVS 11 km N", tileStormLine(tvs, t3at30.lat, t3at30.lon))
        assertNull(tileStormLine(tvs, 47.6, -122.3))
    }

    @Test
    fun tiltsNameTheBucketCodeAndClampToWhatTheProductHas() {
        assertEquals("N0B", Product.Reflectivity.codeAt(0))
        assertEquals("N3B", Product.Reflectivity.codeAt(3))
        assertEquals("N1G", Product.Velocity.codeAt(3))
        assertEquals("N2H", Product.Hydrometeor.codeAt(2))
        val s = WatchSettings(product = Product.Velocity, tilt = 3)
        assertEquals(1, s.shownTilt)
        assertEquals("N1G", s.code)
        assertEquals("Lowest tilt", tiltLabel(0))
        assertEquals("Tilt 3", tiltLabel(2))
        assertTrue(Level3.listUrls("KTLX", "N2C", Instant.parse("2026-12-09T17:10:00Z"))[0].contains("TLX_N2C_"))
    }

    @Test
    fun precipitationTypeReadsAsItsClassAndCaptionsNameTheTilt() {
        assertEquals("Rain", formatReading(60f, Product.Hydrometeor, SpeedUnit.Knots))
        assertEquals("Large hail", formatReading(110f, Product.Hydrometeor, SpeedUnit.Knots))
        assertEquals("Unclassified", formatReading(0f, Product.Hydrometeor, SpeedUnit.Knots))
        assertTrue(Hydrometeor.isWeather(40))
        assertTrue(!Hydrometeor.isWeather(10) && !Hydrometeor.isWeather(140))
        val site = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        val t = Instant.parse("2026-12-10T19:16:50Z")
        assertEquals("KTLX · HC T2 · 7:16 pm · 4 min", caption(site, Product.Hydrometeor, t, t.plusSeconds(240), 1))
        assertEquals("KTLX · REF · 7:16 pm · 4 min", caption(site, Product.Reflectivity, t, t.plusSeconds(240)))
    }

    @Test
    fun warningNotificationsTellEachNewWarningOnceAndForgetEndedOnes() {
        fun a(id: String, event: String, severity: String = "Severe") =
            Alert(id, event, "", severity, "Immediate", "Oklahoma", null, "", "")
        val tor = a("t1", "Tornado Warning", "Extreme")
        val watch = a("w1", "Tornado Watch")
        val svr = a("s1", "Severe Thunderstorm Warning")
        val first = WarningNotifier.fresh(listOf(watch, svr, tor), emptySet())
        assertEquals(listOf("t1", "s1"), first.map { it.id })
        val seen = WarningNotifier.keep(listOf(watch, svr, tor), emptySet(), first)
        assertEquals(setOf("t1", "s1"), seen)
        assertTrue(WarningNotifier.fresh(listOf(watch, svr, tor), seen).isEmpty())
        // The tornado warning ends; it is forgotten, and a new one with a new id tells again.
        val later = WarningNotifier.keep(listOf(svr), seen, emptyList())
        assertEquals(setOf("s1"), later)
        assertEquals(listOf("t2"), WarningNotifier.fresh(listOf(svr, a("t2", "Tornado Warning")), later).map { it.id })
        assertEquals("Tornado Warning" to "No end time given · Oklahoma", WarningNotifier.text(tor))
    }

    @Test
    fun theCrownStepsOncePerDetentKeepsSlowTurnsAndAnswersAReversalAtOnce() {
        val c = CrownSteps(70f)
        assertEquals(0, c.feed(30f))
        assertEquals(0, c.feed(30f))
        assertEquals(1, c.feed(30f)) // 90: one step, 20 kept
        assertEquals(2, c.feed(130f)) // 150
        // Turning back drops what was left over the other way: a full detent back is one step.
        assertEquals(-1, c.feed(-70f))
        assertEquals(-3, c.feed(-215f))
        c.reset()
        assertEquals(0, c.feed(69f))
    }

    @Test
    fun theStormsListPutsRotationFirstThenTheNearestCellsAndSaysWhichIsComing() {
        val text = javaClass.getResource("/nst_tlx_storms.txt")!!.readText() + "\nR\tTVS 2\t35.2\t-96.5\nR\tMESO 1\t35.0\t-96.0\n"
        val sc = StormCells.parse(text)
        val site = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        val e = stormEntries(sc, site, null, SpeedUnit.Knots)
        assertEquals(sc.cells.size + 2, e.size)
        assertTrue(e[0].title.startsWith("TVS"))
        assertTrue(e[1].title.startsWith("Mesocyclone"))
        val kms = e.drop(2).map { MapMath.km(site.lat, site.lon, it.lat, it.lon) }
        assertEquals(kms.sorted(), kms)
        // Standing on G9's 30-minute point: G9 is coming, and says when.
        val here = doubleArrayOf(36.3441, -95.9691)
        val withHere = stormEntries(sc, site, here, SpeedUnit.Knots)
        assertTrue(withHere.any { it.title.startsWith("Storm G9 · near you in") })
        assertTrue(withHere.first { it.title.startsWith("Storm G9") }.detail.contains("moving NE 44 kt"))
    }

    @Test
    fun anAlertIsShownAtTheMiddleOfItsPolygonAndAZoneAlertHasNoPlace() {
        val poly = listOf(listOf(doubleArrayOf(35.0, -97.5), doubleArrayOf(35.4, -97.5), doubleArrayOf(35.4, -97.1), doubleArrayOf(35.0, -97.1)))
        val a = Alert("x", "Tornado Warning", "", "Extreme", "Immediate", "", null, "", "", poly)
        val c = NwsAlerts.centre(a)!!
        assertEquals(35.2, c[0], 1e-9)
        assertEquals(-97.3, c[1], 1e-9)
        assertNull(NwsAlerts.centre(a.copy(polygons = emptyList())))
    }

    @Test
    fun volumeProductsHaveNoTiltsTheirOwnUnitsAndThePickerOpensOnTheCurrentOne() {
        assertEquals("EET", Product.EchoTops.codeAt(3))
        assertEquals("DTA", WatchSettings(product = Product.RainTotal, tilt = 2).code)
        assertFalse(Product.Vil.tilted)
        assertTrue(Product.RainHour.hasStrength && !Product.Hydrometeor.hasStrength)
        assertEquals("Tops 38 kft", formatReading(38f, Product.EchoTops, SpeedUnit.Knots))
        assertEquals("VIL 12.5 kg/m²", formatReading(12.5f, Product.Vil, SpeedUnit.Knots))
        assertEquals("0.80 in last hour", formatReading(0.8f, Product.RainHour, SpeedUnit.Knots))
        assertEquals("1.59 in storm total", formatReading(1.59f, Product.RainTotal, SpeedUnit.Knots))
        val m = Snapshot.Meta("KTLX", Product.RainTotal, Instant.EPOCH, 1.5f, 35.0, -97.0)
        assertEquals("1.50", strongestText(m, SpeedUnit.Knots))
        assertEquals("in", strongestUnit(m, SpeedUnit.Knots))
        assertEquals("dBZ", strongestUnit(m.copy(product = Product.Reflectivity), SpeedUnit.Knots))
        // Every product is in the picker once; the picker opens with the current one centred.
        assertEquals(Product.values().toSet(), PRODUCT_GROUPS.flatMap { it.second }.toSet())
        assertEquals(1, productRowIndex(Product.Reflectivity))
        assertEquals(6, productRowIndex(Product.EchoTops))
        assertEquals(10, productRowIndex(Product.RainTotal))
        assertTrue(Level3.listUrls("KTLX", "DAA", Instant.parse("2026-12-13T23:10:00Z"))[0].contains("TLX_DAA_"))
    }

    @Test
    fun theCaptionNamesTheElevationAngleWhenItIsKnown() {
        val site = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        val t = Instant.parse("2026-12-13T23:08:11Z")
        assertEquals("KTLX · REF 0.5° · 11:08 pm · 2 min", caption(site, Product.Reflectivity, t, t.plusSeconds(120), 0, 0.5f))
        assertEquals("KTLX · VEL 0.9° · 11:08 pm · 2 min", caption(site, Product.Velocity, t, t.plusSeconds(120), 1, 0.9f))
        assertEquals("KTLX · TOT · 11:08 pm · 2 min", caption(site, Product.RainTotal, t, t.plusSeconds(120)))
    }

    /** A payload as `relay_payload` in crates/hookecho/src/app/local_api.rs writes it. */
    private val relayJson = """
        {"v":1,"site":"KTLX","volume_time_utc":"2026-12-13T23:08:11+00:00","elevation_deg":0.5,
         "detections":{"volume":"KTLX20261213_230811","debris":[{"lat":35.40,"lon":-97.60,"confidence":0.8,"range_km":30.0,"tilts":3,"rotation_kt":52.0}],
          "rotation":[{"lat":35.41,"lon":-97.61,"confidence":0.7,"range_km":31.0,"tilts":2,"vrot_kt":48.4,"sense":"cyclonic"},
                      {"lat":35.9,"lon":-96.9,"confidence":0.5,"range_km":80.0,"tilts":1,"vrot_kt":30.0,"sense":"anticyclonic"}],
          "algorithms":{"debris":"1","rotation":"1"},
          "tornado_id":{"verdicts":[{"lat":35.405,"lon":-97.605,"tier":"Tornado likely","score":0.82,"reasons":["couplet 48 kt","TDS on 3 tilts"]}],"lineage":{}},
          "note":"HookEcho heuristics, not NWS products"},
         "view":{"product":"REF","lat":35.3,"lon":-97.3,"live":true}}
    """.trimIndent()

    @Test
    fun thePhoneLinkCarriesThePhoneMapAndALinkBack() {
        val got = Instant.parse("2026-12-13T23:10:00Z")
        val r = Relay.parse(relayJson, got)!!
        assertEquals("REF", r.phoneProduct)
        assertEquals(35.3, r.phoneCentre!![0], 1e-9)
        assertEquals(-97.3, r.phoneCentre!![1], 1e-9)
        assertEquals(true, r.phoneLive)
        assertEquals("KTLX · REF 0.5° · live", phoneShowsText(r))
        assertEquals("KTLX · REF 0.5° · archive Dec 13 11:08 pm", phoneShowsText(r.copy(phoneLive = false)))
        assertEquals("1 tornado marker · 1 debris · 2 couplets", r.counts)
        assertEquals("no markers", r.copy(marks = emptyList()).counts)
        assertEquals("hookecho://goto/KTLX,-97.3000,35.3000,8.0", gotoLink("KTLX", 35.3, -97.3, 8.0))
        // Older phones send no "view": the rest still parses.
        val old = Relay.parse(relayJson.replace(""""view":{"product":"REF","lat":35.3,"lon":-97.3,"live":true}""", """"x":0"""), got)!!
        assertNull(old.phoneCentre)
        assertNull(old.phoneProduct)
        assertEquals(4, old.marks.size)
    }

    @Test
    fun aRelayFromThePhoneParsesIntoMarksMostSeriousFirst() {
        val got = Instant.parse("2026-12-13T23:10:00Z")
        val r = Relay.parse(relayJson, got)!!
        assertEquals("KTLX", r.site)
        assertEquals(Instant.parse("2026-12-13T23:08:11Z"), r.volumeTime)
        assertEquals(4, r.marks.size)
        val top = r.top!!
        assertEquals(RelayKind.Tornado, top.kind)
        assertEquals("Likely tornado signature", top.title)
        val confirmed = Relay.parse(relayJson.replace("Tornado likely", "Tornado confirmed"), got)!!.top!!
        assertEquals("Signature near a tornado report", confirmed.title)
        assertEquals(3, confirmed.tier)
        assertEquals(1, top.tier)
        assertTrue(top.detail.startsWith("score 0.82 · couplet 48 kt"))
        assertTrue(r.marks.any { it.kind == RelayKind.Debris && it.detail.contains("rotation 52 kt") })
        assertTrue(r.marks.any { it.title == "Couplet · anticyclonic" && it.detail.startsWith("Vrot 30 kt") })
        assertTrue(r.fresh(got.plusSeconds(600)))
        assertFalse(r.fresh(got.plus(Relay.STALE).plusSeconds(1)))
        assertNull(Relay.parse("""{"v":2}""", got))
        assertNull(Relay.parse("not json", got))
        assertEquals("From your phone · KTLX 0.5° · scan 3 min ago", relayHeader(r, got.plusSeconds(120)))
        assertEquals("KTLX · 4 detections · now", phoneLinkText(r, got))
        assertEquals("Nothing yet: open HookEcho on your phone", phoneLinkText(null, got))
    }

    @Test
    fun theTornadoBuzzComesOnceAnEpisodeAndAgainOnlyForWorseOrAfterQuiet() {
        val t = Instant.parse("2026-12-13T23:10:00Z")
        val r = Relay.parse(relayJson, t)!!
        val home = doubleArrayOf(35.45, -97.55) // ~7 km from the marks
        assertNull(RelayAlarm.due(r.copy(phoneLive = false), home, 0, null, t))
        assertNull(RelayAlarm.due(r.copy(volumeTime = t.plusSeconds(120)), home, 0, null, t))
        assertNull(RelayAlarm.due(r.copy(volumeTime = null), home, 0, null, t))
        val first = RelayAlarm.due(r, home, 0, null, t)!!
        assertEquals(RelayKind.Tornado, first.kind) // likely (3) ties debris (3); either is right
        assertEquals(3, RelayAlarm.rank(first))
        // The same episode a volume later: quiet.
        assertNull(RelayAlarm.due(r, home, 3, t, t.plusSeconds(300)))
        // Worse: debris tier (4) within the quiet time buzzes again.
        val worse = r.copy(marks = r.marks.map { if (it.kind == RelayKind.Tornado) it.copy(tier = 2, title = "Possible debris signature") else it })
        assertEquals(4, RelayAlarm.rank(RelayAlarm.due(worse, home, 3, t, t.plusSeconds(300))!!))
        // After the quiet time, the same again buzzes.
        val later = r.copy(received = t.plus(RelayAlarm.QUIET), volumeTime = r.volumeTime!!.plus(RelayAlarm.QUIET))
        assertTrue(RelayAlarm.due(later, home, 3, t, t.plus(RelayAlarm.QUIET)) != null)
        // Far away, or only a couplet: nothing.
        assertNull(RelayAlarm.due(r, doubleArrayOf(36.5, -95.0), 0, null, t))
        assertNull(RelayAlarm.due(r.copy(marks = r.marks.filter { it.kind == RelayKind.Couplet }), home, 0, null, t))
        assertTrue(relayLine(first, home[0], home[1]).startsWith("Likely tornado signature 7 km SW"))
    }

    @Test
    fun sameAsPhoneFollowsThePhonesRadarAndFallsBackWhenItIsQuiet() {
        assertEquals("KTLX", wantedSite("KTLX", "KFWS"))
        assertEquals("KFWS", wantedSite(PHONE_SITE, "KFWS"))
        assertNull(wantedSite(PHONE_SITE, null))
        assertEquals("", wantedSite("", "KFWS"))
        assertFalse(WatchSettings(site = PHONE_SITE).site.isEmpty())
    }

    /** As `cells_payload` in crates/hookecho/src/app/watch_link.rs writes it. */
    private val cellsJson = """
        {"v":1,"site":"KTLX","time_utc":"2026-12-14T00:00:00+00:00","cells":[
         {"id":"B2","lat":35.1,"lon":-97.2,"severity":70,"hail_in":1.75,"mvt_deg":45.0,"mvt_kt":30.0,"max_dbz":62.0,
          "max_dbz_hgt_kft":18.5,"top_kft":45.0,"base_kft":null,"base_below":true,"vil":55.0,"range_nm":20.0,"az_deg":200.0,
          "fcst_err_nm":1.2,"mean_err_nm":null,"poh":100,"posh":80,"tvs":"TVS","meso":null,
          "track":[[15,35.15,-97.15],[30,35.2,-97.1]],
          "trend":{"t":[1765670100,1765670400],"dbz":[58.0,62.0],"top":[null,45.0],"vil":[40.0,55.0],"severity":[50.0,70.0],"dbz_hgt":[null,null]}},
         {"id":"A1","lat":35.4,"lon":-97.6,"severity":null,"hail_in":null,"mvt_deg":null,"mvt_kt":null,"max_dbz":45.0,
          "max_dbz_hgt_kft":null,"top_kft":null,"base_kft":null,"base_below":false,"vil":null,"range_nm":null,"az_deg":null,
          "fcst_err_nm":null,"mean_err_nm":null,"poh":null,"posh":null,"tvs":null,"meso":null,"track":[],
          "trend":{"t":[],"dbz":[],"top":[],"vil":[],"severity":[],"dbz_hgt":[]}}]}
    """.trimIndent()

    @Test
    fun thePhonesCellsParseWithEveryAttributeAndTrend() {
        val t = Instant.parse("2026-12-14T00:01:00Z")
        val c = PhoneData.parseCells(cellsJson, t)!!
        assertEquals("KTLX", c.site)
        assertEquals(Instant.parse("2026-12-14T00:00:00Z"), c.time)
        assertEquals(2, c.cells.size)
        val b = c.cells[0]
        assertEquals("B2", b.id)
        assertEquals(70, b.severity)
        assertEquals(100, b.poh)
        assertEquals("TVS", b.tvs)
        assertNull(b.meso)
        assertNull(b.a("base_kft"))
        assertEquals(2, b.track.size)
        assertEquals(listOf(58.0, 62.0), b.trends[TrendKind.Reflectivity])
        assertEquals(listOf(null, 45.0), b.trends[TrendKind.Top])
        // Top has one value only: not a chart. Peak height has none.
        assertEquals(listOf(TrendKind.Reflectivity, TrendKind.Vil, TrendKind.Severity), b.chartable)
        assertEquals("62 dBZ · VIL 55 · top 45 kft · hail 1.75 in · TVS", cellSummary(b))
        val attrs = cellAttributes(b, SpeedUnit.Knots).toMap()
        assertEquals("70 / 100", attrs["Severity"])
        assertEquals("NE 30 kt", attrs["Movement"])
        assertEquals("—", attrs["Cell base"])
        assertEquals("—", attrs["Mesocyclone"])
        assertEquals(16, cellAttributes(b, SpeedUnit.Knots).size)
        assertTrue(c.cells[1].chartable.isEmpty())
        assertTrue(c.fresh(t.plusSeconds(600)))
        assertNull(PhoneData.parseCells("""{"v":9}""", t))
    }

    /** As `forecast_payload` in watch_link.rs writes it. */
    private val forecastJson = """
        {"v":1,"id":"w1","lat":35.3,"lon":-97.3,"hours":48,"now":1765670400,"done":false,"lines":[
         {"product":"t2m","label":"Temperature (2 m)","unit":"°F","decimals":0,"model":"hrrr","model_label":"HRRR",
          "color":"#ffa03c","run":"2026-12-13T18:00:00+00:00","status":"done","why":null,"expected":3,
          "t":[1765666800,1765670400,1765674000],"v":[50.1,null,47.0]},
         {"product":"t2m","label":"Temperature (2 m)","unit":"°F","decimals":0,"model":"nam-nest","model_label":"NAM Nest",
          "color":"#50a5f5","run":null,"status":"loading","why":null,"expected":0,"t":[],"v":[]},
         {"product":"cape","label":"Surface CAPE","unit":"J/kg","decimals":0,"model":"hrrr","model_label":"HRRR",
          "color":"#ffa03c","run":null,"status":"not_offered","why":"outside its grid","expected":0,"t":[],"v":[]}]}
    """.trimIndent()

    @Test
    fun aForecastFromThePhoneParsesIntoLinesByProduct() {
        val t = Instant.parse("2026-12-14T00:00:00Z")
        val f = PhoneData.parseForecast(forecastJson, t)!!
        assertEquals("w1", f.id)
        assertFalse(f.done)
        assertEquals(listOf("t2m", "cape"), f.products.map { it.first })
        val hrrr = f.lines[0]
        assertEquals(0xFFFFA03CL, hrrr.color)
        assertEquals(listOf(50.1, null, 47.0), hrrr.values)
        assertEquals("HRRR · 6:00 pm run", forecastLineText(hrrr))
        assertEquals("NAM Nest · reading…", forecastLineText(f.lines[1]))
        assertEquals("HRRR · not offered: outside its grid", forecastLineText(f.lines[2]))
        // The chip: the value nearest now (a gap there reads from the nearest step with one).
        assertEquals("now 47°F · 47 to 50°F · loading", forecastChipText(f.products[0].second, 1765674000))
        // Answers are kept by ask, newest few, and an older copy never replaces a newer one.
        val kept = PhoneData.keep(emptyMap(), f)!!
        assertNull(PhoneData.keep(kept, f.copy(received = t.minusSeconds(5))))
        assertEquals(2, PhoneData.keep(kept, f.copy(id = "w2"))!!.size)
    }

    @Test
    fun chartArithmetic() {
        val a = ChartSeries("HRRR", 0xFFFFFFFF, longArrayOf(100, 200, 300), listOf(10.0, null, 20.0))
        val b = ChartSeries("GFS", 0xFFFFFFFF, longArrayOf(200, 400), listOf(15.0, 30.0))
        assertEquals(listOf(100L, 200L, 300L, 400L), ChartMath.times(listOf(a, b)).toList())
        val (lo, hi) = ChartMath.range(listOf(a, b))!!
        assertTrue(lo < 10.0 && hi > 30.0)
        assertNull(ChartMath.range(listOf(ChartSeries("x", 0, longArrayOf(1), listOf(null)))))
        val flat = ChartMath.range(listOf(ChartSeries("x", 0, longArrayOf(1), listOf(5.0))))!!
        assertTrue(flat.first < 5.0 && flat.second > 5.0)
        assertNull(ChartMath.valueAt(a, 200))
        assertEquals(15.0, ChartMath.valueAt(b, 200)!!, 0.0)
        assertEquals(2, ChartMath.nearest(longArrayOf(100, 200, 300, 400), 290))
        assertEquals("72°F", ChartMath.format(72.4, "°F", 0))
        assertEquals("1012 hPa", ChartMath.format(1012.0, "hPa", 0))
        assertEquals("45", ChartMath.format(45.0, "", 0))
        assertEquals("now", ChartMath.relative(1000, 1100))
        assertEquals("+3 h", ChartMath.relative(10_800, 0))
        assertEquals("−25 min", ChartMath.relative(0, 1500))
        assertEquals("10 to 20°F", ChartMath.spread(a, "°F", 0))
    }

    @Test
    fun theSameForecastAskHasTheSameIdAndRequest() {
        val a = ForecastAsk(35.30001, -97.3, 48, phoneModels = false, product = null)
        assertEquals(a.id, ForecastAsk(35.3, -97.29999, 48, false, "cape").id)
        assertEquals(PhoneData.OVERVIEW, a.products)
        assertEquals(listOf("hrrr"), a.models)
        val c = a.copy(phoneModels = true, product = "cape")
        assertTrue(c.id != a.id)
        assertEquals(listOf("cape"), c.products)
        val r = org.json.JSONObject(c.request())
        assertEquals(c.id, r.getString("id"))
        assertEquals("phone", r.getJSONArray("models").getString(0))
        assertEquals(48, r.getInt("hours"))
        assertEquals(35.3, r.getDouble("lat"), 1e-9)
        assertEquals("48 h", hoursLabel(48))
        assertEquals("5 days", hoursLabel(120))
    }

    /**
     * The other half of `watch_link.rs`'s contract test: these payload files are written by the
     * phone's Rust code, and the request file holds what this watch's code sends, which the Rust
     * test parses.
     */
    @Test
    fun theWatchReadsWhatThePhonesCodeWritesAndViceVersa() {
        val t = Instant.parse("2026-12-14T00:01:00Z")
        val cells = PhoneData.parseCells(File("src/test/resources/phone_cells.json").readText(), t)!!
        val b = cells.cells.single()
        assertEquals("B2", b.id)
        assertEquals(70, b.severity)
        assertEquals(listOf(58.0, 62.0), b.trends[TrendKind.Reflectivity])
        assertEquals(listOf(null, 45.0), b.trends[TrendKind.Top])
        assertEquals(listOf(TrendKind.Reflectivity, TrendKind.Vil, TrendKind.Severity), b.chartable)
        assertEquals("NE 30 kt", cellAttributes(b, SpeedUnit.Knots).toMap()["Movement"])
        assertEquals(1, b.track.size)
        val f = PhoneData.parseForecast(File("src/test/resources/phone_forecast.json").readText(), t)!!
        assertEquals("w1", f.id)
        assertFalse(f.done)
        val hrrr = f.lines[0]
        assertEquals("°F", hrrr.unit)
        assertEquals("HRRR · 6:00 pm run", forecastLineText(hrrr))
        assertEquals(3, hrrr.values.size)
        assertNull(hrrr.values[1])
        assertEquals(50.1, hrrr.values[0]!!, 0.05)
        assertTrue(f.lines[1].loading)
        // What the watch sends for "CAPE in the phone's models", byte for byte.
        val ask = ForecastAsk(35.3, -97.3, 48, phoneModels = true, product = "cape")
        if (System.getenv("HOOKECHO_WRITE_FIXTURES") != null) File("src/test/resources/forecast_request.json").writeText(ask.request())
        assertEquals(File("src/test/resources/forecast_request.json").readText(), ask.request())
    }

    @Test
    fun theArchivePickerStepsOnTheLocalCalendarAndStopsAtNow() {
        val zone = java.time.ZoneId.of("America/Chicago")
        val now = Instant.parse("2026-12-14T18:00:00Z")
        val t = Instant.parse("2024-05-20T20:05:00Z") // 15:05 CDT
        assertEquals(Instant.parse("2024-05-21T20:05:00Z"), ArchiveTime.step(t, TimeField.Day, 1, now, zone))
        assertEquals(Instant.parse("2024-04-20T20:05:00Z"), ArchiveTime.step(t, TimeField.Month, -1, now, zone))
        assertEquals(Instant.parse("2024-05-20T19:55:00Z"), ArchiveTime.step(t, TimeField.Minute, -2, now, zone))
        // Never past now, never before the earliest.
        assertEquals(Instant.parse("2026-12-14T18:00:00Z"), ArchiveTime.step(t, TimeField.Year, 5, now, zone))
        assertEquals(ArchiveTime.EARLIEST, ArchiveTime.step(t, TimeField.Year, -40, now, zone))
        // A fresh picker starts an hour back on a 5-minute mark; an archive time starts at itself.
        assertEquals(Instant.parse("2026-12-14T16:55:00Z"), ArchiveTime.start(null, Instant.parse("2026-12-14T17:58:31Z")))
        assertEquals(t, ArchiveTime.start(t, now))
        assertEquals("20 May 2024 3:05 pm", ArchiveTime.captionText(t, zone))
        val site = Site("KTLX", "Oklahoma City", "OK", 35.333, -97.278)
        assertTrue(caption(site, Product.Reflectivity, t, now, archive = true).startsWith("KTLX · REF · 20 May 2024 "))
        assertEquals(Instant.parse("2024-05-20T20:05:00Z").epochSecond, WatchSettings(archiveAt = t.epochSecond).archive!!.epochSecond)
        assertNull(WatchSettings().archive)
    }

    @Test
    fun theLongPressMenuOffersArchiveStepsOnlyInArchive() {
        val live = mapMenuOptions(archive = false)
        assertTrue(MapAction.Today in live)
        assertEquals(MapAction.Reading, live.first())
        assertTrue(MapAction.Weather in live)
        assertFalse(MapAction.Earlier in live || MapAction.Live in live)
        val arch = mapMenuOptions(archive = true)
        assertTrue(MapAction.Earlier in arch && MapAction.Later in arch && MapAction.Live in arch)
        val m = MapMenuState(androidx.compose.ui.geometry.Offset(1f, 2f), 35.0, -97.0, live)
        assertEquals(0, m.move(-3).index)
        assertEquals(live.size - 1, m.move(99).index)
        assertEquals(live[2], m.move(2).chosen)
    }

    @Test
    fun theDashboardKeepsAPersonsCardsAndOrder() {
        assertEquals(listOf(DashCard.Storms, DashCard.Now), DashCard.parse("Storms,Gone,Now,Storms"))
        assertEquals(emptyList<DashCard>(), DashCard.parse(""))
        assertEquals(DashCard.entries, DashCard.parse(DashCard.entries.joinToString(",") { it.name }))
    }

    @Test
    fun theNearestStormSaysHowFarAndWhichWay() {
        val near = StormCell("A1", 35.0, -97.5, 55f, null, emptyList())
        val far = StormCell("B2", 37.0, -97.5, 55f, 40f, emptyList())
        val (where, what) = nearestStorm(StormCells(null, listOf(far, near)), 35.5, -97.5, SpeedUnit.entries.first())!!
        assertEquals("56 km S", where)
        assertEquals("Cell A1 · no motion yet", what)
        assertNull(nearestStorm(StormCells(null, emptyList()), 35.5, -97.5, SpeedUnit.entries.first()))
    }

    @Test
    fun aCaptionSplitsIntoWhatAndWhen() {
        assertEquals("KTLX · REF 0.5°" to "4:04 pm · 3 min", splitCaption("KTLX · REF 0.5° · 4:04 pm · 3 min"))
        assertEquals("No signal" to "4:04 pm", splitCaption("No signal\n4:04 pm"))
        assertEquals("Loading…" to null, splitCaption("Loading…"))
    }

    @Test
    fun chartRunsStopAtGaps() {
        val s = ChartSeries("a", 0, listOf(100L, 200L, 300L, 9000L, 9100L).toLongArray(), listOf(1.0, 2.0, null, 4.0, 5.0), maxGapSeconds = 500)
        assertEquals(listOf(0..1, 3..4), ChartMath.runs(s))
    }

    @Test
    fun turningPastAnEdgeLeavesOnlyAfterAFirmTurn() {
        val e = EdgeExit(100f)
        assertFalse(e.push(-60f))
        assertEquals(.6f, e.progress, .001f)
        assertTrue(e.push(-50f))
        assertFalse(e.push(-60f))
        e.reset()
        assertFalse(e.push(-60f))
    }

    @Test
    fun chartTimesReadInLocalTime() {
        val zone = java.time.ZoneId.of("America/Chicago")
        val t = Instant.parse("2026-12-14T21:00:00Z").epochSecond // Mon 15:00 CST
        assertEquals("Mon 3:00 pm", ChartMath.timeLabel(t, zone))
        // Local midnights over two days: Tue and Wed 00:00 CST.
        val m = ChartMath.midnights(t, t + 2 * 86400, zone)
        assertEquals(listOf(Instant.parse("2026-12-15T06:00:00Z").epochSecond, Instant.parse("2026-12-16T06:00:00Z").epochSecond), m)
        assertEquals("Tue", ChartMath.dayLabel(m[0], zone))
    }

    /** A real background forecast: the HRRR 12Z run of 2026-12-14 at Oklahoma City, read by the phone's code. */
    @Test
    fun theForecastTileReadsThePhonesBackgroundForecast() {
        val t = Instant.parse("2026-12-14T16:00:00Z")
        val f = PhoneData.parseForecast(File("src/test/resources/phone_forecast_bg_okc.json").readText(), t)!!
        assertEquals("bg", f.id)
        assertEquals(4, f.everyH)
        assertEquals("phone", f.where)
        assertEquals(listOf("t2m", "cape", "refc", "precip"), f.products.map { it.first })
        assertEquals(Instant.parse("2026-12-14T12:00:00Z"), f.run)
        assertEquals("HRRR 12:00 pm · 60 min ago · every 4 h", ForecastTile.header(f, t.plusSeconds(3600), java.time.ZoneOffset.UTC))
        assertEquals("HRRR · stale or unknown run", ForecastTile.header(f, t.plusSeconds(7200)))
        assertFalse(ForecastTile.currentRun(f.lines.first().copy(run = null), t))
        assertFalse(ForecastTile.currentRun(f.lines.first().copy(run = t.plusSeconds(1)), t))
        assertEquals("Temp", ForecastTile.shortName("t2m"))
        assertEquals("36°F", f.temperature(t)?.text)
        assertNull(f.temperature(t.plusSeconds(7200)))
        assertNull(f.copy(done = false).temperature(t))
        assertNull(f.copy(lines = f.lines.drop(1)).temperature(t))
        // Picking graphs: add to the end, remove, never more than four, never none.
        val four = listOf("t2m", "cape", "refc", "precip")
        assertEquals(four, ForecastTile.toggle(four, "gust"))
        assertEquals(listOf("t2m", "cape", "precip"), ForecastTile.toggle(four, "refc"))
        assertEquals(listOf("t2m"), ForecastTile.toggle(listOf("t2m"), "t2m"))
        assertEquals(listOf("t2m", "gust"), ForecastTile.toggle(listOf("t2m"), "gust"))
        assertEquals(ForecastTile.DEFAULT, WatchSettings().tileProducts)
        assertEquals("Every 4 h", everyLabel(4))
        assertEquals("Off", everyLabel(0))
    }

    @Test
    fun crownSelectionRequiresRestAndThreeStrokes() {
        val g = CrownGesture()
        assertEquals(0f, g.feed(38f, 0).move, 0f)
        assertEquals(0f, g.feed(-38f, 125).move, 0f)
        assertTrue(g.feed(22f, 260).select)
        assertEquals(30f, g.feed(30f, 300).move, 0f)
        assertFalse(g.feed(-30f, 340).select)
        assertFalse(g.feed(30f, 380).select)
        g.feed(42f, 1200)
        assertEquals(42f, g.expire().move, 0f)
        assertFalse(g.feed(-44f, 1710).select)
        assertFalse(g.feed(18f, 1800).select)
        assertEquals(400f, g.feed(400f, 2800).move, 0f)
        g.feed(50f, 3500)
        g.feed(-50f, 3600)
        assertFalse(g.feed(44f, 4100).select)
    }

    @Test
    fun topHandlerOwnsTheCrownAndHistoryReturnsToActualParent() {
        val routes = RouteHistory("map")
        routes.open("dashboard")
        routes.open("cells")
        routes.open("trend")
        assertEquals("cells", routes.back())
        assertEquals("dashboard", routes.back())
        assertEquals("map", routes.open("map"))
        assertEquals("map", routes.back())
        val hits = mutableListOf<String>()
        val root: (Float) -> Unit = { hits.add("root") }
        val child: (Float) -> Unit = { hits.add("child") }
        CrownBus.push(root)
        CrownBus.push(child)
        try {
            CrownBus.dispatch(100f)
            CrownBus.remove(child)
            CrownBus.dispatch(-20f)
            assertEquals(listOf("child", "root"), hits)
        } finally {
            CrownBus.remove(child)
            CrownBus.remove(root)
        }
    }

    @Test
    fun rpcRepliesAreBoundToOneSourceAttemptAndService() {
        val a = PointAttempt("peer", "abc", "point")
        val reply = io.hookecho.HookEcho.PointLink.envelope("abc", "point", 1).put("stage", "processing")
        assertFalse(a.advance("other", reply))
        assertTrue(a.advance("peer", reply))
        assertFalse(a.advance("peer", reply.put("stage", "queued")))
        assertTrue(a.advance("peer", reply.put("stage", "partial").put("body",org.json.JSONObject())))
        assertFalse(a.advance("peer", reply.put("stage", "done")))
        assertFalse(PointAttempt("peer", "next", "point").advance("peer", reply))
    }

    @Test
    fun rejectBadPointsExpiredRunsAndMalformedForecasts() {
        val now = Instant.parse("2026-12-14T00:00:00Z")
        val ask = ForecastAsk(35.3, -97.3, 48, false, null)
        val f = PhoneData.parseForecast(forecastJson, now)!!
        val single = f.copy(id = ask.id, lat = ask.lat, lon = ask.lon, hours = ask.hours, done = true,
            lines = listOf(f.lines.first().copy(run = now.minusSeconds(72000))))
        assertTrue(ask.matches(single))
        assertFalse(ask.matches(single.copy(lat = 36.0)))
        assertFalse(ask.copy(group = ForecastGroup.Global).matches(single))
        assertFalse(single.fresh(now))
        assertNull(PhoneData.keep(mapOf(single.id to single), single))
        assertNull(PhoneData.parseForecast(org.json.JSONObject(forecastJson).put("lon", 200).toString(), now))
        assertNull(PhoneData.parseForecast(forecastJson.padEnd(100001), now))
        assertNull(PhoneData.parseForecast("{}", now))
        val malformed = org.json.JSONObject(forecastJson)
        malformed.getJSONArray("lines").getJSONObject(0).put("v", org.json.JSONArray())
        assertNull(PhoneData.parseForecast(malformed.toString(), now))
    }

    @Test
    fun closestApproachIsClippedToUnexpiredTrack() {
        val scan = Instant.parse("2026-12-14T00:00:00Z")
        val cells = PhoneData.parseCells(cellsJson, scan.plusSeconds(3600))!!
        assertFalse(cells.fresh(scan.plusSeconds(3600)))
        val c = cells.cells.first().copy(lat = 35.0, lon = -97.1, track = listOf(Triple(20, 35.0, -96.9)))
        val here = doubleArrayOf(35.0, -97.0)
        val closest = c.approach(here, scan, scan.plusSeconds(120))!!
        assertEquals(8, closest.minutes)
        assertEquals(0.0, closest.km, 0.01)
        assertEquals(0, c.approach(here, scan, scan.plusSeconds(720))!!.minutes)
        assertNull(c.approach(here, scan, scan.plusSeconds(960)))
        assertNull(c.copy(track = emptyList()).approach(here, scan, scan))
    }

    @Test
    fun stationReportsKeepObservationTimeAndMissingWinds() {
        val body = org.json.JSONObject("""{"v":1,"lat":35.47,"lon":-98,"stations":[
            {"icao":"KRQO","lat":35.47,"lon":-98,"temp_c":34,"dew_c":19,"time":1797271522,"category":"VFR"}]}""")
        val report = reports(body, 35.47, -98.0, SpeedUnit.Knots)!!.single()
        assertEquals("KRQO", report.station)
        assertEquals(1797271522L, report.time.epochSecond)
        assertFalse(report.summary.contains("kt"))
        assertTrue(report.summary.contains("VFR"))
        assertNull(reports(body, 35.5, -98.0, SpeedUnit.Knots))
        assertNull(reports(body.put("v", 2), 35.47, -98.0, SpeedUnit.Knots))
    }

    @Test
    fun hourlyPrecipitationNeverBridgesMissingSamplesOrRunResets() {
        val now = Instant.parse("2026-12-14T16:00:00Z")
        val f = PhoneData.parseForecast(File("src/test/resources/phone_forecast_bg_okc.json").readText(), now)!!
        val total = f.lines.first { it.product == "precip" }
        val hourly = f.chartLines(HOURLY_PRECIP).single()
        assertNull(hourly.values.first())
        assertTrue(hourly.values.drop(1).all { it == 0.0 })
        val line = total.copy(times = LongArray(7) { now.epochSecond + it * 3600L },
            values = listOf(1.0, 1.3, null, 2.0, 0.0, 0.5, 2.0))
        val derived = line.hourlyPrecip()!!
        assertEquals(0.3, derived.values[1]!!, 0.001)
        assertEquals(listOf(null, null, null, 0.5, 1.5), derived.values.drop(2))
        assertTrue(derived.precipWindow(now, java.time.ZoneOffset.UTC).contains("5:00 pm"))
        assertNull(line.copy(unit = "in").hourlyPrecip())
        assertNull(line.copy(times = LongArray(7) { now.epochSecond + it * 10800L }).hourlyPrecip())
        assertNull(line.copy(run = null).hourlyPrecip())
    }

    @Test
    fun savedRadarPlacesAreBoundedAndPreservePointAndSite() {
        val sites = listOf(Site("KATX", "Seattle", "WA", 48.19, -122.5))
        val places = List(13) { SavedPlace("KATX", 47.6 + it / 100.0, -122.33, 8.5) }
        assertEquals(places.take(12), SavedPlace.decode(SavedPlace.encode(places), sites))
        assertEquals(places.take(1), SavedPlace.decode(SavedPlace.encode(listOf(places[0], places[0])), sites))
        assertTrue(SavedPlace.decode("broken", sites).isEmpty())
        assertTrue(SavedPlace.decode(SavedPlace.encode(listOf(places[0].copy(lat = 95.0))), sites).isEmpty())
        assertTrue(SavedPlace.decode(SavedPlace.encode(places), emptyList()).isEmpty())
    }

    @Test
    fun warningsKeepIndependentCoverageAndExpireDuringOutages() {
        val now = Instant.parse("2026-12-10T18:00:00Z")
        val a = Alert("w", "Flood Warning", "", "Severe", "Immediate", "WA", now.plusSeconds(450), "", "")
        val home = doubleArrayOf(47.3, -123.2)
        fun top(alerts: List<Alert>, at: Instant) = PointCheck.of(alerts, now, home, at).warnings.firstOrNull()
        assertEquals(now.plusSeconds(450), top(listOf(a), now)?.until)
        assertNull(top(listOf(a), now.plusSeconds(450)))
        assertNull(top(emptyList(), now))
        val expired = a.copy(id = "expired", expires = now)
        assertEquals("w", top(listOf(expired, a), now)?.alertId)
        val open = Alert("w", "Flood Warning", "", "Severe", "Immediate", "WA", null, "", "")
        assertEquals(now.plusSeconds(900), top(listOf(open), now)?.until)
        val initial = WatchAlerts().refreshed(listOf(a), emptyList(), now)
        val partial = initial.refreshed(null, emptyList(), now.plusSeconds(300))
        assertEquals("Point unavailable", partial.notice)
        assertEquals(listOf(a), partial.active(now.plusSeconds(301)).all)
        assertTrue(partial.active(now.plusSeconds(450)).all.isEmpty())
        assertNull(partial.refreshed(emptyList(), emptyList(), now.plusSeconds(500)).notice)
        assertNull(NwsAlerts.parseResponse("{}"))
        assertNull(NwsAlerts.parseResponse("""{"features":[{}]}"""))
        assertTrue(NwsAlerts.parseResponse("""{"features":[]}""")!!.isEmpty())
        assertEquals(wa, NwsAlerts.parseResponse(File("src/test/resources/nws_alerts_wa_20261210.json").readText()))
    }

    @Test
    fun regionalChoicesSendOnlyTheChosenModel() {
        for (group in listOf(ForecastGroup.Nest, ForecastGroup.Rapid)) {
            val q = ForecastAsk(35.3, -97.3, 24, false, null, group)
            val body = org.json.JSONObject(q.request())
            assertTrue(io.hookecho.HookEcho.PointLink.valid(body))
            assertEquals(group.model, body.getJSONArray("models").getString(0))
            assertFalse(io.hookecho.HookEcho.PointLink.valid(body.put("models", org.json.JSONArray().put("invalid"))))
        }
    }

    @Test
    fun onlyOneVariableCanBeComparedAndUnitsMustAgree() {
        val overview = ForecastAsk(35.3, -97.3, 48, false, null)
        val ask = overview.comparing(CompareSet.Global, "t2m")
        assertEquals(listOf("hrrr", "nam-nest", "gfs"), ask.models)
        assertEquals(listOf("t2m"), ask.products)
        assertFalse(ask.phoneModels)
        assertTrue(overview.comparing(CompareSet.Workspace, "t2m").phoneModels)
        assertTrue(ask.id != overview.comparing(CompareSet.Nest, "t2m").id)
        val q = org.json.JSONObject(ask.request())
        assertTrue(io.hookecho.HookEcho.PointLink.valid(q))
        q.getJSONArray("products").put("cape")
        assertFalse(io.hookecho.HookEcho.PointLink.valid(q))
        val f = PhoneData.parseForecast(forecastJson, Instant.parse("2026-12-14T00:00:00Z"))!!
        val line = f.lines.first().copy(product = "t2m", model = "hrrr", unit = "°C")
        val reply = f.copy(id = ask.id, hours = ask.hours, lat = ask.lat, lon = ask.lon,
            lines = listOf(line, line.copy(model = "gfs")))
        assertTrue(ask.matches(reply))
        assertFalse(ask.matches(reply.copy(lines = listOf(line, line.copy(model = "gfs", unit = "°F")))))
        assertFalse(ask.matches(reply.copy(lines = listOf(line.copy(model = "rap")))))
    }
}
