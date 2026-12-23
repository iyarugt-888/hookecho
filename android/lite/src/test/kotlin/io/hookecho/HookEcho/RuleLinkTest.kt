package io.hookecho.HookEcho

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class RuleLinkTest {
    private val store = RuleLink.id()
    private val save = RuleAsk(RuleLink.id(), RuleAct.save, 2, """{"v":1}""", store, 4, RuleLink.id())
    private fun change(a: RuleAsk, key: String, value: Any?) = JSONObject(a.bytes().decodeToString())
        .apply { if (value == null) remove(key) else put(key, value) }.toString().toByteArray()

    @Test fun requestsRoundTrip() {
        for (a in listOf(save, save.copy(rule = null), RuleAsk(RuleLink.id(), RuleAct.catalog),
            RuleAsk(RuleLink.id(), RuleAct.preview, 0, "{}"))) assertEquals(a, RuleAsk.read(a.bytes()).ask)
    }

    @Test fun badRequestsAreNamedAndNeverActedOn() {
        fun status(b: ByteArray) = RuleAsk.read(b).let { assertNull(it.ask); it.refusal!!.status }
        for (b in listOf("", "{", "[]", "null", "hello")) assertEquals(b, "malformed", status(b.toByteArray()))
        assertEquals("malformed", status(byteArrayOf(0x7b, 0xff.toByte(), 0x7d)))
        assertEquals("malformed", status(("{\"a\":".repeat(1200) + "1").toByteArray()))
        assertEquals("oversized", status(ByteArray(RuleLink.MAX_REQUEST + 1) { ' '.code.toByte() }))
        assertEquals("version", status(change(save, "v", 2)))
        assertEquals("version", status(change(save, "v", null)))
        for ((k, v) in listOf("slot" to 4294967296L, "slot" to 4, "slot" to -1, "slot" to "2", "slot" to 1.5, "base" to -1, "base" to "4", "base" to null,
            "store" to "x", "store" to null, "op" to "", "op" to null, "do" to "wipe", "id" to "1", "rule" to JSONObject(),
            "rule" to "x".repeat(RuleLink.MAX_RULE + 1), "extra" to 1))
            assertEquals("$k=$v", "malformed", status(change(save, k, v)))
        assertEquals("malformed", status(change(RuleAsk(RuleLink.id(), RuleAct.preview, 0, "{}"), "rule", null)))
    }

    @Test fun repliesAreForOneRequestOnly() {
        val slot = RuleSlot(3, "{}", true, "phone", 100, save.op)
        val p = RulePreview("Reading", "48°F", "Temp", "48°F · 4 pm", "Temp · NWS", "d", "NWS", "4 pm", "Mon 5:00 pm", 200)
        val r = RuleReply(save.id, "saved", store, List(4) { slot }, 2, slot, 3, JSONObject(), p)
        val back = RuleReply.read(r.bytes(), save.id)!!
        assertEquals(r.copy(catalog = null), back.copy(catalog = null))
        assertNull(RuleReply.read(r.bytes(), RuleLink.id()))
        assertNull(RuleReply.read(null, save.id))
        assertNull(RuleReply.read(byteArrayOf(), save.id))
        assertNull(RuleReply.read("ready".toByteArray(), save.id))
        assertNull(RuleReply.read(ByteArray(RuleLink.MAX_REPLY + 1), save.id))
        assertEquals("unsupported", RuleReply.read("unsupported".toByteArray(), save.id)!!.status)
        assertEquals("version", RuleReply.read(change2(r, "v", 9), save.id)!!.status)
        assertNull(RuleReply.read(change2(r, "slot", 4294967298L), save.id))
        assertNull(RuleReply.read(change2(r, "slot", 7), save.id))
        // Only a refusal may come back without the id: a confirmation must say what it confirms.
        assertEquals("malformed", RuleReply.read(RuleReply("", "malformed").bytes(), save.id)!!.status)
        assertNull(RuleReply.read(RuleReply("", "saved").bytes(), save.id))
    }
    private fun change2(r: RuleReply, k: String, v: Any) = JSONObject(r.bytes().decodeToString()).put(k, v).toString().toByteArray()

    @Test fun revisionItemsAreBoundedAndCarryNoRule() {
        val text = RuleLink.revisions(store, listOf(1, 0, 9, 2))
        assertEquals(store to listOf(1L, 0L, 9L, 2L), RuleLink.revisions(text))
        assertEquals(setOf("v", "store", "revs"), JSONObject(text).keySet())
        for (bad in listOf(null, "", "{}", text.replace("\"v\":1", "\"v\":2"), text.replace("[1,", "["), "x".repeat(600))) assertNull(RuleLink.revisions(bad))
    }
}
