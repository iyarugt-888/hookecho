package io.hookecho.HookEcho

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.io.IOException
import java.nio.file.Files

/** A saved point, radius or zone, through to what is (and is not) announced. */
class AlertPassTest {
    private val dir: File = Files.createTempDirectory("alerts").toFile().apply { deleteOnExit() }
    private var now = 1_000_000_000L
    private var enabled = true
    private val shown = ArrayList<Pair<AlertPass.Post, Boolean>>()
    private val revised = ArrayList<Pair<AlertPass.Post, Boolean>>()
    private var blocked = false
    private val asked = ArrayList<String>()

    private val sink = object : AlertPass.Sink {
        override fun show(post: AlertPass.Post, sound: Boolean): Boolean {
            if (blocked) return false
            shown.add(post to sound)
            return true
        }
        override fun revise(post: AlertPass.Post, ended: Boolean) { revised.add(post to ended) }
    }

    /** A stand-in for api.weather.gov: `/points` is Oklahoma, everything else is [active]. */
    private var active: List<JSONObject> = emptyList()
    private var answer: (String) -> String? = { null }
    private val server = Nws.Http { url, _ ->
        asked.add(url)
        answer(url) ?: when {
            "/points/" in url ->
                """{"properties":{"relativeLocation":{"properties":{"state":"OK"}}}}"""
            // The server resolves zones for a point; polygons come with either request.
            else -> list(active.filter { "point=" in url || it.has("geometry") && !it.isNull("geometry") })
        }
    }

    private fun list(a: List<JSONObject>) = JSONObject().put("features", JSONArray(a)).toString()

    private fun alert(
        id: String, event: String = "Tornado Warning", type: String = "Alert",
        replaces: List<String> = emptyList(), ring: List<List<Double>>? = null, status: String = "Actual",
        threat: String? = null, vtec: String? = null, tags: Map<String, String> = emptyMap(),
    ) = JSONObject().put(
        "properties",
        JSONObject().put("id", id).put("event", event).put("headline", "$event headline $id")
            .put("messageType", type).put("status", status)
            .put("references", JSONArray(replaces.map { JSONObject().put("identifier", it) }))
            .put("parameters", JSONObject().apply {
                threat?.let { put("tornadoDamageThreat", JSONArray(listOf(it))) }
                vtec?.let { put("VTEC", JSONArray(listOf(it))) }
                tags.forEach { (k, v) -> put(k, JSONArray(listOf(v))) }
            }),
    ).put(
        "geometry",
        ring?.let { JSONObject().put("type", "Polygon").put("coordinates", JSONArray(listOf(JSONArray(it.map { p -> JSONArray(p) })))) }
            ?: JSONObject.NULL,
    )

    private fun save(vararg markers: Triple<String, Double, Double>, radius: Double = 0.0, zone: List<List<Double>>? = null) {
        val root = JSONObject().put("markers", JSONArray(markers.map {
            JSONObject().put("name", it.first).put("lat", it.second).put("lon", it.third).put("alert_radius_mi", radius)
        }))
        if (zone != null) root.put(
            "alert_polygons",
            JSONArray(listOf(JSONObject().put("name", "Farm").put("ring", JSONArray(zone.map { JSONArray(it) })))),
        )
        File(dir, "config").mkdirs()
        File(dir, "config/settings.json").writeText(root.toString())
    }

    private var log = DeliveredLog()

    private fun pass(quiet: Boolean = false, http: Nws.Http = server, restore: Boolean = false, lastVerified: (String) -> Long = { 0 }) =
        AlertPass(
            http, { Nws.watched(dir) }, Nws.StateCache(File(dir, "alert_states.txt")), sink, quiet,
            { enabled }, { now }, restore,
        ).run(log, lastVerified)

    /** The record as another schedule, or a restarted process, would read it. */
    private fun restart() { log = DeliveredLog.parse(log.json(), null, now) }

    private val home = Triple("Home", 35.28, -97.30)
    private val work = Triple("Work", 35.40, -97.50)

    /** 1.6 km wide, 40 km long, about 11 miles west of Home: between the rim samples. */
    private val sliver = listOf(
        listOf(-97.505, 35.10), listOf(-97.487, 35.10), listOf(-97.487, 35.46), listOf(-97.505, 35.46), listOf(-97.505, 35.10),
    )

