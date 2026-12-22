package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import java.time.Instant

internal object RuleStore {
    val providers = listOf(RuleA::class.java, RuleB::class.java, RuleC::class.java, RuleD::class.java)
    fun name(i: Int) = "Custom ${'A' + i}"
    private fun prefs(c: Context) = c.getSharedPreferences("face-rules-v1", Context.MODE_PRIVATE)
    fun read(c: Context, index: Int): WeatherRule? =
        prefs(c).getString(name(index), null)?.let { WeatherRule.parse(it) }

    fun write(c: Context, index: Int, rule: WeatherRule?) {
        require(index in providers.indices && (rule == null || rule.valid()))
        prefs(c).edit().putString(name(index), rule?.json()).apply()
        refreshOne(c, index)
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
}

abstract class RuleComplication(private val index: Int) : StatefulComplication() {
    override val code = 150 + index
    override val screen get() = RuleStore.read(this, index)?.screen ?: "rules"
    override val icon = R.drawable.ic_radar
    override val example get() = FaceReading(ReadingState.Missing, "Edit", "Rule ${'A' + index}",
        "Set up in HookEcho", RuleStore.name(index), "Custom weather rule ${'A' + index}")

    override fun slots(now: Instant): List<FaceSlot> {
        val rule = RuleStore.read(this, index) ?: return listOf(FaceSlot(example, null))
        return RuleData.read(this, rule.metric.source).evaluate(rule, now.epochSecond)
    }
}

class RuleA : RuleComplication(0)
class RuleB : RuleComplication(1)
class RuleC : RuleComplication(2)
class RuleD : RuleComplication(3)
