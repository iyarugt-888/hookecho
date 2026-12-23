package io.hookecho.HookEcho.wear

import io.hookecho.HookEcho.RuleLink
import io.hookecho.HookEcho.RuleSlot
import org.json.JSONArray
import org.json.JSONObject

/** Where the slots are kept. [put] writes all of it or none, and only then returns true. */
internal interface RuleDisk {
    fun get(key: String): String?
    fun put(values: Map<String, String?>): Boolean
}

/**
 * The four slots with a revision each. A save names the revision it was made from and is refused
 * when the slot has moved on, whichever device asks. Clearing keeps the revision, so a rule
 * cleared here cannot come back from a phone that had not heard.
 */
internal class RuleBook(private val disk: RuleDisk, private val clock: () -> Long) {
    sealed class Result {
        /** [rev] is what this save made; the slot may hold a later one when it is a retry. */
        data class Saved(val rev: Long, val repeated: Boolean) : Result()
        data object Conflict : Result()
        data object Failed : Result()
    }

    private data class Meta(val rev: Long, val by: String, val at: Long, val op: String, val ops: List<Pair<String, Long>>)

    /** Names this installation: revisions start again after the app's data is cleared. */
    val store: String
        @Synchronized get() = disk.get(STORE) ?: RuleLink.id().also { disk.put(mapOf(STORE to it)) }

    private fun meta(i: Int): Meta {
        val saved = disk.get(RuleLink.name(i) + META)
        if (saved != null) runCatching {
            val o = JSONObject(saved)
            val ops = o.getJSONArray("ops")
            return Meta(o.getLong("rev"), o.getString("by"), o.getLong("at"), o.getString("op"),
                List(ops.length()) { ops.getJSONArray(it).let { p -> p.getString(0) to p.getLong(1) } })
        }
        // A rule from before revisions counts as the first.
        return if (disk.get(RuleLink.name(i)) == null) Meta(0, "", 0, "", emptyList()) else Meta(1, "watch", 0, "", emptyList())
    }

    fun raw(i: Int): String? = disk.get(RuleLink.name(i))

    @Synchronized
    fun slot(i: Int): RuleSlot {
        val raw = raw(i)
        val m = meta(i)
        return RuleSlot(m.rev, raw?.let { if (it.length > RuleLink.MAX_RULE) "" else it },
            raw == null || exact(raw) != null, m.by, m.at, m.op)
    }

    @Synchronized
    fun save(i: Int, rule: WeatherRule?, base: Long, by: String, op: String = "", from: String = store): Result {
        val m = meta(i)
        if (from != store) return Result.Conflict
        if (op.isNotEmpty()) m.ops.firstOrNull { it.first == op }?.let { return Result.Saved(it.second, true) }
        if (base != m.rev) return Result.Conflict
        val next = m.rev + 1
        val ops = if (op.isEmpty()) m.ops else (m.ops + (op to next)).takeLast(OPS)
        val saved = disk.put(mapOf(
            RuleLink.name(i) to rule?.json(),
            RuleLink.name(i) + META to JSONObject().put("rev", next).put("by", by).put("at", clock()).put("op", op)
                .put("ops", JSONArray(ops.map { JSONArray().put(it.first).put(it.second) })).toString(),
        ))
        return if (saved) Result.Saved(next, false) else Result.Failed
    }

    companion object {
        const val META = "/meta"
        const val STORE = "store"
        /** Saves remembered per slot. A phone has at most one waiting, plus a few it gave up on. */
        const val OPS = 16

        /** [raw] as a rule, or null when this build would lose any part of it. */
        fun exact(raw: String): WeatherRule? = runCatching {
            val rule = WeatherRule.parse(raw) ?: return null
            fun lost(given: JSONObject, kept: JSONObject): Boolean = given.keys().asSequence().any { key ->
                !kept.has(key) || (given.get(key) as? JSONObject)?.let { lost(it, kept.getJSONObject(key)) } == true
            }
            rule.takeUnless { lost(JSONObject(raw), JSONObject(rule.json())) }
        }.getOrNull()
    }
}
