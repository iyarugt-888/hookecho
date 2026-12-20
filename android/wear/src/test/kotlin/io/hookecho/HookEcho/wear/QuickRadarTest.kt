package io.hookecho.HookEcho.wear

import java.time.Instant
import org.junit.Assert.*
import org.junit.Test

class QuickRadarTest {
    @Test fun quickMenuRetainsAllCommandsAndFiltersArchive() {
        val live = WatchSettings()
        val arch = live.copy(archiveAt = 1700000000)
        for (s in listOf(live, arch)) {
            val available = wheelMenu(s) + wheelGroups.keys.flatMap { wheelMenu(s, it) }
            assertTrue(available.containsAll(mapMenuOptions(s.archive != null)))
            assertEquals(s.archive != null, MapAction.Live in available)
        }
        assertEquals(listOf(MapAction.Products), wheelPins("Products,wha,Products"))
        assertEquals(8, wheelPins(MapAction.values().joinToString(",") { it.name }).size)
        assertFalse(MapAction.Tilt in wheelMenu(live.copy(product=Product.Vil),MapAction.RadarTools))
    }

    @Test fun healthUsesScanTime() {
        val now = Instant.ofEpochSecond(1700000000)
        fun check(age: Long, cache: Boolean = false, count: Int = 4, archive: Boolean = false) =
            radarHealth(now.minusSeconds(age), now, archive, cache, count, 4)
        assertEquals("Live", check(900))
        assertEquals("Delayed", check(901))
        assertEquals("Partial", check(0, count=3))
        assertEquals("Cached", check(0, true))
        assertEquals("Archive", check(40000, archive=true))
        assertEquals("Check clock", check(-61))
    }

    @Test fun estimatesStayWithinSuppliedTrack() {
        val scan = Instant.ofEpochSecond(1700000000)
        val point = doubleArrayOf(35.0,-97.0)
        val cell = StormCell("A1",35.0,-97.1,90f,40f,listOf(TrackPoint(15,35.0,-96.9)))
        val pass = closestPass(cell, scan, scan, point)!!
        assertEquals(scan.plusSeconds(450), pass.at)
        assertEquals(0.0, pass.km, .001)
        assertEquals(scan.plusSeconds(600), closestPass(cell, scan, scan.plusSeconds(600), point)!!.at)
        assertNull(closestPass(cell, scan, scan.plusSeconds(901), point))
        assertNull(closestPass(cell.copy(track=emptyList()), scan, scan, point))
        assertNull(closestPass(cell, scan, scan, null))
    }

    @Test fun realNstTrack() {
        val sc = StormCells.parse(javaClass.getResource("/nst_tlx_storms.txt")!!.readText())
        val cell = sc.cells.first { it.id == "T3" }
        val target = cell.track[1]
        val pass = closestPass(cell, sc.time, sc.time!!, doubleArrayOf(target.lat,target.lon))!!
        assertEquals(sc.time!!.plusSeconds(1800), pass.at)
        assertTrue(pass.km < .01)
    }
}

class StationMetricTest {
    @Test fun independentOfForecastAndExpiresWithStation() {
        val d = exampleToday()
        val data = d.copy(hourlyIssued = 1, obs = d.obs.dropLast(1) +
            d.obs.last().copy(gust = 37.04, dew = 10.0))
        fun read(metric: StationMetric, seconds: Long = 0) =
            data.stationSample(testHour + seconds, metric, WatchSettings(fahrenheit = true, speedUnit = SpeedUnit.Knots))
        assertEquals("+1.0", read(StationMetric.Pressure)!!.text)
        assertEquals("50°F", read(StationMetric.Dew)!!.text)
        assertEquals("20 kt", read(StationMetric.Gust)!!.text)
        assertNull(read(StationMetric.Pressure, 4800))
        assertNull(d.stationSample(testHour, StationMetric.Gust, WatchSettings()))
    }
}

class WorkstationSafetyTest {
    @Test fun pinchCountsFailedSequencesOnce() {
        val d = PinchDetector(2)
        d.reset(0)
        for (t in 0L..400L step 20) d.sample(t, 0f, 0f)
        d.sample(420, 1f, 0f)
        d.reject(440, "Wrist rotation")
        d.reject(460, "Wrist rotation")
        assertEquals(1, d.rejected)
        assertEquals("Wrist rotation", d.reason)
    }

    @Test fun onlyCompletedMapFilesCount() {
        val dir = kotlin.io.path.createTempDirectory().toFile()
        try {
            val frame = java.io.File(dir, "f".repeat(64)).apply { writeText("x") }
            java.io.File(dir, "frame.tmp").writeText("x")
            java.io.File(dir, "a".repeat(64)).mkdir()
            assertEquals(listOf(frame), cacheFiles(dir))
        } finally { dir.deleteRecursively() }
    }
}

