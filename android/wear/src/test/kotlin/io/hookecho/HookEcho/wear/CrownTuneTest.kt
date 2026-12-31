package io.hookecho.HookEcho.wear

import org.junit.After
import org.junit.Assert.*
import org.junit.Test
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import kotlin.random.Random

/**
 * Synthetic crown and touch input. Times and sizes here are made up: they show what the code does
 * with a turn, not how a hand turns a crown.
 */
class CrownTuneTest {
    private val fast = listOf(38f to 90L, -40f to 90L, 30f to 90L)
    private val slow = listOf(38f to 420L, -40f to 420L, 30f to 420L)

    @After fun reset() { CrownTune.now = CrownTuning() }

    /** Each stroke as events 16 ms apart, reversing after [strokes]' own waits. True when recognised. */
    private fun gesture(tuning: CrownTuning, strokes: List<Pair<Float, Long>>, start: Long = 10_000): Boolean {
        val g = CrownGesture { tuning.window }
        var t = start
        var hit = false
        for ((i, s) in strokes.withIndex()) {
            if (i > 0) t += s.second
            for (n in 0 until 3) {
                if (n > 0) t += 16
                hit = hit or g.feed(s.first / 3 * tuning.gain, t).select
            }
        }
        return hit
    }

    @Test fun theDefaultsMoveAtOnceAndKeepTheOldTiming() {
        val d = WatchSettings().crown
        assertEquals(CrownTuning(), d)
        assertEquals(1f, d.gain, 0f)
        assertEquals(360L, d.window)
        assertEquals(CrownHaptics.Normal, d.haptics)
        assertFalse(d.rim)
        assertFalse("the gesture is asked for", d.gesture)
        assertEquals("Normal", crownText(d))
        assertTrue(CrownTuning.WINDOWS.all { it < CrownGesture.REST })
        assertEquals(CrownHaptics.Normal, CrownHaptics.saved("from a later version"))
    }

    @Test fun slowAndFastHandsBothFitASetting() {
        assertTrue(gesture(CrownTuning(), fast))
        assertFalse("the default gives up at 360 ms", gesture(CrownTuning(), slow))
        assertTrue(gesture(CrownTuning(reversal = 2), slow))
        val timid = listOf(9f to 90L, -9f to 90L, 9f to 90L)
        assertFalse(gesture(CrownTuning(), timid))
        assertTrue(gesture(CrownTuning(sensitivity = 2), timid))
        val heavy = listOf(150f to 90L, -150f to 90L, 60f to 90L)
        assertFalse(gesture(CrownTuning(), heavy))
        assertTrue(gesture(CrownTuning(sensitivity = 0), heavy))
    }

    @Test fun aCancelledGestureGivesBackEveryPixelItHeld() {
        for (px in listOf(listOf(30f), listOf(30f, -20f), listOf(30f, -4f, 10f), listOf(60f, 60f))) {
            val g = CrownGesture()
            var t = 5_000L
            var out = 0f
            for (p in px) { val r = g.feed(p, t); assertFalse(r.select); out += r.move; t += 100 }
            out += g.expire().move
            assertEquals("$px", px.sum(), out, 0.001f)
        }
    }

    @Test fun ordinaryTurningNeverOpensAnything() {
        val random = Random(7)
        for (tuning in CrownTuning.WINDOWS.indices.flatMap { w -> CrownTuning.GAINS.indices.map { CrownTuning(it, w) } }) {
            val g = CrownGesture { tuning.window }
            var t = 0L
            repeat(4_000) {
                // A turn one way, with the small backlash a detent gives, then sometimes a rest.
                val way = if (random.nextBoolean()) 1f else -1f
                repeat(random.nextInt(2, 14)) {
                    t += random.nextLong(8, 60)
                    val px = way * random.nextInt(4, 24) * if (random.nextInt(8) == 0) -0.1f else 1f
                    assertFalse(g.feed(px * tuning.gain, t).select)
                }
                t += if (random.nextInt(3) == 0) random.nextLong(600, 3_000) else random.nextLong(510, 545)
            }
        }
    }

    @Test fun scrubbingBackAndForthWithoutARestDoesNotSelect() {
        val g = CrownGesture()
        var t = 0L
        // From rest, clockwise-back-clockwise is the gesture itself; begun the other way it is not.
        g.feed(-40f, t)
        g.feed(-40f, t + 60)
        t += 60
        repeat(200) { t += 120; assertFalse(g.feed(if (it % 2 == 0) 40f else -40f, t).select) }
    }

    // --- Touch -----------------------------------------------------------------------------------

    private val size = 456