    @Test
    fun aZoneAlertAtASavedPointIsAnnouncedOnce() {
        save(home)
        active = listOf(alert("a", "Winter Storm Warning"))
        val out = pass()
        assertEquals(1, shown.size)
        assertEquals("Winter Storm Warning", shown[0].first.event)
        assertEquals(listOf("Home"), shown[0].first.names)
        assertTrue(out.hot)
        assertEquals(1, out.verified.size)
        pass(); restart(); pass()
        assertEquals("no repeat, in the same process or after a restart", 1, shown.size)
    }

    @Test
    fun aPolygonInsideAWatchCircleIsAnnounced() {
        save(home, radius = 12.0)
        // The point requests do not return it: no sample is inside.
        answer = { url -> if ("point=" in url) list(emptyList()) else null }
        active = listOf(alert("a", ring = sliver))
        pass()
        assertEquals(1, shown.size)
        shown.clear(); log = DeliveredLog()
        save(home, radius = 8.0)
        pass()
        assertEquals("the same polygon is outside a smaller circle", 0, shown.size)
    }

    @Test
    fun aPolygonCrossingADrawnZoneIsAnnounced() {
        save(zone = listOf(listOf(-97.6, 35.25), listOf(-97.4, 35.25), listOf(-97.4, 35.30), listOf(-97.6, 35.30)))
        answer = { url -> if ("point=" in url) list(emptyList()) else null }
        active = listOf(alert("a", ring = sliver))
        pass()
        assertEquals(listOf("Farm"), shown.single().first.names)
    }

    @Test
    fun oneAlertOverTwoPlacesIsOneNotificationNamingBoth() {
        save(home, work)
        active = listOf(alert("a", "Winter Storm Warning"))
        pass()
        assertEquals(listOf("Home", "Work"), shown.last().first.names)
        assertEquals(1, shown.count { it.second })
        assertEquals(1, shown.map { it.first.slot }.toSet().size)
    }

    @Test
    fun anOfficialUpdateIsAnnouncedInTheSameNotification() {
        save(home)
        active = listOf(alert("a"))
        pass()
        active = listOf(alert("b", type = "Update", replaces = listOf("a"), threat = "CATASTROPHIC"))
        pass()
        assertEquals(2, shown.count { it.second })
        assertEquals(shown[0].first.slot, shown[1].first.slot)
        assertEquals(Nws.TIER_EMERGENCY, shown[1].first.tier)
        restart()
        active = listOf(alert("c", type = "Update", replaces = listOf("a", "b")))
        pass()
        assertEquals("a chain stays in one place", shown[0].first.slot, shown[2].first.slot)
        pass(); pass()
        assertTrue("a replaced alert has not ended", revised.isEmpty())
    }

    @Test
    fun anUpdateSplitInTwoKeepsBothParts() {
        save(home)
        active = listOf(alert("a"))
        pass()
        active = listOf(
            alert("b", type = "Update", replaces = listOf("a")),
            alert("c", type = "Update", replaces = listOf("a")),
        )
        pass()
        assertNotEquals(shown[1].first.slot, shown[2].first.slot)
    }

    @Test
    fun aReplacedMessageIsNotAnnouncedBesideItsUpdate() {
        // Newest first in one reply, with the original never seen before.
        save(home)
        active = listOf(alert("b", type = "Update", replaces = listOf("a")), alert("a"))
        pass()
        assertEquals(listOf("Tornado Warning headline b"), shown.map { it.first.headline })
        // Later, from a server that has not caught up.
        restart()
        active = listOf(alert("a"))
        pass()
        assertEquals(1, shown.size)
        // Or that still offers it after the cancellation of a warning this phone never showed.
        active = listOf(alert("d", type = "Cancel", replaces = listOf("c")))
        pass()
        active = listOf(alert("c"))
        assertFalse(pass().hot)
        assertEquals(1, shown.size)
    }

    private fun vtec(action: String, etn: String = "0012") = "/O.$action.KOUN.TO.W.$etn.240427T0100Z-240427T0145Z/"