class GaugePinsTest {
    @Test fun boundsFreshnessAndUnits() {
        val g = austinGauge().gauge
        assertEquals(listOf("ACRT2","ABCD"), GaugePins.ids("ACRT2,ACRT2,../x,ABCD"))
        assertEquals(8, GaugePins.ids((1..12).joinToString(",") { "ABC$it" }).size)
        val at = requireNotNull(g.time)
        assertEquals("12.29ft", GaugePins.sample(g.lid, at, g.stage, at)?.text)
        assertNull(GaugePins.sample(g.lid, at, g.stage, at + 7200))
        assertNull(GaugePins.sample(g.lid, at, g.stage, at - 1))
    }
}

class RiverTrendTest {
    @Test fun noInferenceOverLargeGaps() {
        val t = 1700000000L
        val h = Hydro(listOf(RiverSample(t - 10800, 2.0, null), RiverSample(t, 3.0, null)), emptyList(), null)
        assertEquals(1.0, h.stageChange(t)!!, 0.001)
        assertNull(h.stageChange(t + 7201))
        assertNull(h.copy(obs = h.obs.drop(1)).stageChange(t))
    }
}

class TrackSnapshotTest {
    private val sc = StormCells.parse(javaClass.getResource("/nst_tlx_storms.txt")!!.readText())
    private val snap = TrackSnapshot(Site("KTLX", "Oklahoma City", "OK", 35.33, -97.28),
        sc.time!!, sc.cells.first { it.id == "T3" }, false)

    @Test fun scanTimesAreIndependentOfDelivery() {
        assertEquals(4, snap.positions(snap.scan).size)
        assertEquals(30, snap.positions(snap.scan.plusSeconds(900)).first().minutes)
        assertTrue(snap.positions(snap.scan.plusSeconds(901)).isEmpty())
        assertTrue(snap.positions(snap.scan.minusSeconds(1)).isEmpty())
        assertEquals(4, snap.copy(archive=true).positions(snap.scan.plusSeconds(9000)).size)
        val view = snap.offer(snap.scan.plusSeconds(9000).toEpochMilli())
        assertEquals(snap.scan.epochSecond, view.archive)
        assertEquals(snap.cell, view.storm)
    }

    @Test fun activePolygonsOnlyAtObservedLocation() {
        val ring = listOf(doubleArrayOf(35.1,-97.2), doubleArrayOf(35.2,-97.2),
            doubleArrayOf(35.2,-97.0), doubleArrayOf(35.1,-97.0), doubleArrayOf(35.1,-97.2))
        val warning = Alert("a","Warning","","","","",snap.scan.plusSeconds(60),"","",listOf(ring))
        val alerts = WatchAlerts(area=listOf(warning,warning.copy(id="b",polygons=emptyList())))
        assertEquals(listOf(warning),snap.warnings(alerts,snap.scan))
        assertTrue(snap.warnings(alerts,snap.scan.plusSeconds(60)).isEmpty())
        assertTrue(snap.copy(archive=true).warnings(alerts,snap.scan).isEmpty())
        assertTrue(snap.copy(cell=snap.cell.copy(lat=35.4)).warnings(alerts,snap.scan).isEmpty())
    }
}

class SpreadJumpTest {
    private val a = ForecastLine("t2m","Temperature","°F",0,"hrrr","HRRR",0,Instant.EPOCH,
        "done",null,4,longArrayOf(10,20,30,40),listOf(5.0,20.0,16.0,19.0))
    private val b = a.copy(model="rap",times=longArrayOf(10,25,30,40),values=listOf(19.0,50.0,14.0,17.0))

    @Test fun useExactTimesAndEarliestFutureTie() {
        val jumps = spreadJumps(listOf(a,b),10,11)
        assertEquals(listOf(10L,30L),jumps.map { it.time })
        assertEquals(listOf(14.0,2.0),jumps.map { it.value })
        assertTrue(spreadJumps(listOf(a,b),20,41).isEmpty())
        assertTrue(spreadJumps(listOf(a,b,a.copy(model="gfs",values=listOf(null))),10,11).isEmpty())
    }

    @Test fun skipAmbiguousAndIncompatibleValues() {
        for (bad in listOf(a,b.copy(unit="°C"),b.copy(product="gust"),
            b.copy(times=longArrayOf(10,10)),b.copy(values=listOf(Double.NaN)),b.copy(run=Instant.ofEpochSecond(50)))) {
            assertTrue(spreadJumps(listOf(a,bad),10,11).isEmpty())
        }
        assertTrue(spreadJumps(listOf(a,b).map { it.copy(product="precip") },10,11).isEmpty())
    }
}
