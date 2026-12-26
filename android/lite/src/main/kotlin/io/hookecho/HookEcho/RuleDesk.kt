package io.hookecho.HookEcho

import io.hookecho.HookEcho.RuleLink.each
import org.json.JSONArray
import org.json.JSONObject

/**
 * What the phone knows about one watch's four slots: the last confirmed rules, the drafts on top
 * of them and the saves waiting for an answer. A draft is only ever saved over the revision it was
 * started from, or over one the person has been shown and chose to replace.
 */
class RuleDesk(val node: String, var name: String) {
    data class Draft(
        /** Null resets the slot. */
        val rule: String?,
        val store: String,
        val base: Long,
        /** The save waiting for an answer, and since when. */
        val op: String = "",
        val queued: Long = 0,
        /** Every save sent from this draft whose answer may have been lost. */
        val sent: List<String> = emptyList(),
        val problem: String = "",
    )

    class Slot {
        var seen: RuleSlot? = null
        /** The store [seen] was read from. */
        var store = ""
        /** When the watch last confirmed [seen], in epoch seconds. */
        var seenAt = 0L
        /** The watch has said it holds something newer. */
        var behind = false
        var draft: Draft? = null
        var discarded: String? = null
        var previous: String? = null
        var preview: RulePreview? = null
        var previewRule: String? = null
        var previewAt = 0L
    }

    enum class Status { Unknown, Empty, Saved, Draft, Waiting, Conflict, Refused, Unreadable }

    var store = ""; private set
    var catalog: RuleCatalog? = null; private set
    val slots = List(RuleLink.SLOTS) { Slot() }
    private var newest = 0L

    fun conflict(i: Int): Boolean {
        val s = slots[i]
        val d = s.draft ?: return false
        return d.store != store || d.base != (s.seen?.rev ?: 0)
    }

    fun status(i: Int): Status {
        val s = slots[i]
        val d = s.draft
        return when {
            s.seen == null -> Status.Unknown
            d != null && conflict(i) -> Status.Conflict
            d != null && d.op.isNotEmpty() -> Status.Waiting
            d != null && d.problem.isNotEmpty() -> Status.Refused
            d != null -> Status.Draft
            s.seen!!.rule == null -> Status.Empty
            !s.seen!!.known || catalog?.let { RuleForm.of(s.seen!!.rule, it) } == null -> Status.Unreadable
            else -> Status.Saved
        }
    }

    /** What the editor opens: the draft, else what the watch holds, else a new rule. */
    fun current(i: Int): String? = slots[i].draft?.rule ?: slots[i].seen?.rule ?: catalog?.start

    fun edit(i: Int, rule: String?) {
        val s = slots[i]
        val d = s.draft
        s.draft = d?.copy(rule = rule, op = "", queued = 0, problem = "")
            ?: Draft(rule, s.store, s.seen?.rev ?: 0)
    }

    /** False when there is nothing that may be sent: no draft, or one the watch has moved past. */
    fun queue(i: Int, op: String, now: Long): Boolean {
        val s = slots[i]
        val d = s.draft ?: return false
        if (s.seen == null || conflict(i)) return false
        s.draft = d.copy(op = op, queued = now, sent = (d.sent + op).takeLast(8), problem = "")
        return true
    }

    /** Stops trying. The watch may already have taken it, which the next answer will show. */
    fun hold(i: Int, problem: String = "") {
        slots[i].draft = slots[i].draft?.copy(op = "", queued = 0, problem = problem)
    }

    fun discard(i: Int) {
        val s = slots[i]
        s.draft?.rule?.let { s.discarded = it }
        s.draft = null
    }

    fun restore(i: Int, rule: String?) { if (rule != null) edit(i, rule) }

    /** Keep the draft, now on top of the rule the person has just been shown. */
    fun replace(i: Int) {
        val s = slots[i]
        s.draft = s.draft?.copy(store = s.store, base = s.seen?.rev ?: 0, op = "", queued = 0, problem = "")
    }

    fun waiting() = slots.indices.filter { status(it) == Status.Waiting }

    /** The saves to send. One that has waited [KEEP] goes back to being a draft. */
    fun asks(now: Long): List<RuleAsk> = waiting().mapNotNull { i ->
        val d = slots[i].draft!!
        if (now - d.queued !in -60..KEEP) {
            hold(i, "Not sent in seven days. Save it again.")
            null
        } else RuleAsk(RuleLink.id(), RuleAct.save, i, d.rule, d.store, d.base, d.op)
    }