    @Test
    fun anUpdateWhosePredecessorWasMissedStillTakesOverTheNotification() {
        save(home)
        active = listOf(alert("a", vtec = vtec("NEW")))
        pass()
        // "b" was issued and replaced while the phone was offline.
        answer = { throw IOException("offline") }
        pass()
        answer = { null }
        restart()
        active = listOf(alert("c", type = "Update", replaces = listOf("b"), vtec = vtec("CON")))
        pass(); pass(); pass()
        assertEquals(2, shown.size)
        assertEquals(shown[0].first.slot, shown[1].first.slot)
        assertTrue("replaced, not ended", revised.isEmpty())
        active = listOf(alert("e", vtec = vtec("NEW", "0013")))
        pass()
        assertNotEquals("another event", shown[0].first.slot, shown[2].first.slot)
    }

    @Test
    fun twoCurrentPartsOfOneEventKeepTheirOwnNotifications() {
        save(home)
        active = listOf(alert("a1", vtec = vtec("NEW")))
        pass()
        active = listOf(alert("a2", vtec = vtec("NEW")), alert("a1", vtec = vtec("NEW")))
        pass(); pass(); pass()
        assertEquals(2, shown.map { it.first.slot }.toSet().size)
        assertTrue(revised.isEmpty())
    }

    @Test
    fun aMessageWhoseEventIsOverIsNotAnnouncedAndCallsOffTheOneThatWas() {
        save(home)
        active = listOf(alert("x", type = "Update", vtec = vtec("UPG")))
        pass()
        assertTrue(shown.isEmpty())
        active = listOf(alert("a", vtec = vtec("NEW", "0013")))
        pass()
        active = listOf(alert("b", type = "Update", replaces = listOf("a"), vtec = vtec("CAN", "0013")))
        pass()
        assertEquals(1, shown.map { it.first.slot }.toSet().size)
        assertTrue(shown.last().first.cancelled)
    }

    @Test
    fun aWarningAboutToExpireStandsUntilItsOwnEndNotTheMessages() {
        val end = java.time.Instant.parse("2024-04-27T01:45:00Z").toEpochMilli()
        fun expiring(id: String) = alert(id, type = "Update", replaces = listOf("a"), vtec = vtec("EXP")).apply {
            // Listed for an hour after the warning ends, as the service does.
            getJSONObject("properties").put("expires", "2024-04-27T02:45:00Z")
        }
        now = end - 600_000
        save(home)
        active = listOf(alert("a", vtec = vtec("NEW")))
        pass()
        active = listOf(expiring("b"))
        assertTrue(pass().hot)
        assertFalse(shown.last().first.cancelled)
        assertEquals(end, shown.last().first.expiresAt)
        now = end
        pass(); pass()
        assertFalse(shown.any { it.first.cancelled })
        assertTrue("ended", revised.last().second)
        // Nor is it news once it is over.
        log = DeliveredLog(); shown.clear()
        pass()
        assertTrue(shown.isEmpty())
    }

    @Test
    fun anUnreadableEntryLeavesThePlaceUncheckedButDeliversTheRest() {
        save(home)
        active = listOf(JSONObject().put("properties", JSONObject.NULL), alert("a"))
        val out = pass()
        assertEquals(1, shown.size)
        assertTrue(out.verified.isEmpty())
        assertEquals(Failure.BAD_REPLY, out.failure)
    }

    @Test
    fun quietHoursLetThroughEverythingTheSettingPromises() {
        save(home)
        val loud = listOf(
            alert("1", "Severe Thunderstorm Warning", tags = mapOf("thunderstormDamageThreat" to "DESTRUCTIVE")),
            alert("2", "Flash Flood Warning", tags = mapOf("flashFloodDamageThreat" to "CATASTROPHIC")),
            alert("3", tags = mapOf("tornadoDetection" to "OBSERVED")),
            alert("4").apply { getJSONObject("properties").put("description", "This is a particularly dangerous situation.") },
        )
        active = loud + alert("5", "Severe Thunderstorm Warning", tags = mapOf("thunderstormDamageThreat" to "CONSIDERABLE"))
        pass(quiet = true)
        assertEquals(listOf("1", "2", "3", "4"), shown.map { it.first.headline.takeLast(1) })
        assertTrue(shown.all { it.second && it.first.tier == Nws.TIER_EMERGENCY })
    }

    @Test
    fun aRebootPutsWhatWasShownBackSilentlyAndNothingElse() {
        save(home)
        active = listOf(alert("a"))
        pass()
        active = listOf(alert("a"), alert("held"))
        pass(quiet = true)
        restart()
        pass(restore = true)
        assertEquals(listOf(true, false), shown.map { it.second })
        assertEquals(shown[0].first.slot, shown[1].first.slot)
        assertEquals(listOf("Home"), shown[1].first.names)
    }

