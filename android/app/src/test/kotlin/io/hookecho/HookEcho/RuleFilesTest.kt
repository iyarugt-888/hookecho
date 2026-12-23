package io.hookecho.HookEcho

import java.io.File
import java.time.ZoneId
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class RuleFilesTest {
    @get:Rule val tmp = TemporaryFolder()
    private val dir get() = File(tmp.root, "rules")
    private val store = RuleLink.id()

    private fun RuleDesk.read(vararg slots: RuleSlot) {
        val a = RuleAsk(RuleLink.id(), RuleAct.catalog)
        take(a, RuleReply(a.id, "ok", store, slots.toList() + List(4 - slots.size) { RuleSlot() }), 1, 100)
    }

    @Test fun draftsAndWaitingSavesOutliveTheApp() {
        val first = RuleFiles(dir)
        assertTrue(first.edit("abc1", "Pixel Watch") { it.read(RuleSlot(1, "one")); it.edit(0, "two"); it.queue(0, store, 100) })
        val again = RuleFiles(dir).find("abc1")!!
        assertEquals("Pixel Watch", again.name)
        assertEquals("two" to 1L, again.asks(101).single().run { rule to base })
        assertEquals(listOf("abc1.json"), dir.list()!!.toList())
    }

    @Test fun watchesNeverShareADesk() {
        val f = RuleFiles(dir)
        f.edit("a", "A") { it.read(RuleSlot(1, "one")); it.edit(0, "for a") }
        f.edit("b", "B") { it.read(RuleSlot(1, "one")) }
        assertEquals("one", RuleFiles(dir).find("b")!!.current(0))
        assertEquals(setOf("A", "B"), RuleFiles(dir).all().map { it.name }.toSet())
        assertNull(f.find("c"))
        // Two ids that would make one file name are still two watches.
        assertNull(f.find("a!"))
    }

    @Test fun aDamagedFileOrAFullDiskIsReported() {
        dir.mkdirs(); File(dir, "a.json").writeText("{")
        assertNull(RuleFiles(dir).find("a"))
        assertTrue(RuleFiles(dir).all().isEmpty())
        val blocked = tmp.newFile("file")
        assertFalse(RuleFiles(blocked).edit("a", "A") {})
    }

    @Test fun timesAreLocalAndTwelveHour() {
        assertEquals("Oct 9, 4:00 am", ruleTime(1760000400, ZoneId.of("America/Chicago")))
        assertEquals("Oct 9, 6:00 pm", ruleTime(1760000400, ZoneId.of("Asia/Tokyo")))
    }

    @Test fun everyStateHasWordsOfItsOwn() {
        assertEquals(WatchLink.values().size, WatchLink.values().map { linkText(StudioWatch("a", "A", it)) }.toSet().size)
        val s = RuleDesk.Slot().apply { seen = RuleSlot(3, null, by = "watch"); seenAt = 1760000400 }
        assertTrue(syncText(s).startsWith("Cleared on the watch. Confirmed"))
        s.behind = true
        assertTrue(syncText(s).endsWith("The watch has a newer one."))
    }
}