    /** Draw along the rim through [turns] (radians, clockwise positive); the crown travel it makes. */
    private fun rim(vararg turns: Double, radius: Double = 0.92, steps: Int = 20): List<Float> {
        val r = RimCrown()
        var a = -PI / 2
        fun x() = (size / 2 + cos(a) * radius * size / 2).toFloat()
        fun y() = (size / 2 + sin(a) * radius * size / 2).toFloat()
        r.down(x(), y(), size, size)
        return turns.map { turn ->
            var px = 0f
            repeat(steps) { a += turn / steps; px += r.move(x(), y(), size, size) ?: 0f }
            px
        }.also { r.end() }
    }

    @Test fun aFingerOnTheRimTurnsTheSameStream() {
        val full = rim(2 * PI, steps = 90).single()
        assertEquals((2 * PI * RimCrown.PX_PER_RADIAN).toFloat(), full, 0.5f)
        assertEquals(-full, rim(-2 * PI, steps = 90).single(), 0.5f)
        // The three strokes, by touch, without lifting.
        val strokes = rim(0.45, -0.45, 0.35)
        assertTrue(gesture(CrownTuning(), strokes.map { it to 100L }))
        // Frames step and a list closes at its end just as with the crown.
        val steps = CrownSteps(FRAME_STEP_PX)
        assertEquals(8, rim(2 * PI, steps = 90).sumOf { steps.feed(it) })
        val exit = EdgeExit()
        assertTrue(exit.push(rim(-1.7).single()))
        assertFalse(EdgeExit().push(rim(-1.2).single()))
    }

    @Test fun tapsSwipesAndPansAreNotTurns() {
        val r = RimCrown()
        // A tap with a little wobble on the rim.
        r.down(440f, 228f, size, size)
        assertEquals(0f, r.move(440f, 232f, size, size)!!, 0f)
        assertFalse(r.claimed)
        // The system's back swipe: from the left edge straight in.
        r.down(8f, 228f, size, size)
        for (x in 12..200 step 6) r.move(x.toFloat(), 230f, size, size)
        assertFalse(r.claimed)
        // A pan that starts in the middle and crosses the rim.
        r.down(228f, 228f, size, size)
        for (x in 230..450 step 10) assertNull(r.move(x.toFloat(), 260f, size, size))
        assertFalse(r.claimed)
    }

    @Test fun aTurnThatWandersInLetsGo() {
        val r = RimCrown()
        fun at(a: Double, rad: Double) = floatArrayOf((228 + cos(a) * 228 * rad).toFloat(), (228 + sin(a) * 228 * rad).toFloat())
        at(0.0, 0.92).let { r.down(it[0], it[1], size, size) }
        for (i in 1..10) at(i * 0.03, 0.92).let { r.move(it[0], it[1], size, size) }
        assertTrue(r.claimed)
        at(0.35, 0.3).let { assertEquals(0f, r.move(it[0], it[1], size, size)!!, 0f) }
        at(0.9, 0.92).let { assertNull(r.move(it[0], it[1], size, size)) }
        assertTrue("the rest of the touch still belongs to the turn", r.claimed)
        r.end()
        assertFalse(r.claimed)
    }

    // --- Calibration -----------------------------------------------------------------------------

    private fun practise(vararg strokes: List<Pair<Float, Long>>) = CrownPractice().apply {
        var t = 1_000L
        for (s in strokes) {
            t += 900
            for ((i, p) in s.withIndex()) { if (i > 0) t += p.second; feed(p.first, t) }
        }
        finish()
    }

    @Test fun calibrationFitsTheHandAndOnlyWhenItKnows() {
        assertNull("two tries are not enough", practise(slow, slow).suggestion(CrownTuning()))
        assertEquals(2, practise(slow, slow, slow).suggestion(CrownTuning())!!.reversal)
        val timid = listOf(9f to 90L, -9f to 90L, 9f to 90L)
        assertEquals(CrownTuning(sensitivity = 2), practise(timid, timid, timid).suggestion(CrownTuning()))
        assertEquals("what works is left alone", CrownTuning(), practise(fast, fast, fast).suggestion(CrownTuning()))
        val mine = CrownTuning(haptics = CrownHaptics.Off, rim = true)
        assertEquals("only what was measured changes", mine.copy(reversal = 2), practise(slow, slow, slow).suggestion(mine))
        assertNull("one turn is not a try", practise(listOf(40f to 0L), listOf(40f to 0L), listOf(40f to 0L)).suggestion(CrownTuning()))
        val hopeless = listOf(40f to 0L, -40f to 530L, 40f to 530L)
        assertNull("nothing fits", practise(hopeless, hopeless, hopeless).suggestion(CrownTuning()))
    }