    @Test
    fun aNullHeadlineIsNotTheWordNull() {
        save(home)
        active = listOf(alert("a").apply { getJSONObject("properties").put("headline", JSONObject.NULL) })
        pass()
        assertEquals("Tornado Warning", shown.single().first.headline)
    }

    @Test
    fun aCancellationReplacesTheAlertAndIsNotAWarning() {
        save(home)
        active = listOf(alert("a"))
        pass()
        active = listOf(alert("b", type = "Cancel", replaces = listOf("a")))
        val out = pass()
        assertTrue(shown[1].first.cancelled)
        assertEquals(shown[0].first.slot, shown[1].first.slot)
        assertFalse(out.hot)
        active = listOf(alert("z", type = "Cancel", replaces = listOf("never-seen")))
        pass()
        assertEquals("nothing to call off", 2, shown.size)
    }

    @Test
    fun anAlertThatLeavesTheListEndsOnlyAfterTwoVerifiedPasses() {
        save(home)
        active = listOf(alert("a"))
        pass()
        active = emptyList()
        answer = { throw IOException("offline") }
        repeat(3) { pass() }
        assertTrue("silence from a dead network ends nothing", revised.isEmpty())
        answer = { null }
        pass()
        assertTrue(revised.isEmpty())
        restart(); pass()
        assertEquals(listOf(true), revised.map { it.second })
        // Back again: a lagging server, not a new warning.
        active = listOf(alert("a"))
        pass()
        assertEquals(listOf(true, false), revised.map { it.second })
        assertEquals(1, shown.size)
    }

    @Test
    fun anAnswerForAPlaceThatMovedIsDropped() {
        save(home)
        active = listOf(alert("a"))
        val old = Nws.watched(dir).single().key
        answer = { url ->
            // The marker is dragged away while its request is in flight.
            if ("point=" in url) save(Triple("Home", 40.0, -90.0))
            null
        }
        val out = pass()
        assertTrue(shown.isEmpty())
        assertFalse(old in out.verified)
        assertEquals(listOf(Nws.watched(dir).single().key), out.watched.map { it.key })
        assertTrue("the new spot has not been checked", out.verified.isEmpty())
    }

    @Test
    fun aPlaceMovedUnderAKnownAlertUpdatesWithoutSounding() {
        save(home)
        active = listOf(alert("a", "Winter Storm Warning"))
        pass()
        save(home, work)
        pass()
        assertEquals(listOf(true, false), shown.map { it.second })
        assertEquals(listOf("Home", "Work"), shown[1].first.names)
    }

    @Test
    fun anAlertThatCouldNotBeShownIsShownOnceItCanBe() {
        save(home)
        active = listOf(alert("a"))
        blocked = true
        pass(); restart()
        blocked = false
        pass()
        assertEquals(1, shown.count { it.second })
    }

    @Test
    fun quietHoursHoldBackAllButEmergencies() {
        save(home)
        active = listOf(alert("a"))
        pass(quiet = true)
        assertTrue(shown.isEmpty())
        pass(quiet = false)
        assertTrue("it does not sound when the window ends", shown.isEmpty())
        active = listOf(alert("b", type = "Update", replaces = listOf("a"), threat = "CATASTROPHIC"))
        pass(quiet = true)
        assertEquals(1, shown.size)
        // A routine update during quiet hours corrects the notification without sounding.
        active = listOf(alert("c", type = "Update", replaces = listOf("a", "b")))
        pass(quiet = true)
        assertEquals(1, shown.size)
        assertEquals(listOf(false), revised.map { it.second })
        repeat(3) { pass(quiet = true) }
        assertEquals(1, revised.size)
    }

    @Test
    fun aFailedRequestIsNeverNoAlerts() {
        save(home, work)
        for ((reply, why) in listOf<Pair<(String) -> String?, Failure>>(
            { _: String -> throw IOException("offline") } to Failure.NETWORK,
            { _: String -> throw Nws.HttpStatus(503) } to Failure.SERVER,
            { _: String -> "<html>Sign in to Wi-Fi</html>" } to Failure.BAD_REPLY,
            { _: String -> "{\"title\":\"oops\"}" }.let { f -> { u: String -> if ("/points/" in u) null else f(u) } } to Failure.BAD_REPLY,
        )) {
            answer = reply
            val out = pass()
            assertEquals(why, out.failure)
            assertTrue(out.verified.isEmpty())
            assertEquals(2, out.failures.size)
        }
    }

