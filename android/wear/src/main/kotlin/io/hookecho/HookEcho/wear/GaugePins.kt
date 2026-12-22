package io.hookecho.HookEcho.wear

import android.content.ComponentName
import android.content.Context
import androidx.wear.watchface.complications.datasource.ComplicationDataSourceUpdateRequester
import java.time.Instant

internal object GaugePins {
    private fun prefs(c: Context) = c.getSharedPreferences("gauge-pins", Context.MODE_PRIVATE)
    fun ids(text: String) = text.split(',').filter { it.matches(Regex("[A-Z0-9]{3,10}")) }.distinct().take(8)
    fun load(c: Context) = ids(prefs(c).getString("ids", "").orEmpty())

    fun save(c: Context, list: List<String>) {
        val current = load(c).firstOrNull()
        val edit = prefs(c).edit().putString("ids", list.joinToString(","))
        if (current != list.firstOrNull()) edit.remove("time").remove("stage")
        edit.apply()
        refresh(c)
    }

    fun update(c: Context, gauge: Gauge) {
        if (load(c).firstOrNull() != gauge.lid) return
        val at = gauge.time ?: return
        val store = prefs(c)
        if (at < store.getLong("time", 0) || at > Instant.now().epochSecond) return
        val stage = gauge.stage?.takeUnless { gauge.category == "obs_not_current" }
        store.edit().putLong("time", at).putString("stage", stage?.toString()).apply()
        refresh(c)
    }

    fun ruleSample(c: Context): RuleSample? {
        val saved = prefs(c).all
        val id = ids(saved["ids"] as? String ?: return null).firstOrNull() ?: return null
        val at = saved["time"] as? Long ?: return null
        val value = (saved["stage"] as? String)?.toDoubleOrNull() ?: return null
        return RuleSample(value, "ft", at, id)
    }

    private fun refresh(c: Context) {
        RuleStore.refresh(c, RuleSource.River)
        runCatching {
            ComplicationDataSourceUpdateRequester.create(c, ComponentName(c, GaugeComplication::class.java))
                .requestUpdateAll()
        }
    }

    fun sample(id: String, time: Long, stage: Double?, now: Long): TemperatureSample? {
        if (stage == null || !stage.isFinite() || time <= 0 || now - time !in 0..7199) return null
        val text = feet(stage).replace(" ft", "ft")
        if (text.length > 7) return null
        return TemperatureSample(text, "$id · " + riverDate(time), Instant.ofEpochSecond(time + 7200))
    }

    fun read(c: Context): TemperatureSample? {
        val id = load(c).firstOrNull() ?: return null
        val store = prefs(c)
        return sample(id, store.getLong("time", 0), store.getString("stage", null)?.toDoubleOrNull(),
            Instant.now().epochSecond)
    }
}

class GaugeComplication : TemperatureComplication() {
    override val title = "Stage"
    override val code = 104
    override val screen = MapActivity.SCREEN_GAUGES
}
