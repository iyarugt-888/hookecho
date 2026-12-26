package io.hookecho.HookEcho

import org.junit.Assert.*
import org.junit.Test

/** The phone's half alone, with answers in every order they can come in. */
class RuleDeskTest {
    private val home = RuleLink.id()
    private val all = RuleAsk(RuleLink.id(), RuleAct.catalog)
    private var seq = 0L
    private fun RuleDesk.hear(vararg slots: RuleSlot, at: Long = ++seq, from: String = home) =
        take(all, RuleReply(all.id, "ok", from, slots.toList() + List(4 - slots.size) { RuleSlot() }), at, 1000)
    private fun RuleDesk.answer(ask: RuleAsk, status: String, state: RuleSlot?, applied: Long = 0, from: String = home) =
        take(ask, RuleReply(ask.id, status, from, slot = ask.slot, state = state, applied = applied), ++seq, 1000)
    private fun desk(vararg slots: RuleSlot) = RuleDesk("a", "Watch").apply { hear(*slots) }
    private fun RuleDesk.send(op: String = RuleLink.id()): RuleAsk { assertTrue(queue(0, op, 1000)); return asks(1001).single() }

    @Test fun incompleteOrMismatchedSavesKeepThePendingDraft() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        val ask = d.send()
        val done = RuleSlot(2, "two", op = ask.op)
        val ok = RuleReply(ask.id, "saved", home, slot = 0, state = done, applied = 2)
        for (bad in listOf(ok.copy(slot = 1), ok.copy(state = null), ok.copy(store = RuleLink.id()),
                ok.copy(applied = 3), ok.copy(state = done.copy(op = RuleLink.id())))) {
            assertFalse(d.take(ask, bad, ++seq, 1000))
            assertEquals(RuleDesk.Status.Waiting, d.status(0))
            assertEquals("two", d.current(0))
        }
        assertTrue(d.take(ask, ok, ++seq, 1000))
        assertNull(d.slots[0].draft)
        assertEquals(done, d.slots[0].seen)
    }

    @Test fun onlyTheWatchsAnswerConfirms() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        assertEquals(RuleDesk.Status.Draft, d.status(0))
        val ask = d.send()
        assertEquals(RuleDesk.Status.Waiting, d.status(0))
        assertEquals(1L, ask.base)
        d.answer(ask, "failed", RuleSlot(1, "one"))
        assertEquals(RuleDesk.Status.Waiting, d.status(0))
        d.answer(ask, "saved", RuleSlot(2, "two", by = "phone", op = ask.op), 2)
        assertNull(d.slots[0].draft)
        assertEquals("two", d.slots[0].seen!!.rule)
        assertEquals("one", d.slots[0].previous)
    }

    @Test fun lateAndRepeatedAnswersChangeNothing() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        val ask = d.send()
        val done = RuleSlot(2, "two", op = ask.op)
        d.answer(ask, "saved", done, 2)
        d.hear(RuleSlot(1, "one"))
        assertEquals("two", d.slots[0].seen!!.rule)
        d.edit(0, "three")
        d.answer(ask, "saved", done, 2)
        assertEquals("three", d.slots[0].draft!!.rule)
        assertFalse(d.conflict(0))
    }

    @Test fun aLostAnswerIsRetriedWithTheSameSave() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        val first = d.send()
        val again = d.asks(1100).single()
        assertEquals(first.op, again.op)
        assertNotEquals(first.id, again.id)
        // It had got there. A plain refresh is enough to find out.
        d.hear(RuleSlot(2, "two", op = first.op))
        assertNull(d.slots[0].draft)
    }

    @Test fun editingAfterALostAnswerIsNotAConflictWithOneself() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        val lost = d.send()
        d.edit(0, "three")
        val next = d.send()
        assertEquals(1L, next.base)
        d.answer(next, "conflict", RuleSlot(2, "two", op = lost.op))
        assertEquals(RuleDesk.Status.Waiting, d.status(0))
        assertEquals(2L, d.asks(1200).single().base)
    }

    @Test fun aChangedSlotIsNeverReplacedUnasked() {
        for (now in listOf(RuleSlot(2, "watch"), RuleSlot(2, null))) {
            val d = desk(RuleSlot(1, "one"))
            d.edit(0, "two")
            val ask = d.send()
            d.answer(ask, "conflict", now)
            assertEquals(RuleDesk.Status.Conflict, d.status(0))
            assertTrue(d.asks(1200).isEmpty())
            assertFalse(d.queue(0, RuleLink.id(), 1200))
            assertEquals("two", d.current(0))
            d.replace(0)
            assertEquals(2L, d.send().base)
        }
    }

    @Test fun reloadingKeepsTheDraftToRestore() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        d.hear(RuleSlot(2, "watch"))
        assertTrue(d.conflict(0))
        d.discard(0)
        assertEquals("watch", d.current(0))
        d.restore(0, d.slots[0].discarded)
        assertEquals("two", d.current(0))
        assertFalse(d.conflict(0))
    }

    @Test fun savedThenChangedOnTheWatchIsBoth() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two")
        val ask = d.send()
        d.answer(ask, "saved", RuleSlot(3, "watch"), 2)
        assertNull(d.slots[0].draft)
        assertEquals("watch", d.current(0))
    }

    @Test fun anotherInstallationIsAConflictAndTheOldOneCannotReturn() {
        val d = desk(RuleSlot(5, "one"))
        d.edit(0, "two")
        val old = ++seq
        val fresh = RuleLink.id()
        d.hear(RuleSlot(5, "other"), from = fresh)
        assertTrue(d.conflict(0))
        assertFalse(d.hear(RuleSlot(6, "one"), at = old))
        assertEquals(fresh, d.store)
        d.replace(0)
        assertEquals(fresh, d.send().store)
    }

    @Test fun everythingSurvivesProcessDeath() {
        val d = desk(RuleSlot(1, "one", by = "watch", at = 7), RuleSlot(4, null), RuleSlot(2, "??", known = false))
        d.edit(0, "two"); val ask = d.send()
        d.edit(1, "new"); d.discard(1); d.edit(3, null)
        d.preview(0, "two", RulePreview("Stale", "Stale", "a", "b", "c", "d", "", "", "", 0), 900)
        val back = RuleDesk.of(d.json())!!
        assertEquals(d.json(), back.json())
        assertEquals(ask.op, back.asks(1001).single().op)
        assertEquals(listOf(RuleDesk.Status.Waiting, RuleDesk.Status.Empty, RuleDesk.Status.Unreadable, RuleDesk.Status.Draft), (0..3).map(back::status))
        assertTrue(back.slots[1].seen!!.cleared)
        assertNull(RuleDesk.of("{"))
        assertNull(RuleDesk.of(null))
    }

    @Test fun refusalsKeepTheDraftAndSayWhy() {
        for (status in listOf("invalid", "unsupported", "version", "malformed", "oversized")) {
            val d = desk(RuleSlot(1, "one"))
            d.edit(0, "two")
            val ask = d.send()
            d.take(ask, RuleReply(ask.id, status), ++seq, 1000)
            assertEquals(status, RuleDesk.Status.Refused, d.status(0))
            assertEquals("two", d.current(0))
            assertTrue(d.asks(1001).isEmpty())
        }
    }

    @Test fun waitingEndsAfterAWeek() {
        val d = desk(RuleSlot(1, "one"))
        d.edit(0, "two"); d.send()
        assertEquals(1, d.asks(1000 + RuleDesk.KEEP).size)
        assertEquals(0, d.asks(1001 + RuleDesk.KEEP).size)
        assertEquals(RuleDesk.Status.Refused, d.status(0))
    }

    @Test fun aRevisionNoticeOnlySaysTheresMore() {
        val d = desk(RuleSlot(1, "one"))
        assertFalse(d.note(home, listOf(1, 0, 0, 0)))
        assertTrue(d.note(home, listOf(2, 0, 0, 0)))
        assertFalse(d.note(home, listOf(2, 0, 0, 0)))
        assertEquals("one", d.current(0))
        assertTrue(d.slots[0].behind)
        d.hear(RuleSlot(2, "two"))
        assertFalse(d.slots[0].behind)
        assertFalse(RuleDesk("b", "New").note(home, listOf(1, 1, 1, 1)))
    }

    @Test fun onlyTheLatestPreviewIsShown() {
        val p = RulePreviews()
        val a = p.ask(0, "one"); val b = p.ask(0, "two")
        assertFalse(p.current(a)); assertTrue(p.current(b))
        p.drop(); assertFalse(p.current(b))
    }
}