    @Test
    fun aDeadNetworkIsGivenUpOnQuickly() {
        save(home, work, Triple("Lake", 35.0, -97.0), radius = 10.0)
        answer = { throw IOException("timeout") }
        pass()
        assertEquals(2, asked.size)
    }

    @Test
    fun onePlaceFailingLeavesTheOtherVerified() {
        save(home, work)
        answer = { url -> if ("point=35.2800" in url) throw Nws.HttpStatus(500) else null }
        val out = pass()
        assertEquals(1, out.verified.size)
        assertEquals(Failure.SERVER, out.failure)
    }

    @Test
    fun aSlowPassStopsInTimeAndStartsWithTheStalestPlaceNextTime() {
        save(home, work)
        val keys = Nws.watched(dir).map { it.key }
        val slow = Nws.Http { url, left ->
            assertTrue(left <= AlertPass.LIMIT_MS)
            if ("point=" in url) now += 44_500
            server.get(url, left)
        }
        val first = pass(http = slow)
        assertEquals(setOf(keys[0]), first.verified)
        assertEquals(Failure.OUT_OF_TIME, first.failures[keys[1]])
        val second = pass(http = slow, lastVerified = { if (it == keys[0]) 5L else 0L })
        assertEquals(setOf(keys[1]), second.verified)
    }

    @Test
    fun switchingOffPartWayAnnouncesNothing() {
        save(home)
        active = listOf(alert("a"))
        answer = { enabled = false; null }
        pass()
        assertTrue(shown.isEmpty())
    }

    @Test
    fun testMessagesAreNotWarnings() {
        save(home)
        active = listOf(alert("a", status = "Test"), alert("b", "Special Weather Statement"))
        pass()
        assertTrue(shown.isEmpty())
    }

    @Test
    fun aWatchCircleAlsoAsksForTheNeighbouringState() {
        save(home, radius = 20.0)
        answer = { url ->
            if ("/points/" in url && !url.endsWith("35.2800,-97.3000")) {
                """{"properties":{"relativeLocation":{"properties":{"state":"TX"}}}}"""
            } else null
        }
        pass(); asked.clear(); pass()
        assertTrue(asked.any { it.endsWith("area=OK,TX") })
        assertTrue("looked up once", asked.none { "/points/" in it })
    }

    @Test
    fun aPlaceOutsideTheServiceAreaStillHasItsPointAnswer() {
        save(home)
        answer = { url -> if ("/points/" in url) throw Nws.HttpStatus(404) else null }
        val out = pass()
        assertEquals(null, out.failure)
        assertEquals(1, out.verified.size)
    }

    @Test
    fun aPlaceAbroadIsUnverifiedButNotAFault() {
        save(home, Triple("London", 51.5, -0.1))
        answer = { url -> if ("51.5000" in url) throw Nws.HttpStatus(400) else null }
        val out = pass()
        assertEquals("it must not shorten the retry", null, out.failure)
        assertEquals(1, out.verified.size)
        assertEquals(listOf(Failure.OUTSIDE), out.failures.values.toList())
    }

    @Test
    fun theOldIdListCarriesOver() {
        save(home)
        active = listOf(alert("a"))
        log = DeliveredLog.parse(null, "x\na\n", now)
        pass()
        assertTrue(shown.isEmpty())
        active = listOf(alert("b", type = "Update", replaces = listOf("a")))
        pass()
        assertEquals("a".hashCode(), shown.single().first.slot)
    }

    @Test
    fun anActiveAlertIsNeverForgottenOnABusyDay() {
        save(home)
        active = listOf(alert("long-lived"))
        pass()
        for (i in 0 until 400) {
            now += 60_000
            active = listOf(alert("long-lived"), alert("n$i"))
            pass()
        }
        assertEquals(1, shown.count { it.first.headline.endsWith("long-lived") })
        assertTrue(log.entries.size <= 201)
    }

    @Test
    fun aBrokenSettingsFileIsAFailureNotAnEmptyList() {
        File(dir, "config").mkdirs()
        File(dir, "config/settings.json").writeText("{\"markers\": [")
        assertEquals(Failure.SETTINGS, pass().failure)
    }

