package io.hookecho.HookEcho

import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject

/**
 * The messages behind the phone's custom complication editor. The phone asks one watch at a time
 * with MessageClient.sendRequest and the watch answers; nothing here is broadcast. See
 * COMPLICATION_STUDIO.md for the contract.
 */
object RuleLink {
    /** Declared by the watch app. A watch without it is never sent a rule. */
    const val CAPABILITY = "hookecho_rules_v1"
    const val REQUEST = "/hookecho/rules/v1"
    /** DataItem from the watch: slot revisions only, never a rule or a reading. */
    const val STATE = "/hookecho/rules/state"
    const val VERSION = 1
    const val SLOTS = 4
    const val MAX_REQUEST = 8 * 1024
    const val MAX_REPLY = 64 * 1024
    const val MAX_RULE = 2 * 1024
    const val TIMEOUT = 12_000L

    private val ids = Regex("[0-9a-f-]{36}")
    fun id() = UUID.randomUUID().toString()
    fun name(slot: Int) = "Custom ${'A' + slot}"

    internal fun JSONObject.text(key: String, max: Int = 200) =
        (get(key) as String).also { require(it.length <= max) }
    internal fun JSONObject.whole(key: String): Long = when (val n = get(key)) {
        is Int -> n.toLong()
        is Long -> n
        else -> error("$key is not a whole number")
    }
    internal fun JSONObject.slotIndex() = whole("slot").also {
        require(it >= 0 && it < SLOTS)
    }.toInt()
    internal fun JSONObject.token(key: String) = text(key).also { require(it.matches(ids)) }
    internal fun <T> JSONArray.each(read: (Any) -> T) = List(length()) { read(get(it)) }

    /** The revisions in a [STATE] item, or null when it is not one. */
    fun revisions(text: String?): Pair<String, List<Long>>? = runCatching {
        require(text != null && text.length <= 512)
        val o = JSONObject(text)
        require(o.whole("v") == VERSION.toLong())
        o.token("store") to o.getJSONArray("revs").each { (it as Number).toLong() }.also { require(it.size == SLOTS) }
    }.getOrNull()

    fun revisions(store: String, revs: List<Long>): String =
        JSONObject().put("v", VERSION).put("store", store).put("revs", JSONArray(revs)).toString()
}

enum class RuleAct { catalog, preview, save }

/** One request. [rule] null in a save clears the slot. [base] is the revision the person was looking at. */
data class RuleAsk(
    val id: String,
    val act: RuleAct,
    val slot: Int = -1,
    val rule: String? = null,
    val store: String = "",
    val base: Long = -1,
    /** Names one save for good. A retry carries the same one, so it is applied once. */
    val op: String = "",
) {
    fun bytes(): ByteArray = JSONObject().put("v", RuleLink.VERSION).put("id", id).put("do", act.name).apply {
        if (act != RuleAct.catalog) put("slot", slot)
        if (rule != null) put("rule", rule)
        if (act == RuleAct.save) put("store", store).put("base", base).put("op", op)
    }.toString().toByteArray()

    /** Either a request, or why there is none. */
    class Read(val ask: RuleAsk?, val refusal: RuleReply?)

    companion object {
        private val keys = setOf("v", "id", "do", "slot", "rule", "store", "base", "op")

        fun read(bytes: ByteArray): Read {
            fun no(status: String, id: String = "") = Read(null, RuleReply(id, status))
            if (bytes.size > RuleLink.MAX_REQUEST) return no("oversized")
            val o = runCatching { JSONObject(bytes.decodeToString(throwOnInvalidSequence = true)) }.getOrNull()
                ?: return no("malformed")
            return with(RuleLink) {
                val id = runCatching { o.token("id") }.getOrNull() ?: return no("malformed")
                if (o.opt("v") != VERSION) return no("version", id)
                runCatching {
                    require(o.keys().asSequence().all { it in keys })
                    val act = RuleAct.valueOf(o.text("do"))
                    val ask = if (act == RuleAct.catalog) RuleAsk(id, act) else {
                        val slot = o.slotIndex()
                        val rule = if (o.has("rule")) o.text("rule", MAX_RULE) else null
                        if (act == RuleAct.preview) RuleAsk(id, act, slot, requireNotNull(rule))
                        else RuleAsk(id, act, slot, rule, o.token("store"),
                            o.whole("base").also { require(it >= 0) }, o.token("op"))
                    }
                    Read(ask, null)
                }.getOrElse { no("malformed", id) }
            }
        }
    }
}

