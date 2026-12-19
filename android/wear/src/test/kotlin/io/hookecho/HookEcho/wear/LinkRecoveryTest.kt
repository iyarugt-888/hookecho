package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.PointLink
import io.hookecho.HookEcho.wear.PointAttempt.Check
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class LinkRecoveryTest {
    @Test
    fun duplicateProgressCannotCrowdOutCompletion() {
        val inbox = PointClient.Inbox(PointAttempt("p", "t", "map-frame"))
        fun stage(name: String) = PointLink.envelope("t", "map-frame", 0).put("stage", name)
        inbox.offer("other", stage("failed"))
        inbox.offer("p", stage("done")) // missing body
        for (name in listOf("queued", "processing", "receiving"))
            repeat(20) { inbox.offer("p", stage(name)) }
        inbox.offer("p", stage("done").put("body", JSONObject()))
        inbox.offer("p", stage("failed"))
        assertEquals(listOf("queued", "processing", "receiving", "done"),
            List(4) { inbox.channel.tryReceive().getOrThrow().getString("stage") })
        assertTrue(inbox.channel.tryReceive().isFailure)
    }

    @Test
    fun receivingAnAssetIsProgressAndTransferFailureIsTerminal() {
        val a = PointAttempt("p", "t", "map-frame")
        val reply = PointLink.envelope("t", "map-frame", 0).put("stage", "receiving")
        assertTrue(a.advance("p", reply))
        assertFalse(a.advance("p", reply.put("stage", "processing")))
        assertTrue(a.advance("p", reply.put("stage", "transferFailed")))
        assertEquals(Check.Stop, a.check(true))
    }

    @Test
    fun lostAckRetransmitsOnlyOnce() {
        val a = PointAttempt("a", "t", "map-frame")
        assertEquals(Check.Resend, a.check(true))
        assertEquals(Check.Stop, a.check(true))
    }

    @Test
    fun droppedPeerCanRecoverButCannotRedirectOrReorder() {
        val a = PointAttempt("a", "t", "map-frame")
        val reply = PointLink.envelope("t", "map-frame", 0).put("stage", "processing")
        assertTrue(a.advance("a", reply))
        assertEquals(Check.Wait, a.check(true))
        assertEquals(Check.Offline, a.check(false))
        assertEquals(Check.Resend, a.check(true))
        assertFalse(a.advance("a", reply.put("stage", "queued")))
        assertEquals(Check.Offline, a.check(false))
        assertEquals(Check.Resume, a.check(true))
        reply.put("stage", "done").put("body", JSONObject())
        assertFalse(a.advance("b", reply))
        assertTrue(a.advance("a", reply))
        assertEquals(Check.Stop, a.check(true))
    }

    @Test
    fun acceptedPointJobNeverReplays() {
        val a = PointAttempt("p", "t", "point")
        assertTrue(a.advance("p", PointLink.envelope("t", "point", 0).put("stage", "queued")))
        assertEquals(Check.Offline, a.check(false))
        assertEquals(Check.Resume, a.check(true))
        repeat(3) { assertEquals(Check.Offline, a.check(false)) }
        assertEquals(Check.Stop, a.check(false))
    }

    private val key =
        WeatherKey(View(35.45, -97.5, 8.5), "KTLX", "hrrr", "temp", run = 1728000000L, lead = 120)
    private val now = key.run + 100

    private fun body() =
        key.request()
            .put("pixels", "test")
            .put("v", 1)
            .put("now", now)
            .put("done", true)
            .put("valid", key.run + 7200)
            .put("requestedRun", key.run)
            .put("projection", "EPSG:3857")
            .put("min", -65)
            .put("max", 61.5)

    @Test
    fun offlineInventoryVerifiesProvenanceBeforeDecode() {
        assertEquals(key, localFrame(body(), now)?.key)
        assertEquals(key, localFrame(body().put("_watchZoom", key.view.zoom), now)?.key)
        for (bad in
            listOf(
                body().put("lat", 36),
                body().put("field", "gust"),
                body().put("requestedRun", 0),
                body().put("valid", now),
                body().put("_watchZoom", 6),
                JSONObject(),
            )) assertNull(localFrame(bad, now))
        val dir = java.nio.file.Files.createTempDirectory("watch-history").toFile()
        try {
            val file = dir.resolve(digest(key.toString().toByteArray()))
            file.writeText(body().toString())
            dir.resolve("a".repeat(64)).writeText("invalid")
            dir.resolve("b".repeat(64)).writeText(body().toString())
            assertEquals(key, scanFrames(dir, now).single().single().key)
            file.writeText("x".repeat(PointLink.MAX_FRAME + 1))
            assertTrue(scanFrames(dir, now).isEmpty())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun timelineGroupsOnlyMatchingRunsAndViewports() {
        val first = LocalFrame(key, key.run + 7200, now)
        val second = first.copy(key = key.copy(lead = 180), valid = key.run + 10800)
        val series =
            localSeries(
                listOf(
                    second,
                    first,
                    first,
                    first.copy(key = key.copy(run = key.run - 3600)),
                    first.copy(key = key.copy(view = key.view.copy(zoom = 7.0))),
                    first.copy(key = key.copy(field = "dew")),
                )
            )
        assertEquals(4, series.size)
        assertEquals(listOf(first, second), series.first())
        val radar = first.copy(key = key.copy(source = "l2", field = "REF", lead = 0))
        assertEquals(
            2,
            localSeries(listOf(radar, radar.copy(key = radar.key.copy(lead = 3)))).single().size,
        )
    }
}