    private fun timed(id: String, whenMs: Long, polygon: Boolean = false): JSONObject =
        alert(id, ring = if (polygon) sliver else null).apply {
            val time = java.time.Instant.ofEpochMilli(whenMs).atOffset(java.time.ZoneOffset.ofHours(-6))
            getJSONObject("properties").put("expires", time.toString())
        }

    @Test
    fun anExpiredPointOrPolygonDoesNotSoundOrKeepPollingHot() {
        save(home, radius = 20.0)
        active = listOf(timed("polygon", now - 1, true), timed("point", now))
        assertFalse(pass().hot)
        assertTrue(shown.isEmpty())
        active = listOf(timed("point", now + 60_000))
        assertTrue(pass().hot)
        assertEquals(now + 60_000, shown.single().first.expiresAt)
    }

    @Test
    fun aChangedDeadlineRefreshesTheSameSlotSilentlyEvenAfterRestart() {
        save(home)
        active = listOf(timed("a", now + 60_000))
        pass()
        restart()
        pass()
        assertTrue(revised.isEmpty())
        active = listOf(timed("a", now + 120_000))
        pass()
        restart()
        pass()
        assertEquals(1, shown.size)
        assertEquals(shown.single().first.slot, revised.single().first.slot)
        assertEquals(now + 120_000, revised.single().first.expiresAt)
        assertFalse(revised.single().second)
    }

    @Test
    fun malformedExpiryDoesNotHideAWarningAndCancellationStillReplacesIt() {
        save(home)
        active = listOf(alert("a").apply { getJSONObject("properties").put("expires", "bad") })
        pass()
        assertEquals(null, shown.single().first.expiresAt)
        active = listOf(alert("b", type = "Cancel", replaces = listOf("a")).apply {
            getJSONObject("properties").put("expires", java.time.Instant.ofEpochMilli(now).toString())
        })
        pass()
        assertTrue(shown.last().first.cancelled)
        restart()
        save(home, work)
        active = listOf(alert("a"))
        assertFalse(pass().hot)
        assertEquals("an old server reply cannot overwrite the cancellation", 2, shown.size)
    }

    @Test
    fun widgetReportsPartialCoverageAndKeepsOnlyCurrentMessages() {
        val warning = Nws.Alert("a", "Tornado Warning", "a", Nws.TIER_WARNING, expiresAt = now + 10)
        val expired = warning.copy(id = "b", event = "Expired", expiresAt = now)
        val result = widgetSummary(listOf("Home" to listOf(warning, expired), "Work" to null), now) { "4 PM" }
        assertTrue(result.incomplete)
        assertEquals("Tornado Warning — Home · expires 4 PM", result.text)
        val over = widgetSummary(listOf("Home" to listOf(expired.copy(runsOut = true))), now) { "" }
        assertEquals("No active alerts at saved points", over.text)
        assertFalse(over.incomplete)
        val cancel = warning.copy(id = "c", cancelled = true, replaces = listOf("a"))
        val clear = widgetSummary(listOf("Home" to listOf(warning, cancel)), now) { "" }
        assertEquals("No active alerts at saved points", clear.text)
        assertEquals("Could not verify all locations", widgetSummary(listOf("Home" to null), now) { "" }.text)
    }

    @Test
    fun theWidgetGivesNoAllClearOnWhatItCouldNotReadOrThatRanOutEarly() {
        val at = java.time.Instant.parse("2024-04-27T01:40:00Z").toEpochMilli()
        fun said(vararg a: JSONObject) = widgetSummary(widgetAnswer("Home", list(a.toList())), at) { "" }.text
        fun expiring(expires: String) = alert("x", type = "Update", vtec = vtec("EXP")).apply {
            getJSONObject("properties").put("expires", expires)
        }
        val unread = JSONObject().put("properties", JSONObject.NULL)
        assertEquals("No active alerts at saved points", said())
        assertEquals("Could not verify all locations", said(unread))
        assertTrue(said(unread, alert("a")).startsWith("Tornado Warning"))
        assertEquals("Could not verify all locations", widgetSummary(widgetAnswer("Home", "<html>"), at) { "" }.text)
        // The event ends at 1:45. Its message is listed until later, or runs out before.
        assertTrue(said(expiring("2024-04-27T02:45:00Z")).startsWith("Tornado Warning"))
        assertEquals("Could not verify all locations", said(expiring("2024-04-27T01:35:00Z")))
    }
}