    @Test fun aSuggestionIsRecognisedByTheRealGesture() {
        val random = Random(3)
        var checked = 0
        repeat(500) {
            val hand = List(3) { listOf(
                random.nextInt(6, 150).toFloat() to 0L,
                -random.nextInt(6, 150).toFloat() to random.nextLong(60, 520),
                random.nextInt(6, 90).toFloat() to random.nextLong(60, 520),
            ) }
            val t = practise(*hand.toTypedArray()).suggestion(CrownTuning()) ?: return@repeat
            checked++
            for (h in hand) {
                val g = CrownGesture { t.window }
                var at = 5_000L
                assertTrue("$h with $t", h.map { (px, wait) -> at += wait; g.feed(px * t.gain, at) }.last().select)
            }
        }
        assertTrue("$checked hands", checked > 20)
    }

    @Test fun theBusTurnsByTheSensitivityAndDefaultsChangeNothing() {
        val got = mutableListOf<Float>()
        val h: (Float) -> Unit = { got += it }
        CrownBus.push(h)
        try {
            CrownBus.dispatch(20f)
            CrownTune.now = CrownTuning(sensitivity = 2)
            CrownBus.dispatch(20f)
            assertEquals(listOf(20f, 30f), got)
        } finally {
            CrownBus.remove(h)
        }
    }

    // --- Restoring where the person was ----------------------------------------------------------

    private val now = java.time.Instant.parse("2026-12-24T20:00:00Z")
    private val site = Site("KATX", "Seattle", "WA", 48.2, -122.5)
    private fun alert(id: String, expires: java.time.Instant) =
        Alert(id, "Tornado Warning", "", "Extreme", "Immediate", "", expires, "", "")

    @Test fun theNestedRouteComesBackAndLeadsBackOut() {
        val before = RouteHistory("map").apply { open("dashboard"); open("alerts"); open("alert") }
        val after = RouteHistory("map").apply { restore(before.path) }
        assertEquals("alert", after.current)
        assertEquals("alerts", after.back())
        assertEquals("dashboard", after.back())
        assertEquals("map", after.back())
        assertEquals("map", RouteHistory("map").apply { restore(emptyList()) }.current)
    }

    @Test fun anAlertComesBackOnlyWhileItIsInForce() {
        val live = WatchAlerts(here = listOf(alert("a", now.plusSeconds(600))), hereAt = now)
        assertEquals("a", (restoreAlert("a", live, true, now) as Restored.Found).item.id)
        assertEquals(Restored.Gone, restoreAlert("a", live, true, now.plusSeconds(601)))
        assertEquals(Restored.Gone, restoreAlert("b", live, true, now))
        assertEquals(Restored.Waiting, restoreAlert("a", WatchAlerts(), false, now))
        assertEquals(Restored.Gone, restoreAlert("a", WatchAlerts(), true, now))
        assertEquals(Restored.Gone, restoreAlert(null, live, true, now))
    }

    @Test fun aStormComesBackOnlyFromACurrentScan() {
        val cell = StormCell("G9", 48.0, -122.0, 45f, 30f, emptyList())
        val key = TrackKey("KATX", "G9", now.epochSecond - 300, false)
        fun ask(k: TrackKey? = key, t: java.time.Instant? = now, failed: Boolean = false, archive: Boolean = false, cells: StormCells? = StormCells(t, listOf(cell))) =
            restoreTrack(k, site, cells, failed, archive, now)
        assertEquals(key, TrackKey.decode(key.encode()))
        assertNull(TrackKey.decode("KATX|G9"))
        assertEquals("the scan is the new one, not the saved one", now, (ask() as Restored.Found).item.scan)
        assertEquals(Restored.Waiting, ask(cells = null))
        assertEquals(Restored.Gone, ask(cells = null, failed = true))
        assertEquals("the id may be another storm by now", Restored.Gone, ask(key.copy(scan = now.epochSecond - 3_600)))
        assertEquals("an old table", Restored.Gone, ask(t = now.minusSeconds(1_000), k = key.copy(scan = now.epochSecond - 1_000)))
        assertEquals("another radar", Restored.Gone, ask(key.copy(site = "KTLX")))
        assertEquals(Restored.Gone, ask(key.copy(cell = "H1")))
        val old = now.minusSeconds(86_400)
        assertTrue(ask(TrackKey("KATX", "G9", old.epochSecond, true), old, archive = true) is Restored.Found)
        assertEquals(Restored.Gone, ask(TrackKey("KATX", "G9", old.epochSecond - 300, true), old, archive = true))
    }
}
