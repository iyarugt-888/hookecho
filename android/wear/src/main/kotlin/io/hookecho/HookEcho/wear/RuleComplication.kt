package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import android.content.SharedPreferences
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import io.hookecho.HookEcho.RuleLink
import io.hookecho.HookEcho.RuleSlot
import java.time.Instant

/**
 * The watch's rules. Saves from here and from the phone go through one [RuleBook], so neither can
 * overwrite what the other saved without being told.
 */
internal object RuleStore {
    val providers = listOf(RuleA::class.java, RuleB::class.java, RuleC::class.java, RuleD::class.java)
    fun name(i: Int) = RuleLink.name(i)
    private fun prefs(c: Context) = c.getSharedPreferences("face-rules-v1", Context.MODE_PRIVATE)

    private var kept: RuleBook? = null
    @Synchronized
    private fun book(c: Context) = kept ?: RuleBook(PrefsDisk(prefs(c.applicationContext))) { Instant.now().epochSecond }.also { kept = it }

    fun slot(c: Context, index: Int): RuleSlot = book(c).slot(index)

    fun read(c: Context, index: Int): WeatherRule? {
        val held = slot(c, index)
        // The editor saves over what it last showed. Kept on disk: it outlives the editor's process.
        if (c is RuleEditor && prefs(c).getString(name(index) + SEEN, null) != held.rev.toString())
            prefs(c).edit().putString(name(index) + SEEN, held.rev.toString()).apply()
        return held.rule?.let { WeatherRule.parse(it) }
    }

    /** False when the slot had changed since the editor showed it. The person then chooses. */
    fun write(c: Context, index: Int, rule: WeatherRule?): Boolean {
        require(index in providers.indices && (rule == null || rule.valid()))
        val held = slot(c, index)
        val base = if (c is RuleEditor) prefs(c).getString(name(index) + SEEN, null)?.toLongOrNull() ?: -1 else held.rev
        if (held.known && replace(c, index, rule, base)) return true
        if (c is RuleEditor) RuleConflict.open(c, index, rule)
        return false
    }

    /** Saves over revision [base] and nothing else. */
    fun replace(c: Context, index: Int, rule: WeatherRule?, base: Long): Boolean {
        if (book(c).save(index, rule, base, "watch") !is RuleBook.Result.Saved) return false
        saved(c, index)
        return true
    }

    /** The phone's request, answered from the caches. Off the main thread. */
    fun answer(c: Context, bytes: ByteArray): ByteArray = RuleHost(book(c), { GaugePins.load(c).firstOrNull() },
        { RuleData.read(c, it) }, { Instant.now().epochSecond }) { saved(c, it) }.answer(bytes)

    private fun saved(c: Context, index: Int) {
        refreshOne(c, index)
        // Revisions only. The phone asks for a rule itself, and other watches learn nothing.
        runCatching {
            val item = PutDataMapRequest.create(RuleLink.STATE)
            item.dataMap.putString("json", RuleLink.revisions(book(c).store, List(RuleLink.SLOTS) { slot(c, it).rev }))
            Wearable.getDataClient(c).putDataItem(item.asPutDataRequest().setUrgent())
        }
    }

    private fun refreshOne(c: Context, i: Int) {
        runCatching {
            ComplicationDataSourceUpdateRequester.create(c, ComponentName(c, providers[i])).requestUpdateAll()
        }
    }

    fun refresh(c: Context, vararg sources: RuleSource) {
        for (i in providers.indices) {
            val source = read(c, i)?.metric?.source ?: continue
            if (source in sources) refreshOne(c, i)
        }
    }

    private const val SEEN = "/seen"
}

private class PrefsDisk(private val prefs: SharedPreferences) : RuleDisk {
    override fun get(key: String): String? = prefs.getString(key, null)

    override fun put(values: Map<String, String?>): Boolean {
        val before = values.keys.associateWith { prefs.getString(it, null) }
        fun write(all: Map<String, String?>) = prefs.edit().apply { all.forEach { (k, v) -> putString(k, v) } }.commit()
        if (write(values)) return true
        // A failed commit still shows in memory. Put back what the file holds.
        write(before)
        return false
    }
}

abstract class RuleComplication(private val index: Int) : StatefulComplication() {
    override val code = 150 + index
    override val screen get() = RuleStore.read(this, index)?.screen ?: "rules"
    override val icon = R.drawable.ic_radar
    override val example get() = FaceReading(ReadingState.Missing, "Edit", "Rule ${'A' + index}",
        "Set up in HookEcho", RuleStore.name(index), "Custom weather rule ${'A' + index}")

    override fun slots(now: Instant): List<FaceSlot> {
        val rule = RuleStore.read(this, index) ?: return listOf(FaceSlot(
            if (RuleStore.slot(this, index).known) example else example.copy(short = "Update", long = "Update HookEcho to use this rule"), null))
        return RuleData.read(this, rule.metric.source).evaluate(rule, now.epochSecond)
    }
}

class RuleA : RuleComplication(0)
class RuleB : RuleComplication(1)
class RuleC : RuleComplication(2)
class RuleD : RuleComplication(3)