/** What a slot holds. Revision 0 is a slot never set; a higher one with no rule was cleared. */
data class RuleSlot(
    val rev: Long = 0,
    val rule: String? = null,
    /** False when this build of the watch app cannot read [rule] in full. It is then left alone. */
    val known: Boolean = true,
    /** "watch" or "phone". */
    val by: String = "",
    val at: Long = 0,
    /** The save that made this revision; empty for one made on the watch. */
    val op: String = "",
) {
    val cleared get() = rev > 0 && rule == null

    fun json(): JSONObject = JSONObject().put("rev", rev).put("known", known).put("by", by).put("at", at).put("op", op)
        .apply { if (rule != null) put("rule", rule) }

    companion object {
        fun of(o: JSONObject) = with(RuleLink) {
            RuleSlot(o.whole("rev").also { require(it >= 0) },
                if (o.has("rule")) o.text("rule", MAX_RULE) else null,
                o.getBoolean("known"), o.text("by", 16), o.whole("at"), o.text("op", 36))
        }
    }
}

/** The watch's own evaluation of a draft. Every text is the watch's, in the watch's time zone. */
data class RulePreview(
    /** Reading, Clear, Stale or Missing. */
    val state: String,
    val short: String,
    val title: String,
    val long: String,
    val longTitle: String,
    val detail: String,
    /** Where the reading came from, and the time it is for; empty when there is no reading. */
    val source: String,
    val valid: String,
    /** When it stops being true, in words, and in epoch seconds; 0 when only new data changes it. */
    val expires: String,
    val until: Long,
) {
    fun json(): JSONObject = JSONObject().put("state", state).put("short", short).put("title", title).put("long", long)
        .put("longTitle", longTitle).put("detail", detail).put("source", source).put("valid", valid)
        .put("expires", expires).put("until", until)

    companion object {
        fun of(o: JSONObject) = with(RuleLink) {
            fun t(key: String) = o.text(key, 600)
            RulePreview(t("state").also { require(it in setOf("Reading", "Clear", "Stale", "Missing")) }, t("short"),
                t("title"), t("long"), t("longTitle"), t("detail"), t("source"), t("valid"), t("expires"), o.whole("until"))
        }
    }
}

/**
 * ok, saved, conflict, invalid, failed, version, malformed or oversized from a watch that speaks
 * this protocol; unsupported from one that does not. Only saved confirms a save.
 */
data class RuleReply(
    val id: String,
    val status: String,
    val store: String = "",
    val slots: List<RuleSlot>? = null,
    val slot: Int = -1,
    val state: RuleSlot? = null,
    /** The revision a save made, which a later change may already have replaced in [state]. */
    val applied: Long = 0,
    val catalog: JSONObject? = null,
    val preview: RulePreview? = null,
) {
    fun bytes(): ByteArray = JSONObject().put("v", RuleLink.VERSION).put("id", id).put("status", status).apply {
        if (store.isNotEmpty()) put("store", store)
        slots?.let { put("slots", JSONArray(it.map(RuleSlot::json))) }
        state?.let { put("slot", slot).put("state", it.json()) }
        if (applied > 0) put("applied", applied)
        catalog?.let { put("catalog", it) }
        preview?.let { put("preview", it.json()) }
    }.toString().toByteArray()

    companion object {
        /** The answer to [id], or null when these bytes are not that. */
        fun read(bytes: ByteArray?, id: String): RuleReply? = runCatching {
            require(bytes != null && bytes.size in 1..RuleLink.MAX_REPLY)
            val text = bytes.decodeToString(throwOnInvalidSequence = true)
            // What a watch app from before this editor says to any path it does not know.
            if (text == "unsupported") return RuleReply(id, text)
            val o = JSONObject(text)
            with(RuleLink) {
                val status = o.text("status", 16)
                // A refusal may come before the watch could read which request it was.
                require(o.text("id", 36).let { it == id || it.isEmpty() && status in setOf("malformed", "oversized") })
                if (o.opt("v") != VERSION) return RuleReply(id, "version")
                RuleReply(id, status, if (o.has("store")) o.token("store") else "",
                    if (o.has("slots")) o.getJSONArray("slots").each { RuleSlot.of(it as JSONObject) }
                        .also { require(it.size == SLOTS) } else null,
                    if (o.has("state")) o.slotIndex() else -1,
                    if (o.has("state")) RuleSlot.of(o.getJSONObject("state")) else null,
                    if (o.has("applied")) o.whole("applied") else 0,
                    o.optJSONObject("catalog"), o.optJSONObject("preview")?.let(RulePreview::of))
            }
        }.getOrNull()
    }
}