    /** Take in an answer to [ask], which was the [seq]th sent. False when it was too old to use. */
    fun take(ask: RuleAsk, reply: RuleReply, seq: Long, now: Long): Boolean {
        // A delayed retry can report a newer current state than the revision it applied.
        // Never discard a draft on an incomplete confirmation or one for another operation.
        if (reply.status == "saved") {
            val state = reply.state ?: return false
            if (ask.act != RuleAct.save || reply.id != ask.id || reply.store != ask.store ||
                reply.slot != ask.slot || reply.applied != ask.base + 1 || state.rev < reply.applied ||
                (state.rev == reply.applied && state.op != ask.op)) return false
        }
        val fresh = when {
            reply.store.isEmpty() -> true
            reply.store == store -> true
            // Another store is a watch app installed again. An older answer cannot bring one back.
            else -> store.isEmpty() || seq > newest
        }
        if (!fresh) return false
        if (reply.store.isNotEmpty()) {
            store = reply.store
            newest = maxOf(newest, seq)
        }
        reply.catalog?.let { RuleCatalog.of(it) }?.let { catalog = it }
        // Before the slot moves on: a save can be confirmed and already changed again on the watch.
        val mine = ask.act == RuleAct.save && ask.op.isNotEmpty() && slots[ask.slot].draft?.op == ask.op
        reply.slots?.forEachIndexed { i, state -> adopt(i, state, now) }
        reply.state?.let { if (reply.slot == ask.slot) adopt(reply.slot, it, now) }
        if (mine) {
            when (reply.status) {
                "saved" -> slots[ask.slot].draft = null
                // adopt() has already moved the draft on when the newer revision was our own.
                "conflict" -> if (conflict(ask.slot)) hold(ask.slot)
                "failed" -> {}
                "invalid" -> hold(ask.slot, "The watch cannot use this rule. Reload and check it.")
                "unsupported", "version" -> hold(ask.slot, "Update HookEcho on the watch, then save again.")
                else -> hold(ask.slot, "The watch could not read this. Update both apps.")
            }
        }
        return true
    }

    private fun adopt(i: Int, state: RuleSlot, now: Long) {
        val s = slots[i]
        val old = s.seen
        // Revisions only count up within a store, so a lower one is an answer that came late.
        if (old != null && s.store == store && state.rev < old.rev) return
        if (old?.rule != null && old.known && old.rule != state.rule) s.previous = old.rule
        s.seen = state
        s.store = store
        s.seenAt = now
        s.behind = false
        val d = s.draft ?: return
        if (state.op.isNotEmpty() && state.op in d.sent) {
            // Our own save got there although its answer did not.
            s.draft = if (state.op == d.op) null else d.copy(store = store, base = state.rev)
        } else if (conflict(i)) hold(i)
    }

    /** The watch's revisions changed. True when that is news worth asking about. */
    fun note(store: String, revs: List<Long>): Boolean {
        if (this.store.isEmpty()) return false
        var news = false
        slots.forEachIndexed { i, s ->
            val seen = s.seen ?: return@forEachIndexed
            val behind = store != this.store || revs[i] > seen.rev
            if (behind && !s.behind) news = true
            s.behind = behind
        }
        return news
    }

    fun preview(i: Int, rule: String, p: RulePreview, now: Long) {
        slots[i].preview = p
        slots[i].previewRule = rule
        slots[i].previewAt = now
    }

    fun json(): String = JSONObject().put("v", 1).put("node", node).put("name", name).put("store", store).apply {
        catalog?.let { put("catalog", it.json) }
        put("slots", JSONArray(slots.map { s ->
            JSONObject().put("store", s.store).put("seenAt", s.seenAt).put("behind", s.behind).apply {
                s.seen?.let { put("seen", it.json()) }
                s.discarded?.let { put("discarded", it) }
                s.previous?.let { put("previous", it) }
                s.preview?.let { put("preview", it.json()).put("previewRule", s.previewRule).put("previewAt", s.previewAt) }
                s.draft?.let { d ->
                    put("draft", JSONObject().put("store", d.store).put("base", d.base).put("op", d.op)
                        .put("queued", d.queued).put("sent", JSONArray(d.sent)).put("problem", d.problem)
                        .apply { if (d.rule != null) put("rule", d.rule) })
                }
            }
        }))
    }.toString()

    companion object {
        const val KEEP = 7 * 86400L

        fun of(text: String?): RuleDesk? = runCatching {
            val o = JSONObject(requireNotNull(text))
            require(o.getInt("v") == 1)
            RuleDesk(o.getString("node"), o.getString("name")).apply {
                store = o.getString("store")
                catalog = RuleCatalog.of(o.optJSONObject("catalog"))
                val list = o.getJSONArray("slots").each { it as JSONObject }
                require(list.size == RuleLink.SLOTS)
                fun JSONObject.maybe(key: String) = if (has(key)) getString(key) else null
                list.forEachIndexed { i, j ->
                    slots[i].apply {
                        store = j.getString("store")
                        seen = j.optJSONObject("seen")?.let(RuleSlot::of)
                        seenAt = j.getLong("seenAt")
                        behind = j.getBoolean("behind")
                        discarded = j.maybe("discarded")
                        previous = j.maybe("previous")
                        preview = j.optJSONObject("preview")?.let(RulePreview::of)
                        previewRule = j.maybe("previewRule")
                        previewAt = j.optLong("previewAt")
                        draft = j.optJSONObject("draft")?.let { d ->
                            Draft(d.maybe("rule"), d.getString("store"), d.getLong("base"), d.getString("op"),
                                d.getLong("queued"), d.getJSONArray("sent").each { it as String }, d.getString("problem"))
                        }
                    }
                }
            }
        }.getOrNull()
    }
}

/** Lets through only the preview of the draft now on screen. */
class RulePreviews {
    private var wanted = ""
    fun ask(slot: Int, rule: String) = RuleAsk(RuleLink.id(), RuleAct.preview, slot, rule).also { wanted = it.id }
    fun drop() { wanted = "" }
    fun current(ask: RuleAsk) = ask.id == wanted
}
